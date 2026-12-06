//! SDL2 frontend.
//!
//! ```text
//! rustoric [--rom FILE] [--disk-rom FILE] [--jasmin-rom FILE]
//!          [--microdisc|--jasmin] [--ula-ext] [--type TEXT] [--fast-boot]
//!          [--fast-tape] [FILE.tap|FILE.dsk|FILE.zip]...
//! ```
//!
//! A tape (.tap, or a .zip holding one) given on the command line or
//! dropped on the window is inserted and `CLOAD""` is typed automatically
//! once BASIC is ready. A disk (.dsk in MFM_DISK format, or a .zip holding
//! one) fits the interface it is made for — a Jasmin (ROM `roms/jasmin.rom`)
//! if its boot sector drives the Jasmin, else a Microdisc (EPROM
//! `roms/microdis.rom`) — and boots from drive A; a second disk on the
//! command line goes into drive B. The Jasmin boots from BASIC: its BOOT
//! button is pressed once BASIC is ready. Dropping a disk swaps the disk in
//! drive A (drive B with Shift held) without resetting, or fits the other
//! interface if the disk is made for it. `--ula-ext` fits the video
//! extension (movable screen addresses, separate-colour hires; registers at
//! 0380h, see `rustoric::ula::UlaExt`), which the real machine never had. Modified disks are written back to
//! their .dsk file when replaced or on exit (not when they came from a
//! .zip). Everything runs in real time by default; `--fast-boot` runs flat
//! out until the BASIC prompt, `--fast-tape` while the tape motor is on.
//!
//! Keys: letters follow the host layout, special keys their position,
//! digits and symbols the character typed (see `frontend::input`).
//! Alt = FUNCT.
//! F1 = reset button (NMI), Shift+F1 = Jasmin BOOT, F2 = power cycle,
//! F3 = rewind tape, F4 = start/stop recording CSAVE output to a .tap,
//! F5 = save state, F6 = load state, F10 = debug panel, F12 = quit, hold
//! Tab = turbo. Esc is the Oric's ESC key.
//!
//! Debugger: F7 = pause / resume, F8 = step one instruction (held: repeats),
//! Shift+F8 = step over (runs a JSR until it returns), F9 = run to the end
//! of the frame. Pausing shows the debug panel.

mod frontend;

use std::time::{Duration, Instant};

use rustoric::ula::{HEIGHT, WIDTH};
use rustoric::{Disk, DiskInterface, Key, Oric, Recorder, Tape};
use sdl2::audio::{AudioQueue, AudioSpecDesired};
use sdl2::event::{Event, WindowEvent};
use sdl2::keyboard::{Keycode, Mod, Scancode};
use sdl2::pixels::PixelFormatEnum;
use sdl2::rect::Rect;
use sdl2::render::BlendMode;

use frontend::debug::{self, Perf};
use frontend::input::Input;
use frontend::savestate;
use frontend::text::TextRenderer;

const SCALE: u32 = 3;
const SAMPLE_RATE: i32 = 44_100;
const FRAME: Duration = Duration::from_millis(20);
const TURBO_FRAMES: u32 = 25;
/// After the Jasmin BOOT button, "Ready" stays on screen while the boot ROM
/// waits for the drive (~2.5 s): ignore it for that long.
const JASMIN_BOOT_GUARD: i32 = -150;

/// Physical mapping of letters and special keys; None for digits and
/// symbols, which are typed by their character (see `frontend::input`).
fn oric_key(scancode: Scancode, keycode: Option<Keycode>) -> Option<Key> {
    // Letters by symbol, so AZERTY users get the letter printed on the key.
    if let Some(k) = keycode {
        let name = k.name();
        if name.len() == 1 {
            let c = name.chars().next().unwrap();
            if c.is_ascii_alphabetic() {
                return Some(Key::Char(c.to_ascii_uppercase()));
            }
        }
    }
    use Scancode as S;
    Some(match scancode {
        S::Space => Key::Space,
        S::Return | S::KpEnter => Key::Return,
        S::Escape => Key::Escape,
        S::Backspace | S::Delete => Key::Delete,
        S::LShift => Key::LeftShift,
        S::RShift => Key::RightShift,
        S::LCtrl | S::RCtrl | S::LGui => Key::Ctrl,
        S::LAlt | S::RAlt => Key::Funct,
        S::Up => Key::Up,
        S::Down => Key::Down,
        S::Left => Key::Left,
        S::Right => Key::Right,
        _ => return None,
    })
}

/// Disk interface to fit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Board {
    Microdisc,
    Jasmin,
}

impl Board {
    fn of(d: &DiskInterface) -> Board {
        match d {
            DiskInterface::Microdisc(_) => Board::Microdisc,
            DiskInterface::Jasmin(_) => Board::Jasmin,
        }
    }

    fn for_disk(disk: &Disk) -> Board {
        if disk.boots_on_jasmin() {
            Board::Jasmin
        } else {
            Board::Microdisc
        }
    }
}

struct Args {
    rom: String,
    disk_rom: String,
    jasmin_rom: String,
    /// Interface forced by --microdisc / --jasmin (else chosen per disk).
    board: Option<Board>,
    files: Vec<String>,
    type_text: Option<String>,
    fast_boot: bool,
    fast_tape: bool,
    /// Fit the video extension (not on the real machine).
    ula_ext: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        rom: std::env::var("RUSTORIC_ROM").unwrap_or_else(|_| "roms/basic11b.rom".into()),
        disk_rom: std::env::var("RUSTORIC_DISK_ROM").unwrap_or_else(|_| "roms/microdis.rom".into()),
        jasmin_rom: std::env::var("RUSTORIC_JASMIN_ROM")
            .unwrap_or_else(|_| "roms/jasmin.rom".into()),
        board: None,
        files: Vec::new(),
        type_text: None,
        fast_boot: false,
        fast_tape: false,
        ula_ext: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--rom" => args.rom = it.next().ok_or("--rom needs a file")?,
            "--disk-rom" => args.disk_rom = it.next().ok_or("--disk-rom needs a file")?,
            "--jasmin-rom" => args.jasmin_rom = it.next().ok_or("--jasmin-rom needs a file")?,
            "--microdisc" => args.board = Some(Board::Microdisc),
            "--jasmin" => args.board = Some(Board::Jasmin),
            "--type" => {
                args.type_text = Some(it.next().ok_or("--type needs text")?.replace("\\n", "\n"))
            }
            "--fast-boot" => args.fast_boot = true,
            "--fast-tape" => args.fast_tape = true,
            "--ula-ext" => args.ula_ext = true,
            "-h" | "--help" => {
                println!(
                    "usage: rustoric [--rom FILE] [--disk-rom FILE] [--jasmin-rom FILE] [--microdisc|--jasmin] [--ula-ext] [--type TEXT] [--fast-boot] [--fast-tape] [FILE.tap|FILE.dsk|FILE.zip]..."
                );
                std::process::exit(0);
            }
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => args.files.push(a),
        }
    }
    Ok(args)
}

/// Save-state slot of a tape or disk: its file name without extension.
fn media_key(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "tape".into())
}

/// Debugger request, executed while paused.
enum Step {
    Instruction,
    Over,
    Frame,
}

/// Game area: the largest 240×224 rectangle (aspect kept) centred in the
/// window.
fn game_rect(win_w: u32, win_h: u32) -> Rect {
    let scale = (win_w as f32 / WIDTH as f32).min(win_h as f32 / HEIGHT as f32);
    let (w, h) = (
        (WIDTH as f32 * scale) as u32,
        (HEIGHT as f32 * scale) as u32,
    );
    Rect::new(
        ((win_w - w) / 2) as i32,
        ((win_h - h) / 2) as i32,
        w.max(1),
        h.max(1),
    )
}

/// Where each drive's disk is written back (None: from an archive).
type DiskPaths = [Option<String>; 4];

/// Writes a modified disk back to its .dsk file (atomically).
fn flush_disk(oric: &mut Oric, drive: usize, paths: &DiskPaths) {
    let Some(board) = &mut oric.bus.disk_interface else {
        return;
    };
    let Some(disk) = &mut board.fdc_mut().drives[drive].disk else {
        return;
    };
    if !disk.dirty {
        return;
    }
    let name = ["A", "B", "C", "D"][drive];
    match &paths[drive] {
        Some(path) => {
            let tmp = format!("{path}.tmp");
            let result =
                std::fs::write(&tmp, disk.to_mfm()).and_then(|()| std::fs::rename(&tmp, path));
            match result {
                Ok(()) => {
                    disk.dirty = false;
                    println!("drive {name}: changes written to {path}");
                }
                Err(e) => eprintln!("drive {name}: cannot write {path}: {e}"),
            }
        }
        None => eprintln!("drive {name}: changes not saved (disk read from an archive)"),
    }
}

enum Inserted {
    Tape,
    /// A disk; `fitted` when a disk interface was just fitted (power
    /// cycle).
    Disk {
        fitted: Option<Board>,
    },
}

/// Fits a disk interface, keeping the disks already in the drives.
fn fit_board(oric: &mut Oric, board: Board, args: &Args) -> Result<(), String> {
    let drives = oric
        .bus
        .disk_interface
        .as_mut()
        .map(|d| std::mem::take(&mut d.fdc_mut().drives));
    match board {
        Board::Microdisc => {
            let rom = std::fs::read(&args.disk_rom)
                .map_err(|e| format!("Microdisc EPROM {}: {e}", args.disk_rom))?;
            oric.attach_microdisc(rom)?;
        }
        Board::Jasmin => {
            let rom = std::fs::read(&args.jasmin_rom)
                .map_err(|e| format!("Jasmin ROM {}: {e}", args.jasmin_rom))?;
            oric.attach_jasmin(rom)?;
        }
    }
    if let (Some(drives), Some(d)) = (drives, &mut oric.bus.disk_interface) {
        d.fdc_mut().drives = drives;
    }
    Ok(())
}

/// Inserts a tape, or a disk in `drive`. The first disk fits the interface
/// it is made for (unless forced by an option); a disk for the other
/// interface put in drive A swaps the interface (power cycle).
fn insert_media(
    oric: &mut Oric,
    path: &str,
    drive: usize,
    args: &Args,
    paths: &mut DiskPaths,
) -> Result<Inserted, String> {
    let media = frontend::files::read_media(path)?;
    match media.kind {
        frontend::files::Kind::Tape => {
            insert_tape_data(oric, &media.data, &media.source)?;
            Ok(Inserted::Tape)
        }
        frontend::files::Kind::Disk => {
            let disk = Disk::from_mfm(&media.data).map_err(|e| format!("{}: {e}", media.source))?;
            let wanted = args.board.unwrap_or_else(|| Board::for_disk(&disk));
            let current = oric.bus.disk_interface.as_ref().map(Board::of);
            let fitted = match current {
                None => Some(wanted),
                Some(c) if drive == 0 && c != wanted => Some(wanted),
                Some(_) => None,
            };
            flush_disk(oric, drive, paths);
            if let Some(board) = fitted {
                fit_board(oric, board, args)?;
            }
            println!(
                "{}: disk in drive {} ({}), {} side(s), {} tracks",
                media.source,
                ["A", "B", "C", "D"][drive],
                oric.bus.disk_interface.as_ref().map_or("", |d| d.name()),
                disk.sides,
                disk.tracks
            );
            oric.insert_disk(drive, disk)?;
            paths[drive] = media.writable.then(|| path.to_string());
            Ok(Inserted::Disk { fitted })
        }
    }
}

/// Shift is held. During a drag and drop the Finder has the keyboard
/// focus, so SDL may not see the key: on macOS ask the system directly.
fn shift_held(sdl: &sdl2::Sdl) -> bool {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "ApplicationServices", kind = "framework")]
        unsafe extern "C" {
            fn CGEventSourceFlagsState(state_id: i32) -> u64;
        }
        const COMBINED_SESSION_STATE: i32 = 0;
        const FLAG_MASK_SHIFT: u64 = 0x0002_0000;
        // SAFETY: a plain query with no pointer arguments.
        if unsafe { CGEventSourceFlagsState(COMBINED_SESSION_STATE) } & FLAG_MASK_SHIFT != 0 {
            return true;
        }
    }
    sdl.keyboard()
        .mod_state()
        .intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD)
}

fn insert_tape_data(oric: &mut Oric, data: &[u8], source: &str) -> Result<(), String> {
    let tape = Tape::from_tap(data).map_err(|e| format!("{source}: {e}"))?;
    for p in &tape.programs {
        println!(
            "{source}: \"{}\" {} {:04X}-{:04X}{}",
            p.name,
            if p.basic { "BASIC" } else { "code" },
            p.start,
            p.end,
            if p.autorun { " autorun" } else { "" }
        );
    }
    oric.insert_tape(tape);
    Ok(())
}

fn main() -> Result<(), String> {
    let args = parse_args()?;
    let rom = std::fs::read(&args.rom).map_err(|e| format!("ROM {}: {e}", args.rom))?;
    let mut oric = Oric::new(rom)?;
    if args.ula_ext {
        oric.attach_ula_ext();
    }
    oric.bus.ay.set_sample_rate(SAMPLE_RATE as u32);

    // Text to type once BASIC is ready (keys pressed earlier are lost).
    // The boot runs in real time in the window, like on the machine.
    let mut pending = String::new();
    if let Some(t) = &args.type_text {
        pending.push_str(t);
    }
    let mut save_key = "basic".to_string();
    let mut disk_paths: DiskPaths = Default::default();
    let mut next_drive = 0;
    // The Jasmin boots from BASIC: its BOOT button is pressed once BASIC
    // is ready.
    let mut jasmin_boot = false;
    for path in &args.files {
        match insert_media(&mut oric, path, next_drive, &args, &mut disk_paths)? {
            Inserted::Tape => pending.push_str("CLOAD\"\"\n"),
            Inserted::Disk { fitted } => {
                next_drive = (next_drive + 1).min(3);
                jasmin_boot |= fitted == Some(Board::Jasmin);
            }
        }
        save_key = media_key(path);
    }
    let mut booted = false;
    let mut ready_frames = 0;

    let sdl = sdl2::init()?;
    let video = sdl.video()?;
    video.text_input().start();
    let audio = sdl.audio()?;
    let window = video
        .window("RustOric", WIDTH as u32 * SCALE, HEIGHT as u32 * SCALE)
        .position_centered()
        .resizable()
        .build()
        .map_err(|e| e.to_string())?;
    let mut canvas = window.into_canvas().build().map_err(|e| e.to_string())?;
    let creator = canvas.texture_creator();
    let mut texture = creator
        .create_texture_streaming(PixelFormatEnum::ARGB8888, WIDTH as u32, HEIGHT as u32)
        .map_err(|e| e.to_string())?;
    let queue: AudioQueue<f32> = audio.open_queue(
        None,
        &AudioSpecDesired {
            freq: Some(SAMPLE_RATE),
            channels: Some(1),
            samples: Some(1024),
        },
    )?;
    queue.resume();

    let mut events = sdl.event_pump()?;
    let mut input = Input::default();
    let mut turbo_key = false;
    let mut next = Instant::now();
    let mut dc = 0.0f32;
    let mut title = String::new();
    let text = TextRenderer::new()?;
    let mut show_debug = false;
    let mut paused = false;
    let mut step: Option<Step> = None;
    let mut perf = Perf::default();
    let mut osd: Option<(String, Instant)> = None;
    // UI layer (debug panel, messages) at window resolution, ARGB.
    let mut ui_buf: Vec<u32> = Vec::new();
    let mut ui_size = (0, 0);
    let mut ui_tex = None;

    'main: loop {
        for event in events.poll_iter() {
            match event {
                Event::Quit { .. } => break 'main,
                Event::DropFile { filename, .. } => {
                    let shift = shift_held(&sdl);
                    let drive = if shift { 1 } else { 0 };
                    match insert_media(&mut oric, &filename, drive, &args, &mut disk_paths) {
                        Ok(inserted) => {
                            save_key = media_key(&filename);
                            let msg = match inserted {
                                Inserted::Tape => {
                                    pending.push_str("CLOAD\"\"\n");
                                    "Cassette insérée".to_string()
                                }
                                Inserted::Disk { fitted } => {
                                    if fitted.is_some() {
                                        booted = false;
                                        ready_frames = 0;
                                        pending.clear();
                                        jasmin_boot = fitted == Some(Board::Jasmin);
                                    }
                                    match fitted {
                                        Some(Board::Jasmin) => "Jasmin : démarrage".to_string(),
                                        Some(Board::Microdisc) => {
                                            "Microdisc : démarrage".to_string()
                                        }
                                        None => format!(
                                            "Disquette dans le lecteur {}",
                                            ["A", "B"][drive]
                                        ),
                                    }
                                }
                            };
                            osd = Some((msg, Instant::now()));
                        }
                        Err(e) => {
                            eprintln!("{e}");
                            osd = Some((format!("Fichier refusé : {e}"), Instant::now()));
                        }
                    }
                }
                // Stepping keys repeat when held.
                Event::KeyDown {
                    scancode: Some(Scancode::F8),
                    keymod,
                    ..
                } => {
                    paused = true;
                    show_debug = true;
                    step = Some(if keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD) {
                        Step::Over
                    } else {
                        Step::Instruction
                    });
                }
                Event::KeyDown {
                    scancode: Some(Scancode::F9),
                    ..
                } => {
                    paused = true;
                    show_debug = true;
                    step = Some(Step::Frame);
                }
                Event::KeyDown {
                    scancode: Some(sc),
                    keycode,
                    keymod,
                    repeat: false,
                    ..
                } => match sc {
                    Scancode::F7 => {
                        paused = !paused;
                        if paused {
                            show_debug = true;
                        }
                        next = Instant::now();
                    }
                    Scancode::F1 if keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD) => {
                        let msg = if oric.jasmin_boot() {
                            booted = false;
                            ready_frames = JASMIN_BOOT_GUARD;
                            "Jasmin : BOOT"
                        } else {
                            "Pas d'interface Jasmin"
                        };
                        osd = Some((msg.to_string(), Instant::now()));
                    }
                    Scancode::F1 => oric.nmi_button(),
                    Scancode::F2 => {
                        oric.hard_reset();
                        booted = false;
                        ready_frames = 0;
                        jasmin_boot =
                            matches!(oric.bus.disk_interface, Some(DiskInterface::Jasmin(_)));
                    }
                    Scancode::F3 => {
                        if let Some(t) = &mut oric.bus.tape {
                            t.rewind();
                        }
                    }
                    Scancode::F4 => match oric.bus.recorder.take() {
                        Some(rec) => {
                            let tap = rec.to_tap();
                            let name = format!(
                                "recording-{}.tap",
                                std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_secs())
                                    .unwrap_or(0)
                            );
                            match std::fs::write(&name, &tap) {
                                Ok(()) => println!("{} bytes written to {name}", tap.len()),
                                Err(e) => eprintln!("{name}: {e}"),
                            }
                        }
                        None => {
                            oric.bus.recorder = Some(Recorder::default());
                            println!("recording: type CSAVE\"NAME\", then F4 again");
                        }
                    },
                    Scancode::F5 => {
                        let msg = match savestate::save(&oric, &save_key) {
                            Ok(path) => {
                                println!("[savestate] saved {}", path.display());
                                "État sauvegardé".to_string()
                            }
                            Err(e) => {
                                eprintln!("[savestate] save failed: {e}");
                                "Échec de la sauvegarde".to_string()
                            }
                        };
                        osd = Some((msg, Instant::now()));
                    }
                    Scancode::F6 => {
                        let msg = match savestate::load(&mut oric, &save_key) {
                            Ok(path) => {
                                println!("[savestate] loaded {}", path.display());
                                input.release_all(&mut oric);
                                pending.clear();
                                booted = true;
                                next = Instant::now();
                                "État chargé".to_string()
                            }
                            Err(e) => {
                                eprintln!("[savestate] load failed: {e}");
                                format!("Chargement impossible : {e}")
                            }
                        };
                        osd = Some((msg, Instant::now()));
                    }
                    Scancode::F10 => show_debug = !show_debug,
                    Scancode::F12 => break 'main,
                    Scancode::Tab => turbo_key = true,
                    _ => {
                        input.key_down(&mut oric, sc, oric_key(sc, keycode));
                    }
                },
                Event::KeyUp {
                    scancode: Some(sc), ..
                } => {
                    if sc == Scancode::Tab {
                        turbo_key = false;
                    }
                    input.key_up(&mut oric, sc);
                }
                Event::TextInput { text, .. } => input.text(&mut oric, &text),
                Event::Window {
                    win_event: WindowEvent::FocusLost,
                    ..
                } => input.release_all(&mut oric),
                _ => {}
            }
        }

        // Boot detection: "Ready" on screen for 10 frames.
        if !booted {
            if oric.screen_text().iter().any(|l| l.trim() == "Ready") {
                ready_frames += 1;
                booted = ready_frames >= 10;
            } else {
                ready_frames = 0;
            }
        }
        if booted && jasmin_boot {
            jasmin_boot = false;
            oric.jasmin_boot();
            booted = false;
            ready_frames = JASMIN_BOOT_GUARD;
        }
        if booted && !pending.is_empty() {
            oric.type_text(&std::mem::take(&mut pending));
        }

        let tape_running =
            oric.bus.motor_on() && oric.bus.tape.as_ref().is_some_and(|t| !t.at_end());
        let turbo = turbo_key
            || (args.fast_tape && tape_running)
            || (args.fast_boot && !booted && oric.bus.ula.frames < 500);
        if paused {
            match step.take() {
                Some(Step::Instruction) => {
                    oric.step();
                }
                Some(Step::Over) => oric.step_over(),
                Some(Step::Frame) => oric.run_frame(),
                None => {}
            }
        } else {
            let frames = if turbo { TURBO_FRAMES } else { 1 };
            let started = Instant::now();
            for _ in 0..frames {
                oric.run_frame();
            }
            perf.push(started.elapsed().as_micros() as u64 / frames as u64);
        }
        let samples = oric.bus.ay.take_samples();
        if !turbo && !paused && queue.size() < (SAMPLE_RATE as u32 / 5) * 4 {
            let out: Vec<f32> = samples
                .iter()
                .map(|&s| {
                    dc += (s - dc) * 0.001;
                    (s - dc) * 0.8
                })
                .collect();
            queue.queue_audio(&out)?;
        }

        texture
            .with_lock(None, |buf, pitch| {
                for (i, rgb) in oric.frame_rgb().enumerate() {
                    let (x, y) = (i % WIDTH, i / WIDTH);
                    let o = y * pitch + x * 4;
                    buf[o..o + 4].copy_from_slice(&(0xFF00_0000 | rgb).to_le_bytes());
                }
            })
            .map_err(|e| e.to_string())?;
        let (win_w, win_h) = canvas.output_size()?;
        canvas.clear();
        canvas.copy(&texture, None, game_rect(win_w, win_h))?;

        if osd
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_millis(1500))
        {
            osd = None;
        }
        if show_debug || osd.is_some() {
            let (w, h) = (win_w as usize, win_h as usize);
            if ui_size != (w, h) {
                let mut t = creator
                    .create_texture_streaming(PixelFormatEnum::ARGB8888, win_w, win_h)
                    .map_err(|e| e.to_string())?;
                t.set_blend_mode(BlendMode::Blend);
                ui_tex = Some(t);
                ui_size = (w, h);
            }
            ui_buf.clear();
            ui_buf.resize(w * h, 0);
            if show_debug {
                debug::render(&mut ui_buf, w, h, &oric, &text, &perf, paused);
            }
            if let Some((msg, _)) = &osd {
                debug::render_osd(&mut ui_buf, w, h, &text, msg);
            }
            if let Some(t) = &mut ui_tex {
                t.with_lock(None, |buf, pitch| {
                    for (y, row) in ui_buf.chunks_exact(w).enumerate() {
                        let line = &mut buf[y * pitch..][..w * 4];
                        for (d, &s) in line.as_chunks_mut::<4>().0.iter_mut().zip(row) {
                            d.copy_from_slice(&s.to_le_bytes());
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
                canvas.copy(t, None, None)?;
            }
        }
        canvas.present();

        let disk_busy = oric
            .bus
            .disk_interface
            .as_ref()
            .is_some_and(|d| d.fdc().busy());
        let new_title = match (&oric.bus.tape, tape_running, &oric.bus.recorder) {
            _ if disk_busy => "RustOric — disk".to_string(),
            (_, _, Some(_)) => "RustOric — recording".to_string(),
            (Some(t), true, _) => format!("RustOric — tape {:.0}%", t.progress() * 100.0),
            _ => "RustOric".to_string(),
        };
        if new_title != title {
            canvas
                .window_mut()
                .set_title(&new_title)
                .map_err(|e| e.to_string())?;
            title = new_title;
        }

        next += FRAME;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    for drive in 0..4 {
        flush_disk(&mut oric, drive, &disk_paths);
    }
    Ok(())
}

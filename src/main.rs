//! SDL2 frontend.
//!
//! ```text
//! rustoric [--rom FILE] [--type TEXT] [--fast-boot] [--fast-tape] [FILE.tap|FILE.zip]
//! ```
//!
//! A .tap (or a .zip holding one) given on the command line, or dropped on
//! the window, is inserted and `CLOAD""` is typed automatically once BASIC
//! is ready. Everything runs
//! in real time by default; `--fast-boot` runs flat out until the BASIC
//! prompt, `--fast-tape` while the tape motor is on.
//!
//! Keys: letters follow the host layout, the other keys their position on a
//! QWERTY keyboard. Alt = FUNCT. F1 = reset button (NMI), F2 = power cycle,
//! F3 = rewind tape, F4 = start/stop recording CSAVE output to a .tap,
//! F5 = save state, F6 = load state, F10 = debug panel, F12 = quit, hold
//! Tab = turbo. Esc is the Oric's ESC key.
//!
//! Debugger: F7 = pause / resume, F8 = step one instruction (held: repeats),
//! Shift+F8 = step over (runs a JSR until it returns), F9 = run to the end
//! of the frame. Pausing shows the debug panel.

mod frontend;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use rustoric::ula::{HEIGHT, WIDTH};
use rustoric::{Key, Oric, Recorder, Tape};
use sdl2::audio::{AudioQueue, AudioSpecDesired};
use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Mod, Scancode};
use sdl2::pixels::PixelFormatEnum;
use sdl2::rect::Rect;
use sdl2::render::BlendMode;

use frontend::debug::{self, Perf};
use frontend::savestate;
use frontend::text::TextRenderer;

const SCALE: u32 = 3;
const SAMPLE_RATE: i32 = 44_100;
const FRAME: Duration = Duration::from_millis(20);
const TURBO_FRAMES: u32 = 25;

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
        S::Num1 => Key::Char('1'),
        S::Num2 => Key::Char('2'),
        S::Num3 => Key::Char('3'),
        S::Num4 => Key::Char('4'),
        S::Num5 => Key::Char('5'),
        S::Num6 => Key::Char('6'),
        S::Num7 => Key::Char('7'),
        S::Num8 => Key::Char('8'),
        S::Num9 => Key::Char('9'),
        S::Num0 => Key::Char('0'),
        S::Minus => Key::Char('-'),
        S::Equals => Key::Char('='),
        S::LeftBracket => Key::Char('['),
        S::RightBracket => Key::Char(']'),
        S::Backslash | S::NonUsBackslash => Key::Char('\\'),
        S::Semicolon => Key::Char(';'),
        S::Apostrophe => Key::Char('\''),
        S::Comma => Key::Char(','),
        S::Period => Key::Char('.'),
        S::Slash => Key::Char('/'),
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

struct Args {
    rom: String,
    tap: Option<String>,
    type_text: Option<String>,
    fast_boot: bool,
    fast_tape: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        rom: std::env::var("RUSTORIC_ROM").unwrap_or_else(|_| "roms/basic11b.rom".into()),
        tap: None,
        type_text: None,
        fast_boot: false,
        fast_tape: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--rom" => args.rom = it.next().ok_or("--rom needs a file")?,
            "--type" => {
                args.type_text = Some(it.next().ok_or("--type needs text")?.replace("\\n", "\n"))
            }
            "--fast-boot" => args.fast_boot = true,
            "--fast-tape" => args.fast_tape = true,
            "-h" | "--help" => {
                println!(
                    "usage: rustoric [--rom FILE] [--type TEXT] [--fast-boot] [--fast-tape] [FILE.tap|FILE.zip]"
                );
                std::process::exit(0);
            }
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => args.tap = Some(a),
        }
    }
    Ok(args)
}

/// Save-state slot of a tape: its file name without extension.
fn tape_key(path: &str) -> String {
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

fn insert_tap(oric: &mut Oric, path: &str) -> Result<(), String> {
    let (data, source) = frontend::files::read_tape(path)?;
    let tape = Tape::from_tap(&data).map_err(|e| format!("{source}: {e}"))?;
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
    oric.bus.ay.set_sample_rate(SAMPLE_RATE as u32);

    // Text to type once BASIC is ready (keys pressed earlier are lost).
    // The boot runs in real time in the window, like on the machine.
    let mut pending = String::new();
    if let Some(t) = &args.type_text {
        pending.push_str(t);
    }
    let mut save_key = "basic".to_string();
    if let Some(path) = &args.tap {
        insert_tap(&mut oric, path)?;
        pending.push_str("CLOAD\"\"\n");
        save_key = tape_key(path);
    }
    let mut booted = false;
    let mut ready_frames = 0;

    let sdl = sdl2::init()?;
    let video = sdl.video()?;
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
    let mut pressed: HashMap<Scancode, Key> = HashMap::new();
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
                Event::DropFile { filename, .. } => match insert_tap(&mut oric, &filename) {
                    Ok(()) => {
                        pending.push_str("CLOAD\"\"\n");
                        save_key = tape_key(&filename);
                    }
                    Err(e) => eprintln!("{e}"),
                },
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
                    Scancode::F1 => oric.nmi_button(),
                    Scancode::F2 => {
                        oric.hard_reset();
                        booted = false;
                        ready_frames = 0;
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
                                for (_, k) in pressed.drain() {
                                    oric.set_key(k, false);
                                }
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
                        if let Some(k) = oric_key(sc, keycode) {
                            pressed.insert(sc, k);
                            oric.set_key(k, true);
                        }
                    }
                },
                Event::KeyUp {
                    scancode: Some(sc), ..
                } => {
                    if sc == Scancode::Tab {
                        turbo_key = false;
                    }
                    if let Some(k) = pressed.remove(&sc) {
                        oric.set_key(k, false);
                    }
                }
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

        let new_title = match (&oric.bus.tape, tape_running, &oric.bus.recorder) {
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
    Ok(())
}

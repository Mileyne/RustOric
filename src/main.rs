//! SDL2 frontend.
//!
//! ```text
//! rustoric [--rom FILE] [--type TEXT] [FILE.tap]
//! ```
//!
//! A .tap given on the command line (or dropped on the window) is inserted
//! and `CLOAD""` is typed automatically. Emulation runs flat out while the
//! tape motor is on.
//!
//! Keys: letters follow the host layout, the other keys their position on a
//! QWERTY keyboard. Alt = FUNCT. F1 = reset button (NMI), F2 = power cycle,
//! F3 = rewind tape, F4 = start/stop recording CSAVE output to a .tap,
//! hold Tab = turbo, Esc… is the Oric's ESC key; quit by closing the window.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use rustoric::{Key, Oric, Recorder, Tape};
use rustoric::ula::{HEIGHT, WIDTH};
use sdl2::audio::{AudioQueue, AudioSpecDesired};
use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Scancode};
use sdl2::pixels::PixelFormatEnum;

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
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        rom: std::env::var("RUSTORIC_ROM").unwrap_or_else(|_| "roms/basic11b.rom".into()),
        tap: None,
        type_text: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--rom" => args.rom = it.next().ok_or("--rom needs a file")?,
            "--type" => args.type_text = Some(it.next().ok_or("--type needs text")?.replace("\\n", "\n")),
            "-h" | "--help" => {
                println!("usage: rustoric [--rom FILE] [--type TEXT] [FILE.tap]");
                std::process::exit(0);
            }
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => args.tap = Some(a),
        }
    }
    Ok(args)
}

fn insert_tap(oric: &mut Oric, path: &str) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let tape = Tape::from_tap(&data).map_err(|e| format!("{path}: {e}"))?;
    for p in &tape.programs {
        println!(
            "{path}: \"{}\" {} {:04X}-{:04X}{}",
            p.name,
            if p.basic { "BASIC" } else { "code" },
            p.start,
            p.end,
            if p.autorun { " autorun" } else { "" }
        );
    }
    oric.insert_tape(tape);
    oric.type_text("CLOAD\"\"\n");
    Ok(())
}

fn main() -> Result<(), String> {
    let args = parse_args()?;
    let rom = std::fs::read(&args.rom).map_err(|e| format!("ROM {}: {e}", args.rom))?;
    let mut oric = Oric::new(rom)?;
    oric.bus.ay.set_sample_rate(SAMPLE_RATE as u32);

    // Let the ROM reach "Ready" before typing (keys pressed earlier are lost).
    if !oric.run_until_ready(500) {
        eprintln!("warning: BASIC prompt not seen, typing anyway");
    }
    oric.bus.ay.take_samples();
    if let Some(t) = &args.type_text {
        oric.type_text(t);
    }
    if let Some(path) = &args.tap {
        insert_tap(&mut oric, path)?;
    }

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
    canvas
        .set_logical_size(WIDTH as u32, HEIGHT as u32)
        .map_err(|e| e.to_string())?;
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

    'main: loop {
        for event in events.poll_iter() {
            match event {
                Event::Quit { .. } => break 'main,
                Event::DropFile { filename, .. } => {
                    if let Err(e) = insert_tap(&mut oric, &filename) {
                        eprintln!("{e}");
                    }
                }
                Event::KeyDown {
                    scancode: Some(sc),
                    keycode,
                    repeat: false,
                    ..
                } => match sc {
                    Scancode::F1 => oric.nmi_button(),
                    Scancode::F2 => oric.hard_reset(),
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

        let tape_running = oric.bus.motor_on() && oric.bus.tape.as_ref().is_some_and(|t| !t.at_end());
        let turbo = turbo_key || tape_running;
        let frames = if turbo { TURBO_FRAMES } else { 1 };
        for _ in 0..frames {
            oric.run_frame();
        }
        let samples = oric.bus.ay.take_samples();
        if !turbo && queue.size() < (SAMPLE_RATE as u32 / 5) * 4 {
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
        canvas.clear();
        canvas.copy(&texture, None, None)?;
        canvas.present();

        let new_title = match (&oric.bus.tape, tape_running, &oric.bus.recorder) {
            (_, _, Some(_)) => "RustOric — recording".to_string(),
            (Some(t), true, _) => format!("RustOric — tape {:.0}%", t.progress() * 100.0),
            _ => "RustOric".to_string(),
        };
        if new_title != title {
            canvas.window_mut().set_title(&new_title).map_err(|e| e.to_string())?;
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

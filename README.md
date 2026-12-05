# RustOric

**Oric Atmos** emulator in Rust, cycle exact, built on the
[Rust6502](https://github.com/Mileyne/Rust6502) core (100% SingleStepTests
compliant, every bus cycle). See [ETAT.md](ETAT.md) for the detailed status.

Sister project of [RustZ80](https://github.com/Mileyne/RustZ80) and
Rust6502.

## Emulated hardware

- **6502** at 1 MHz (Rust6502): one bus access per cycle; the rest of the
  machine advances one cycle after each access.
- **VIA 6522**: both timers (one-shot, free-run, PB7 output, PB6 pulse
  counting), IFR/IER, ports, CA1/CB1 edges, manual CA2/CB2.
- **AY-3-8912**: 3 tone channels, noise, envelope, mixer, I/O port (keyboard
  columns), driven through VIA port A and CA2/CB2 like on the real board;
  audio resampled to 44.1 kHz.
- **ULA**: 240×224, text and hires modes, serial attributes (ink, paper,
  alternate charset, double height, blink, inverse), 50/60 Hz; one byte
  fetched per cycle, so mid-line writes show up where they should.
- **Keyboard**: 8×8 matrix (rows via PB0-2, sense on PB3), layout taken
  from the ROM table.
- **Tape**: .tap images played as a real signal on CB1 and read by the ROM's
  own loader; the PB7 output can be recorded and saved as a .tap (CSAVE).

## ROM

The Atmos ROM (`basic11b.rom`, BASIC 1.1, 16 KB) is not distributed: put it
in `roms/`, or pass `--rom FILE` (or set `RUSTORIC_ROM`).

## Usage

```sh
cargo run --release -- game.tap          # inserts the tape, types CLOAD"" at the prompt
cargo run --release -- --type 'PRINT 1+1\n'
cargo run --release -- --fast-boot --fast-tape game.tap
```

Everything runs in real time by default (boot ~2.5 s, an 8 KB tape about a
minute). `--fast-boot` runs flat out until the BASIC prompt, `--fast-tape`
while the tape motor is on (a one-minute load then takes under a second).

Requires SDL2 (`brew install sdl2`). The library builds without it:
`--no-default-features`.

| Key | Action |
|-----|--------|
| letters | as printed on your keyboard (AZERTY works) |
| other keys | by position on a QWERTY keyboard |
| Alt | FUNCT |
| F1 | reset button (NMI, warm start) |
| F2 | power cycle |
| F3 | rewind tape |
| F4 | start / stop recording (CSAVE → `recording-*.tap`) |
| F5 / F6 | save / load state |
| F7 | pause / resume (shows the debug panel) |
| F8 / Shift+F8 | step one instruction / step over a JSR (held: repeats) |
| F9 | run to the end of the frame |
| F10 | debug panel |
| F12 | quit |
| Tab (held) | turbo |

A .tap file, or a .zip archive holding one (the first `.tap` entry, or
failing that the first file starting with the 16h synchro byte), can be
given on the command line or dropped on the window.

**Save states**: one slot per program (the name of the last tape inserted,
or `basic`), stored as JSON in
`~/Library/Application Support/RustOric/saves/`. A state holds the whole
machine (CPU and its interrupt pipeline, RAM, VIA, AY, ULA, tape and its
position) and is refused with a different ROM. The library exposes it as
`Oric::snapshot` / `Oric::restore` with the `serde` feature.

**Debug panel** (F10): CPU registers and flags, disassembly from PC, VIA,
AY channels, ULA mode and beam position, tape motor and position, frame
timing. F7 pauses; while paused, F8 steps one instruction, Shift+F8 steps
over a subroutine call and F9 runs to the end of the frame; the screen shows
what the beam has drawn so far.

## Tests

```sh
cargo test --release
```

Unit tests for each chip, and whole-machine tests with the ROM: boot to
`Ready`, BASIC typed through the keyboard matrix, CSAVE → recording → CLOAD
→ RUN round trip, save state → JSON → restore running in lockstep with the
original, and loading a game (`tapes/mushroom.tap`, not
version-controlled) up to its title screen. Missing files are skipped.

## License

[GNU General Public License v3.0 or later](LICENSE) (GPL-3.0-or-later).

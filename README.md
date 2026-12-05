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
- **Microdisc** (disk interface): WD1793 controller, boot EPROM, overlay RAM
  (/ROMDIS), up to 4 drives. The disk turns: one byte passes under the head
  every 32 µs, sectors are found when they come round, DRQ is raised byte
  by byte (late reads lose data), steps and head settling take their real
  time. Disk images in the `MFM_DISK` format (raw tracks), read and written,
  formatting included (Write Track). Boots Sedoric, Oric DOS and the
  Microdisc games and demos.
- **Jasmin** (disk interface): same WD1793, 2 KB boot ROM, BOOT button,
  overlay RAM, DRQ on the IRQ line. Boots FT-DOS 3.2 (`!CAT 0`, `!SAVE`,
  `!LOAD`) and its games, and Pinforic.

## ROM

The Atmos ROM (`basic11b.rom`, BASIC 1.1, 16 KB) is not distributed: put it
in `roms/`, or pass `--rom FILE` (or set `RUSTORIC_ROM`). Disks also need
the Microdisc EPROM (`microdis.rom`, 8 KB) in `roms/` (or `--disk-rom FILE`,
`RUSTORIC_DISK_ROM`), and for Jasmin disks the Jasmin boot ROM
(`jasmin.rom`, 2 KB; or `--jasmin-rom FILE`, `RUSTORIC_JASMIN_ROM`). The
TOSEC tape collection carries it as "Jasmin BIOS.tap": that file is the
2 KB ROM dump, not a tape.

## Usage

```sh
cargo run --release -- game.tap          # inserts the tape, types CLOAD"" at the prompt
cargo run --release -- --type 'PRINT 1+1\n'
cargo run --release -- --fast-boot --fast-tape game.tap
cargo run --release -- sedoric3.dsk      # fits the Microdisc, boots drive A
cargo run --release -- sedoric3.dsk game.dsk   # second disk in drive B
cargo run --release -- ftdos.dsk         # FT-DOS disk: fits the Jasmin
```

**Disks**: a disk on the command line or dropped on the window fits the
disk interface it is made for and boots it: the Jasmin if its boot sector
drives the Jasmin registers, else the Microdisc (`--jasmin` / `--microdisc`
force one). Once fitted, dropping a disk swaps the one in drive A (drive B
with Shift held) without resetting, unless it is made for the other
interface, which is then fitted instead (power cycle, the other disks stay
in their drives). Modified disks are written back to their `.dsk` file when
replaced and on exit; disks read from a `.zip` are not (changes are lost, a
message says so). Disk images often carry dummy CRCs: they are not checked
(`Wd1793::check_crc` enables strict checking).

**Sedoric** (Microdisc): most "[Sedoric]" disks of the collections are
*slave* disks, which hold no DOS (Sedoric shows "DOS is altered" if booted
from one, as on a real machine): boot a master disk such as Sedoric 3
first, then swap. A `.COM` program runs by typing its name (`PACMAN`);
drive B is named in the command (`DIR B:`, `B-PACMAN`, `LOAD "B-GAME"`); a
plain `DIR` lists drive A.

**FT-DOS** (Jasmin): as on the real machine, the Oric starts in BASIC and
the Jasmin's BOOT button (pressed automatically once BASIC is ready, or
Shift+F1) loads the DOS: about 2.5 s of drive wait, then FT-DOS shows its
banner for 6 s. Its commands start with `!`: `!CAT 0` (catalogue of drive
0), `!LOAD "GOOG"`, `!SAVE "PROG"`.

Everything runs in real time by default (boot ~2.5 s, an 8 KB tape about a
minute). `--fast-boot` runs flat out until the BASIC prompt, `--fast-tape`
while the tape motor is on (a one-minute load then takes under a second).

Requires SDL2 (`brew install sdl2`). The library builds without it:
`--no-default-features`.

| Key | Action |
|-----|--------|
| letters | as printed on your keyboard (AZERTY works) |
| digits and symbols | by the character typed, whatever the layout (`:` on AZERTY gives the Oric's SHIFT+`;`) |
| Alt | FUNCT |
| F1 | reset button (NMI, warm start) |
| Shift+F1 | Jasmin BOOT button |
| F2 | power cycle (and Jasmin boot) |
| F3 | rewind tape |
| F4 | start / stop recording (CSAVE → `recording-*.tap`) |
| F5 / F6 | save / load state |
| F7 | pause / resume (shows the debug panel) |
| F8 / Shift+F8 | step one instruction / step over a JSR (held: repeats) |
| F9 | run to the end of the frame |
| F10 | debug panel |
| F12 | quit |
| Tab (held) | turbo |

Tapes and disks can be plain files or in a `.zip` (first `.dsk`, else
first `.tap`, else the first file recognised by its content).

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
original, loading a game (`tapes/mushroom.tap`) up to its title screen;
with the Microdisc EPROM and disks in `disks/` (`sedoric3.dsk`,
`pacman.dsk`): Sedoric boot, `DIR`, `SAVE` / `LOAD` / `RUN`, slave disk
after a master, save state in the middle of a disk access; with the Jasmin
ROM (`ftdos.dsk`, `goog.dsk`, `sorcerer.dsk`): no disk → "BOOTING FAILED",
FT-DOS boot, `!CAT 0`, `!SAVE` / `!LOAD` / `RUN`, Goog, Pinforic, boot
sector detection, save state during the FT-DOS load. The WD1793 has
its own tests (format, multi-sector write, lost data, seek/verify, CRC).
None of these files are version-controlled; missing ones are skipped.

`examples/disk_survey.rs` boots every disk of a folder of zips and reports
the screen, on a Jasmin or a Microdisc as detected (on the TOSEC
collection: 216 of 221 images load, the others are in other formats).

## License

[GNU General Public License v3.0 or later](LICENSE) (GPL-3.0-or-later).

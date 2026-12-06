# RustOric — Oric Atmos Emulator Status

> Last updated: 2026-12-05

## Tests

| Test | Result |
|------|--------|
| VIA 6522: T1 one-shot / free-run (N+2 period), T2, IER/IFR, ports, CB1 | 6 / 6 |
| AY-3-8912: registers, tone frequency, envelope, resampling | 4 / 4 |
| ULA: attributes, inverse, hires switch, frame length | 3 / 3 |
| Keyboard: layout = ROM table at FF78h, sense logic | 2 / 2 |
| Tape: .tap parsing, player → recorder round trip | 2 / 2 |
| MFM_DISK: CRC, formats, short images, round trip | 3 / 3 |
| WD1793: format (Write Track) → multi-sector write → read, lost data, seek/verify/restore, force interrupt, not ready, strict CRC | 6 / 6 |
| Boot to `Ready` (BASIC 1.1 ROM) | ok |
| `PRINT 6*7;"OK"` typed through the matrix | ok |
| CSAVE → recorded .tap → NEW → CLOAD → RUN | ok |
| Mushroom Mania (.tap) loaded from the signal, title screen | ok |
| Save state → JSON → restore: 200,000 instructions in lockstep, same RAM, AY, frame | ok |
| Restoring a state with another ROM is refused | ok |
| Step over a JSR: returns after the subroutine, exact cycle count | ok |
| Microdisc: Sedoric 3 boots (EPROM → 60 sectors → menu → BASIC) | ok |
| Sedoric: `DIR`, `SAVE "TEST"` → `NEW` → `LOAD` → `RUN` | ok |
| Slave disk: warns on a cold boot, readable after a master | ok |
| Save state in the middle of a disk access, lockstep after restore | ok |
| Jasmin, no disk: "BOOTING FAILED", back to BASIC | ok |
| Jasmin: FT-DOS 3.2 boots (BOOT ROM → 4 tracks → banner → BASIC) | ok |
| FT-DOS: `!CAT 0`, `!SAVE "TEST"` → `NEW` → `!LOAD` → `RUN` | ok |
| Goog (FT-DOS/NEWDOS game) loads and runs; Pinforic boots on both interfaces | ok |
| Boot sector detection: Jasmin vs Microdisc disks | ok |
| Save state during the FT-DOS load, lockstep; refused on a Microdisc | ok |
| Video extension (experimental) fitted but unused: same picture as the stock ULA | ok |
| Extension: moved text screen, separate-colour hires, registers per line, line/vblank registers | ok |
| Window GUI: overlay menu: layout, keyboard navigation (skips disabled entries, wraps), hit-testing, state shown, HUD | ok (unit tests, `src/frontend/gui.rs`) |
| Extension from BASIC: `HIRES`, `POKE #380,1`, colour map, `CURSET` in the ink colour; absent without `--ula-ext` | ok |
| README example: checkerboard of 6×8 colour cells filled in machine code, the ROM's circles in each cell's ink | ok |
| TOSEC disk collection (221 images, `examples/disk_survey.rs`) | 216 load ¹ |

¹ The 5 others are not in the MFM_DISK format. Of the 216: 26 are Sedoric
slave disks (no DOS on them, "DOS is altered" on a cold boot, as on a real
machine), about 50 need another system disk (Infocom data disks for
Pinforic, data disks: "insert system disc"). FT-DOS and Goog boot on the
Jasmin.

Emulation speed: ~75× real time (`--release`, one core); a full 8 KB load
(~58 s of tape) takes 0.8 s.

## Architecture

```
src/
  lib.rs       — public API, CPU_CLOCK
  oric.rs      — OricBus (memory map, VIA wiring, per-cycle clocking),
                 Oric (reset, NMI button, frame loop, auto-typing, screen)
  via.rs       — MOS 6522
  ay.rs        — AY-3-8912
  ula.rs       — video, and the experimental video extension (UlaExt, not on the real machine)
  keyboard.rs  — matrix and character → keys mapping
  tape.rs      — .tap → CB1 signal, PB7 → bytes recorder
  disk.rs      — MFM_DISK images (raw tracks), CRC, ID fields
  wd1793.rs    — floppy disk controller, byte-level rotation model
  microdisc.rs — Microdisc board: control register, EPROM, /ROMDIS
  jasmin.rs    — Jasmin board: registers, boot ROM, BOOT button, overlay
  interface.rs — DiskInterface: Microdisc or Jasmin behind one API
  main.rs      — SDL2 frontend (feature `frontend`, default)
  frontend/
    savestate.rs — save states (JSON, one slot per program)
    files.rs     — tapes and disks, plain or in a .zip
    input.rs     — host keys → Oric keys (letters physical, symbols by character)
    debug.rs     — debug panel and on-screen messages
    text.rs      — system-font text rendering (fontdue)
    gui.rs       — toolbar and status bar: layout, hit-testing, drawing
tests/
  boot.rs      — whole-machine tests with the ROM
  savestate.rs — snapshot round trip (`serde` feature)
  disk.rs      — Microdisc + Sedoric tests
  jasmin.rs    — Jasmin + FT-DOS tests
  ula_ext.rs   — video extension driven from BASIC
examples/
  disk_survey.rs — boots every disk of a folder of zips
```

## Hardware details checked against the ROM

- Keyboard (F495h-F58Fh): AY register 14 selects columns (bit at 0), PB0-2
  the row, PB3 = 1 when a key is down; translation table at FF78h
  (unshifted) and FFB8h (shifted), entry `column × 8 + row`; column 4 holds
  CTRL (row 2), left SHIFT (4), FUNCT (5), right SHIFT (7).
- AY access (F590h): PCR = EEh (BDIR = BC1 = 1, latch address), CCh
  (inactive), then the data on port A and BDIR alone for the write.
- Tape write (E65Eh): Timer 1 free-run on PB7, latch D0h for a 1 half-period
  and 1A0h for a 0; a bit = 210 cycles + 210 or 418; byte = 0, 8 bits LSB
  first, odd parity, 1 1 1. A ~1.3 ms pause follows the name.
- Tape read (E6C9h, E71Ch): CB1 positive edge (PCR = 10h), Timer 2 reloaded
  at FFF4h on each edge, high byte ≥ FEh (≤ 500 cycles) = 1. Bit sync
  (E735h) needs a run of 16h bytes, then three more and 24h.

## Microdisc details checked against its EPROM

- Reset: control register 0 → BASIC ROM off, EPROM at E000h-FFFFh, the CPU
  starts at its reset vector (EB7Eh); overlay RAM at C000h-DFFFh.
- 0314h write: bit 0 FDC IRQ enable, bit 1 BASIC ROM on, bit 4 side,
  bits 5-6 drive, bit 7 EPROM off. 0314h read bit 7 = /INTRQ, 0318h read
  bit 7 = /DRQ (the transfer loops poll it, E2EFh); the end of a command is
  signalled by the IRQ (handler E3C0h).
- Power-on RAM: alternating 128-byte blocks of 00h/FFh. Sedoric's boot
  sector sums 0080h-36FFh and, if it finds 0, only reloads 4 sectors
  (expecting the DOS to be in memory already): zero-filled RAM breaks it.

## Jasmin details checked against its boot ROM and FT-DOS

- 03F4h-03F7h WD1793; 03F8h bit 0 side; 03F9h controller reset; 03FAh bit 0
  overlay RAM (C000h-FFFFh); 03FBh bit 0 /ROMDIS (boot ROM at F800h-FFFFh);
  03FCh-03FFh drive 0-3 select (bit 0). Reset vector FD00h, IRQ FEC7h.
- The boot ROM clears the board registers, waits ~2.5 s after a Restore,
  checks status bit 5, reads sector 1 of track 0 at 0400h through its IRQ
  handler (DRQ is on the IRQ line, INTRQ is not wired) and jumps to it.
  Without a disk: "BOOTING FAILED", then a BASIC cold start.
- The machine powers up in BASIC; FT-DOS relies on BASIC having initialised
  page 2 (its output goes through the 02F1h printer flag), so the BOOT
  button resets the CPU, VIA and AY but keeps the RAM.
- Deduced from the software, not from a schematic: status bit 7 is set while
  a command runs on a disk (FT-DOS waits for ≥ 81h during a read; Pinforic
  retries a read whose final status is not 0); after a type I command bit 5
  is set only with a disk (the boot ROM's disk test); side compare is off
  (FT-DOS reads with 88h and writes with AAh on both sides).

## Known limitations / next steps

- Slow tape mode (`CLOAD"",S`) is not generated by the player.
- No printer or Telestrat; only MFM_DISK images (not the older sector-dump
  formats). Jasmin: the status quirks above come from the software, a
  schematic would confirm them.
- WD1793: no write-protect tab per image yet (always writable), no density
  check (images are double density), index pulse width approximated.
- The ULA's horizontal phase relative to the CPU and the 50/60 Hz switch
  point within a frame are approximations; no border is drawn.
- AY: no stereo/filter modelling, the DAC curve is a standard table.
- Debugger: pause, step, step over and frame step, but no breakpoints,
  memory viewer or watchpoints yet.
- Oric-1 (BASIC 1.0 ROM, different keyboard routine addresses) not tested.

//! Whole-machine tests with the Atmos ROM (roms/basic11b.rom, skipped if
//! absent).

use rustoric::Oric;

fn oric() -> Option<Oric> {
    let rom = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/basic11b.rom")).ok()?;
    Some(Oric::new(rom).unwrap())
}

#[test]
fn boots_to_ready() {
    let Some(mut oric) = oric() else { return };
    for _ in 0..150 {
        oric.run_frame();
    }
    let screen = oric.screen_text();
    assert!(
        screen
            .iter()
            .any(|l| l.contains("ORIC EXTENDED BASIC V1.1"))
    );
    assert_eq!(screen.iter().filter(|l| l.trim() == "Ready").count(), 1);
}

fn boot() -> Option<Oric> {
    let mut oric = oric()?;
    assert!(oric.run_until_ready(500));
    Some(oric)
}

fn type_and_wait(oric: &mut Oric, text: &str) {
    oric.type_text(text);
    while !oric.typing_done() {
        oric.run_frame();
    }
    for _ in 0..25 {
        oric.run_frame();
    }
}

fn dump(oric: &Oric) {
    for l in oric.screen_text() {
        println!("|{l}");
    }
}

#[test]
fn keyboard_and_basic() {
    let Some(mut oric) = boot() else { return };
    type_and_wait(&mut oric, "PRINT 6*7;\"OK\"\n");
    dump(&oric);
    assert!(oric.screen_text().iter().any(|l| l.trim() == "42 OK"));
}

#[test]
fn step_over_runs_a_whole_subroutine() {
    let Some(mut oric) = boot() else { return };
    // 0400: JSR 0410 ; NOP     0410: LDX #0 ; DEX ; BNE -3 ; RTS
    oric.bus.ram[0x400..0x404].copy_from_slice(&[0x20, 0x10, 0x04, 0xEA]);
    oric.bus.ram[0x410..0x416].copy_from_slice(&[0xA2, 0x00, 0xCA, 0xD0, 0xFD, 0x60]);
    oric.cpu.pc = 0x0400;
    oric.cpu.p |= rust6502::flags::I; // no IRQ: exact cycle count
    let start = oric.bus.cycles;
    oric.step_over();
    assert_eq!(oric.cpu.pc, 0x0403);
    // JSR 6 + LDX 2 + 256 × (DEX 2 + BNE 3) − 1 + RTS 6
    assert_eq!(oric.bus.cycles - start, 6 + 2 + 256 * 5 - 1 + 6);
    oric.step_over(); // NOP: single step
    assert_eq!(oric.cpu.pc, 0x0404);
}

fn screen_has(oric: &Oric, text: &str) -> bool {
    oric.screen_text().iter().any(|l| l.contains(text))
}

#[test]
fn loads_mushroom_from_tape() {
    let Some(mut oric) = oric() else { return };
    let Ok(tap) = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tapes/mushroom.tap")) else {
        return;
    };
    let tape = rustoric::Tape::from_tap(&tap).unwrap();
    assert_eq!(tape.programs[0].start, 0x1000);
    // Inserted at power-on: the motor must stay off through the boot.
    oric.insert_tape(tape);
    assert!(oric.run_until_ready(500));
    for _ in 0..50 {
        oric.run_frame();
    }
    assert_eq!(
        oric.bus.tape.as_ref().unwrap().progress(),
        0.0,
        "tape still before CLOAD"
    );
    type_and_wait(&mut oric, "CLOAD\"\"\n");
    let mut frames = 0;
    while !screen_has(&oric, "MUSHROOM  MANIA") {
        oric.run_frame();
        frames += 1;
        assert!(frames < 4000, "not loaded after 80 s");
    }
    println!("loaded and started in {frames} frames");
    for _ in 0..100 {
        oric.run_frame();
    }
    assert!(screen_has(&oric, "PRESS 1 OR 2 FOR NUMBER OF PLAYERS"));
}

#[test]
fn csave_then_cload_round_trip() {
    let Some(mut oric) = boot() else { return };
    type_and_wait(&mut oric, "10 PRINT \"HELLO\";21*2\n");
    oric.bus.recorder = Some(rustoric::Recorder::default());
    type_and_wait(&mut oric, "CSAVE\"TEST\"\n");
    while oric.bus.motor_on() {
        oric.run_frame();
    }
    let rec = oric.bus.recorder.take().unwrap();
    assert_eq!(rec.parity_errors, 0);
    let tap = rec.to_tap();
    let progs = rustoric::tape::programs(&tap).unwrap();
    assert_eq!(progs.len(), 1);
    assert_eq!(progs[0].name, "TEST");
    assert!(progs[0].basic);

    type_and_wait(&mut oric, "NEW\n");
    oric.insert_tape(rustoric::Tape::from_tap(&tap).unwrap());
    type_and_wait(&mut oric, "CLOAD\"\"\n");
    let mut frames = 0;
    while !oric.bus.tape.as_ref().unwrap().at_end() && oric.bus.motor_on() || frames < 10 {
        oric.run_frame();
        frames += 1;
        assert!(frames < 3000);
    }
    type_and_wait(&mut oric, "RUN\n");
    dump(&oric);
    assert!(screen_has(&oric, "HELLO 42"));
}

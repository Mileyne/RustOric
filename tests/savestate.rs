//! Save-state round trip (`--features serde`), with the Atmos ROM.
#![cfg(feature = "serde")]

use rustoric::{Oric, Snapshot};

#[test]
fn snapshot_json_round_trip_resumes_identically() {
    let Ok(rom) = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/basic11b.rom")) else {
        return;
    };
    let mut a = Oric::new(rom.clone()).unwrap();
    assert!(a.run_until_ready(500));
    // A program making sound and drawing, to exercise every chip.
    a.type_text("10 PING:FOR I=1 TO 3000:PRINT I;:NEXT\nRUN\n");
    while !a.typing_done() {
        a.run_frame();
    }
    for _ in 0..5 {
        a.run_frame();
    }
    let json = serde_json::to_string(&a.snapshot()).unwrap();

    let mut b = Oric::new(rom).unwrap();
    b.restore(serde_json::from_str::<Snapshot>(&json).unwrap())
        .unwrap();
    // Both machines must now run in lockstep, cycle for cycle.
    for _ in 0..200_000 {
        a.step();
        b.step();
        assert_eq!(a.cpu, b.cpu);
    }
    assert_eq!(a.bus.ram[..], b.bus.ram[..]);
    assert_eq!(a.bus.ay.regs, b.bus.ay.regs);
    assert_eq!(a.bus.cycles, b.bus.cycles);
    assert_eq!(
        a.bus.ula.frame, b.bus.ula.frame,
        "frame fully redrawn since"
    );
}

#[test]
fn restore_refuses_another_rom() {
    let Ok(rom) = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/basic11b.rom")) else {
        return;
    };
    let a = Oric::new(rom.clone()).unwrap();
    let snap = a.snapshot();
    let mut other = rom;
    other[0] ^= 1;
    let mut b = Oric::new(other).unwrap();
    assert!(b.restore(snap).is_err());
}

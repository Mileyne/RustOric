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

#[test]
fn snapshot_with_microdisc_mid_disk_access() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let (Ok(rom), Ok(eprom), Ok(dsk)) = (
        std::fs::read(format!("{dir}/roms/basic11b.rom")),
        std::fs::read(format!("{dir}/roms/microdis.rom")),
        std::fs::read(format!("{dir}/disks/sedoric3.dsk")),
    ) else {
        return;
    };
    let mut a = Oric::new(rom.clone()).unwrap();
    a.attach_microdisc(eprom.clone()).unwrap();
    a.insert_disk(0, rustoric::Disk::from_mfm(&dsk).unwrap())
        .unwrap();
    a.hard_reset();
    // Stop in the middle of the boot, while Sedoric is being loaded.
    while !a.bus.disk_interface.as_ref().unwrap().fdc().drq {
        a.step();
    }
    for _ in 0..50 {
        a.run_frame();
    }
    let json = serde_json::to_string(&a.snapshot()).unwrap();

    // Without a Microdisc, the state is refused.
    let mut plain = Oric::new(rom.clone()).unwrap();
    assert!(plain.restore(serde_json::from_str(&json).unwrap()).is_err());

    let mut b = Oric::new(rom).unwrap();
    b.attach_microdisc(eprom).unwrap();
    b.restore(serde_json::from_str(&json).unwrap()).unwrap();
    for _ in 0..300_000 {
        a.step();
        b.step();
        assert_eq!(a.cpu, b.cpu);
    }
    assert_eq!(a.bus.ram[..], b.bus.ram[..]);
    assert_eq!(a.disk(0), b.disk(0));
}

#[test]
fn snapshot_with_jasmin_mid_disk_access() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let (Ok(rom), Ok(jrom), Ok(mrom), Ok(dsk)) = (
        std::fs::read(format!("{dir}/roms/basic11b.rom")),
        std::fs::read(format!("{dir}/roms/jasmin.rom")),
        std::fs::read(format!("{dir}/roms/microdis.rom")),
        std::fs::read(format!("{dir}/disks/ftdos.dsk")),
    ) else {
        return;
    };
    let mut a = Oric::new(rom.clone()).unwrap();
    a.attach_jasmin(jrom.clone()).unwrap();
    a.insert_disk(0, rustoric::Disk::from_mfm(&dsk).unwrap())
        .unwrap();
    assert!(a.run_until_ready(500));
    a.jasmin_boot();
    // Stop while FT-DOS is being loaded (DRQ drives the IRQ line).
    while !a.bus.disk_interface.as_ref().unwrap().fdc().drq {
        a.step();
    }
    for _ in 0..30 {
        a.run_frame();
    }
    let json = serde_json::to_string(&a.snapshot()).unwrap();

    // With a Microdisc instead, the state is refused.
    let mut other = Oric::new(rom.clone()).unwrap();
    other.attach_microdisc(mrom).unwrap();
    assert!(other.restore(serde_json::from_str(&json).unwrap()).is_err());

    let mut b = Oric::new(rom).unwrap();
    b.attach_jasmin(jrom).unwrap();
    b.restore(serde_json::from_str(&json).unwrap()).unwrap();
    for _ in 0..300_000 {
        a.step();
        b.step();
        assert_eq!(a.cpu, b.cpu);
    }
    assert_eq!(a.bus.ram[..], b.bus.ram[..]);
    assert_eq!(a.disk(0), b.disk(0));
}

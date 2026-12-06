//! Microdisc tests with the Atmos ROM, the Microdisc EPROM
//! (roms/microdis.rom) and disk images in disks/ (skipped if absent).

use rustoric::{Disk, Oric};

fn file(path: &str) -> Option<Vec<u8>> {
    std::fs::read(format!("{}/{path}", env!("CARGO_MANIFEST_DIR"))).ok()
}

fn oric_with_disk(name: &str) -> Option<Oric> {
    let mut oric = Oric::new(file("roms/basic11b.rom")?).unwrap();
    oric.attach_microdisc(file("roms/microdis.rom")?).unwrap();
    let disk = Disk::from_mfm(&file(&format!("disks/{name}"))?).unwrap();
    oric.insert_disk(0, disk).unwrap();
    // Power up again with the disk in: the EPROM boots it.
    oric.hard_reset();
    Some(oric)
}

fn dump(oric: &Oric) {
    for l in oric.screen_text() {
        if !l.trim().is_empty() {
            println!("|{l}");
        }
    }
}

#[test]
fn boots_sedoric() {
    let Some(mut oric) = oric_with_disk("sedoric3.dsk") else {
        return;
    };
    boot_to_basic(&mut oric);
}

fn type_and_wait(oric: &mut Oric, text: &str, frames: u32) {
    oric.type_text(text);
    while !oric.typing_done() {
        oric.run_frame();
    }
    for _ in 0..frames {
        oric.run_frame();
    }
}

fn screen_has(oric: &Oric, text: &str) -> bool {
    oric.screen_text().iter().any(|l| l.contains(text))
}

/// The Sedoric 3 disk boots into a menu (its autorun program); any key
/// other than 1-9 leaves it for BASIC.
fn boot_to_basic(oric: &mut Oric) {
    let mut frames = 0;
    while !screen_has(oric, "Please select:") {
        oric.run_frame();
        frames += 1;
        assert!(frames < 1000, "Sedoric menu not reached");
    }
    assert!(screen_has(oric, "WELCOME TO SEDORIC DOS V3.0"));
    oric.type_text(" ");
    assert!(oric.run_until_ready(500), "BASIC prompt under Sedoric");
}

#[test]
fn sedoric_dir_save_and_load() {
    let Some(mut oric) = oric_with_disk("sedoric3.dsk") else {
        return;
    };
    boot_to_basic(&mut oric);
    type_and_wait(&mut oric, "DIR\n", 150);
    dump(&oric);
    assert!(
        screen_has(&oric, "sectors free")
            || screen_has(&oric, "SECTORS FREE")
            || screen_has(&oric, "free")
    );

    // One command at a time: keys pressed during a disk access are lost
    // (interrupts are masked), as on the real machine.
    for cmd in ["CLS", "10 PRINT \"DISK\";6*7", "SAVE \"TEST\""] {
        type_and_wait(&mut oric, &format!("{cmd}\n"), 100);
    }
    assert!(oric.disk(0).unwrap().dirty, "SAVE wrote to the disk");
    for cmd in ["NEW", "LOAD \"TEST\"", "RUN"] {
        type_and_wait(&mut oric, &format!("{cmd}\n"), 100);
    }
    dump(&oric);
    assert!(screen_has(&oric, "DISK 42"));
}

/// Slave disks (most TOSEC "[Sedoric]" images) hold no DOS: on a cold boot
/// Sedoric only loads its first 4 sectors and warns "DOS is altered", as on
/// a real machine. Boot a master disk, then swap.
#[test]
fn slave_disk_after_booting_a_master() {
    let Some(mut oric) = oric_with_disk("sedoric3.dsk") else {
        return;
    };
    let Some(slave) = file("disks/pacman.dsk") else {
        return;
    };
    boot_to_basic(&mut oric);
    oric.insert_disk(0, Disk::from_mfm(&slave).unwrap())
        .unwrap();
    type_and_wait(&mut oric, "DIR\n", 150);
    dump(&oric);
    assert!(screen_has(&oric, "Files"));
}

#[test]
fn slave_disk_cold_boot_warns() {
    let Some(mut oric) = oric_with_disk("pacman.dsk") else {
        return;
    };
    for _ in 0..300 {
        oric.run_frame();
    }
    assert!(screen_has(&oric, "DOS is altered"));
}

/// Second drive: Sedoric names it in the command (`DIR B:`); a plain `DIR`
/// stays on the current drive (A).
#[test]
fn directory_of_drive_b() {
    let Some(mut oric) = oric_with_disk("sedoric3.dsk") else {
        return;
    };
    let Some(slave) = file("disks/pacman.dsk") else {
        return;
    };
    oric.insert_disk(1, Disk::from_mfm(&slave).unwrap())
        .unwrap();
    boot_to_basic(&mut oric);
    type_and_wait(&mut oric, "DIR B:\n", 200);
    dump(&oric);
    assert!(screen_has(&oric, "Drive B"));
    assert!(screen_has(&oric, "PACMAN   .COM"));
}

/// With an empty drive A the machine starts in BASIC instead of waiting on
/// the EPROM's "No Operating System on Disc".
#[test]
fn empty_drive_starts_in_basic() {
    let (Ok(rom), Ok(eprom)) = (
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/basic11b.rom")),
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/microdis.rom")),
    ) else {
        return;
    };
    let mut oric = Oric::new(rom).unwrap();
    oric.attach_microdisc(eprom).unwrap();
    assert!(oric.run_until_ready(500));
    oric.hard_reset();
    assert!(oric.run_until_ready(500));
}

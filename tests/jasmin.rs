//! Jasmin tests with the Atmos ROM, the Jasmin boot ROM (roms/jasmin.rom)
//! and disk images in disks/ (skipped if absent).

use rustoric::{Disk, Oric};

fn file(path: &str) -> Option<Vec<u8>> {
    std::fs::read(format!("{}/{path}", env!("CARGO_MANIFEST_DIR"))).ok()
}

/// Power on with a Jasmin (BASIC first), then press its BOOT button.
fn jasmin(disk: Option<&str>) -> Option<Oric> {
    let mut oric = Oric::new(file("roms/basic11b.rom")?).unwrap();
    oric.attach_jasmin(file("roms/jasmin.rom")?).unwrap();
    if let Some(name) = disk {
        let d = Disk::from_mfm(&file(&format!("disks/{name}"))?).unwrap();
        oric.insert_disk(0, d).unwrap();
    }
    assert!(oric.run_until_ready(500), "BASIC before the BOOT button");
    assert!(oric.jasmin_boot());
    Some(oric)
}

fn dump(oric: &Oric) {
    for l in oric.screen_text() {
        if !l.trim().is_empty() {
            println!("|{l}");
        }
    }
}

fn screen_has(oric: &Oric, text: &str) -> bool {
    oric.screen_text().iter().any(|l| l.contains(text))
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

/// The boot ROM waits ~2.5 s, loads the DOS; FT-DOS 3.2 then shows its
/// banner for about 6 s before BASIC takes over.
fn boot_dos(oric: &mut Oric, banner: Option<&str>) {
    let mut frames = 0;
    let mut seen_banner = false;
    while frames < 1000 {
        oric.run_frame();
        frames += 1;
        seen_banner |= banner.is_some_and(|b| screen_has(oric, b));
        if frames > 150 && !screen_has(oric, "BOOTING") && screen_has(oric, "Ready") {
            break;
        }
    }
    assert!(banner.is_none() || seen_banner, "DOS banner not shown");
    assert!(screen_has(oric, "Ready"), "BASIC under the DOS");
}

fn boot_ftdos(oric: &mut Oric) {
    boot_dos(oric, Some("T.R.A.N. DISK OPERATING SYSTEM V 3-2"));
}

#[test]
fn no_disk_fails_back_to_basic() {
    let Some(mut oric) = jasmin(None) else {
        return;
    };
    // The message shows until BASIC cold-starts again.
    let mut seen = false;
    for _ in 0..300 {
        oric.run_frame();
        seen |= screen_has(&oric, "BOOTING FAILED");
    }
    dump(&oric);
    assert!(seen, "BOOTING FAILED shown");
    assert!(screen_has(&oric, "BYTES FREE"), "BASIC started again");
}

#[test]
fn ftdos_boots_and_catalogues() {
    let Some(mut oric) = jasmin(Some("ftdos.dsk")) else {
        return;
    };
    boot_ftdos(&mut oric);
    type_and_wait(&mut oric, "CLS\n", 20);
    type_and_wait(&mut oric, "!CAT 0\n", 200);
    dump(&oric);
    assert!(screen_has(&oric, "REPERTOR.BAS"));
    assert!(screen_has(&oric, "1063  SECTORS FREE"));
}

#[test]
fn ftdos_save_and_load() {
    let Some(mut oric) = jasmin(Some("ftdos.dsk")) else {
        return;
    };
    boot_ftdos(&mut oric);
    // One command at a time: keys are lost during disk accesses.
    for cmd in ["10 PRINT \"JASMIN\";6*7", "!SAVE \"TEST\""] {
        type_and_wait(&mut oric, &format!("{cmd}\n"), 150);
    }
    assert!(oric.disk(0).unwrap().dirty, "SAVE wrote to the disk");
    for cmd in ["NEW", "CLS", "!LOAD \"TEST\"", "RUN"] {
        type_and_wait(&mut oric, &format!("{cmd}\n"), 150);
    }
    dump(&oric);
    assert!(screen_has(&oric, "JASMIN 42"));
}

#[test]
fn goog_loads_and_runs() {
    let Some(mut oric) = jasmin(Some("goog.dsk")) else {
        return;
    };
    boot_dos(&mut oric, None);
    type_and_wait(&mut oric, "!LOAD \"GOOG\"\n", 300);
    type_and_wait(&mut oric, "RUN\n", 500);
    dump(&oric);
    assert!(screen_has(&oric, "JEU DU GOOG"));
}

/// Pinforic (Infocom interpreter) boots from both interfaces; on the Jasmin
/// it retries any read whose final status is not 0.
#[test]
fn pinforic_boots() {
    let Some(mut oric) = jasmin(Some("sorcerer.dsk")) else {
        return;
    };
    for _ in 0..800 {
        oric.run_frame();
    }
    dump(&oric);
    assert!(screen_has(&oric, "Twisted Forest"));
}

#[test]
fn boot_sector_detection() {
    let check = |name: &str, jasmin: bool| {
        if let Some(img) = file(&format!("disks/{name}")) {
            assert_eq!(
                Disk::from_mfm(&img).unwrap().boots_on_jasmin(),
                jasmin,
                "{name}"
            );
        }
    };
    check("ftdos.dsk", true);
    check("goog.dsk", true);
    check("sedoric3.dsk", false);
    check("pacman.dsk", false);
    check("sorcerer.dsk", false); // Pinforic: both interfaces
}

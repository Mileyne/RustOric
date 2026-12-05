//! Boots every .dsk of a folder of zips (on a Jasmin when the boot sector
//! is written for one, else on a Microdisc) and reports the screen.
use rustoric::{Disk, Oric};
use std::io::Read;
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let rom = std::fs::read("roms/basic11b.rom").unwrap();
    let eprom = std::fs::read("roms/microdis.rom").unwrap();
    let jasmin = std::fs::read("roms/jasmin.rom").ok();
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    let (mut ok, mut altered, mut other) = (0, 0, 0);
    for path in entries {
        if path.extension().and_then(|e| e.to_str()) != Some("zip") {
            continue;
        }
        let mut z = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut data = Vec::new();
        let name = (0..z.len())
            .map(|i| z.by_index(i).unwrap().name().to_string())
            .find(|n| n.to_lowercase().ends_with(".dsk"));
        let Some(name) = name else { continue };
        z.by_name(&name).unwrap().read_to_end(&mut data).unwrap();
        let disk = match Disk::from_mfm(&data) {
            Ok(d) => d,
            Err(e) => {
                println!("FORMAT {e}: {name}");
                other += 1;
                continue;
            }
        };
        let mut oric = Oric::new(rom.clone()).unwrap();
        let on_jasmin = disk.boots_on_jasmin() && jasmin.is_some();
        if on_jasmin {
            oric.attach_jasmin(jasmin.clone().unwrap()).unwrap();
        } else {
            oric.attach_microdisc(eprom.clone()).unwrap();
        }
        oric.insert_disk(0, disk).unwrap();
        if on_jasmin {
            oric.run_until_ready(500);
            oric.jasmin_boot();
        }
        for _ in 0..1500 {
            oric.run_frame();
        }
        let screen: Vec<String> = oric
            .screen_text()
            .into_iter()
            .filter(|l| !l.trim().is_empty())
            .collect();
        let text = screen.join(" / ");
        let tag = if text.contains("altered") {
            altered += 1;
            "ALTERED"
        } else if oric.cpu.jammed {
            other += 1;
            "JAM"
        } else {
            ok += 1;
            "ok"
        };
        let short: String = text.chars().filter(|c| !c.is_control()).take(110).collect();
        println!("{tag:7} {:<60.60} | {short}", name);
    }
    println!("ok {ok}, altered {altered}, other {other}");
}

//! Video extension (not on the real Oric) driven from BASIC, with the Atmos
//! ROM (skipped if absent).

use rustoric::Oric;
use rustoric::ula::WIDTH;

fn oric(ext: bool) -> Option<Oric> {
    let rom = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/basic11b.rom")).ok()?;
    let mut oric = Oric::new(rom).unwrap();
    if ext {
        oric.attach_ula_ext();
    }
    assert!(oric.run_until_ready(500));
    Some(oric)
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

#[test]
fn registers_absent_without_the_extension() {
    let Some(mut oric) = oric(false) else {
        return;
    };
    type_and_wait(&mut oric, "PRINT PEEK(#38F)\n", 20);
    assert!(!oric.screen_text().iter().any(|l| l.trim() == "225"));
    let Some(mut oric) = self::oric(true) else {
        return;
    };
    type_and_wait(&mut oric, "PRINT PEEK(#38F)\n", 20);
    assert!(oric.screen_text().iter().any(|l| l.trim() == "225"));
}

#[test]
fn basic_draws_in_separate_colours() {
    let Some(mut oric) = oric(true) else {
        return;
    };
    // Lines 0-9: paper red, ink blue; the ROM's CURSET sets one pixel.
    for cmd in [
        "HIRES",
        "POKE #380,1",
        "FOR I=0 TO 399:POKE #7800+I,#14:NEXT",
        "CURSET 30,5,1",
    ] {
        type_and_wait(&mut oric, &format!("{cmd}\n"), 200);
    }
    for _ in 0..100 {
        oric.run_frame();
    }
    let px = |x: usize, y: usize| oric.bus.ula.frame[y * WIDTH + x];
    assert_eq!(px(30, 5), 4, "pixel in the ink colour");
    assert_eq!(px(31, 5), 1, "paper around it");
    assert_eq!(px(0, 0), 1, "no attribute cell in the first column");

    // Back to the stock picture: the same bitmap in white on black.
    type_and_wait(&mut oric, "POKE #380,0\n", 5);
    let px = |x: usize, y: usize| oric.bus.ula.frame[y * WIDTH + x];
    assert_eq!(px(30, 5), 7);
    assert_eq!(px(31, 5), 0);
}

/// The README example: a checkerboard of 6×8 cells, paper = (column + row)
/// mod 8 and ink = 7 − paper, filled by a machine-code routine; the circles
/// drawn by the ROM take each cell's ink.
#[test]
fn readme_demo_checkerboard() {
    let Some(mut oric) = oric(true) else {
        return;
    };
    type_and_wait(
        &mut oric,
        "HIMEM #76FF\n10 HIRES:POKE #380,1\n\
         20 FOR I=0 TO 82:READ B:POKE #7700+I,B:NEXT\n30 CALL #7700\n\
         40 CURSET 120,100,1:CIRCLE 90,1:CIRCLE 45,1\n\
         100 DATA 169,0,141,39,119,169,120,141,40,119,169,0,141,80,119,169,25\n\
         110 DATA 141,81,119,169,8,141,82,119,160,39,152,24,109,80,119,41,7,170\n\
         120 DATA 189,72,119,153,0,120,136,16,239,24,173,39,119,105,40,141,39\n\
         130 DATA 119,144,3,238,40,119,206,82,119,208,218,238,80,119,206,81,119\n\
         140 DATA 208,205,96,7,22,37,52,67,82,97,112,0,0,0\nRUN\n",
        300,
    );
    let frame = &oric.bus.ula.frame;
    let mut circles = 0;
    for y in 0..200 {
        for x in 0..WIDTH {
            let paper = ((x / 6 + y / 8) & 7) as u8;
            let c = frame[y * WIDTH + x];
            assert!(c == paper || c == 7 - paper, "x {x}, y {y}: colour {c}");
            circles += (c != paper) as u32;
        }
    }
    assert!(circles > 800, "circles drawn ({circles} pixels)");
}

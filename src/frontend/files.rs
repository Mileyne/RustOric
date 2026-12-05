//! Tape files: a .tap image, or a .zip archive holding one.
//!
//! In an archive, the first `.tap` entry (in name order) is used; failing
//! that, the first file starting with a 16h synchro byte (many Oric tapes
//! circulate without an extension). macOS metadata (`__MACOSX/`, `._*`) is
//! ignored.

use std::io::{Cursor, Read};
use std::path::Path;

/// Reads a tape image from `path`; returns its bytes and a description of
/// where it came from.
pub fn read_tape(path: &str) -> Result<(Vec<u8>, String), String> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let is_zip = Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        || data.starts_with(b"PK\x03\x04");
    if !is_zip {
        return Ok((data, path.to_string()));
    }
    let (name, tap) = tap_from_zip(&data).map_err(|e| format!("{path}: {e}"))?;
    Ok((tap, format!("{path} → {name}")))
}

fn tap_from_zip(data: &[u8]) -> Result<(String, Vec<u8>), String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(data)).map_err(|e| format!("invalid zip: {e}"))?;
    let mut names: Vec<String> = archive
        .file_names()
        .filter(|n| !n.ends_with('/') && !n.starts_with("__MACOSX/"))
        .filter(|n| !n.rsplit('/').next().unwrap_or(n).starts_with("._"))
        .map(String::from)
        .collect();
    names.sort();
    let mut read = |name: &str| -> Result<Vec<u8>, String> {
        let mut f = archive.by_name(name).map_err(|e| format!("{name}: {e}"))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)
            .map_err(|e| format!("{name}: {e}"))?;
        Ok(buf)
    };
    let taps: Vec<&String> = names
        .iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".tap"))
        .collect();
    if let Some(first) = taps.first() {
        if taps.len() > 1 {
            println!("{} .tap files in the archive, using {first}", taps.len());
        }
        return Ok((first.to_string(), read(first)?));
    }
    for name in &names {
        let buf = read(name)?;
        if buf.first() == Some(&0x16) {
            return Ok((name.clone(), buf));
        }
    }
    Err("no tape image (.tap) in the archive".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn picks_the_first_tap_entry() {
        let z = make_zip(&[
            ("readme.txt", b"hello"),
            ("__MACOSX/._b.tap", b"junk"),
            ("games/B.TAP", b"\x16b"),
            ("games/a.tap", b"\x16a"),
        ]);
        assert_eq!(
            tap_from_zip(&z).unwrap(),
            ("games/B.TAP".to_string(), b"\x16b".to_vec())
        );
    }

    #[test]
    fn falls_back_to_synchro_byte_without_extension() {
        let z = make_zip(&[("info.txt", b"x"), ("MUSHROOM", b"\x16\x16\x16\x24")]);
        assert_eq!(tap_from_zip(&z).unwrap().0, "MUSHROOM");
        let z = make_zip(&[("info.txt", b"x")]);
        assert!(tap_from_zip(&z).is_err());
    }
}

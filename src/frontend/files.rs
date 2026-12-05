//! Media files: tapes (.tap) and disks (.dsk, MFM_DISK format), plain or
//! inside a .zip archive.
//!
//! The type is recognised by content (an MFM_DISK signature, or a 16h
//! synchro byte for tapes, many of which circulate without an extension).
//! In an archive, the first `.dsk` entry (in name order) is used, else the
//! first `.tap`, else the first file whose content is recognised; macOS
//! metadata (`__MACOSX/`, `._*`) is ignored.

use std::io::{Cursor, Read};
use std::path::Path;

pub enum Kind {
    Tape,
    Disk,
}

pub struct Media {
    pub kind: Kind,
    pub data: Vec<u8>,
    /// Where it came from, for messages.
    pub source: String,
    /// The file can be written back (a plain .dsk, not inside an archive).
    pub writable: bool,
}

fn sniff(name: &str, data: &[u8]) -> Option<Kind> {
    let lower = name.to_ascii_lowercase();
    if data.starts_with(b"MFM_DISK") || lower.ends_with(".dsk") {
        Some(Kind::Disk)
    } else if lower.ends_with(".tap") || data.first() == Some(&0x16) {
        Some(Kind::Tape)
    } else {
        None
    }
}

pub fn read_media(path: &str) -> Result<Media, String> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let is_zip = Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        || data.starts_with(b"PK\x03\x04");
    if !is_zip {
        let kind =
            sniff(path, &data).ok_or_else(|| format!("{path}: neither a tape nor a disk image"))?;
        let writable = matches!(kind, Kind::Disk);
        return Ok(Media {
            kind,
            data,
            source: path.to_string(),
            writable,
        });
    }
    let (name, kind, data) = from_zip(&data).map_err(|e| format!("{path}: {e}"))?;
    Ok(Media {
        kind,
        data,
        source: format!("{path} → {name}"),
        writable: false,
    })
}

fn from_zip(data: &[u8]) -> Result<(String, Kind, Vec<u8>), String> {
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
    let with_ext = |ext: &str| {
        names
            .iter()
            .filter(|n| n.to_ascii_lowercase().ends_with(ext))
            .cloned()
            .collect::<Vec<_>>()
    };
    for (ext, kind) in [(".dsk", Kind::Disk), (".tap", Kind::Tape)] {
        let found = with_ext(ext);
        if let Some(first) = found.first() {
            if found.len() > 1 {
                println!("{} {ext} files in the archive, using {first}", found.len());
            }
            return Ok((first.clone(), kind, read(first)?));
        }
    }
    for name in &names {
        let buf = read(name)?;
        if let Some(kind) = sniff(name, &buf) {
            return Ok((name.clone(), kind, buf));
        }
    }
    Err("no tape or disk image in the archive".into())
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

    fn pick(z: &[u8]) -> (String, bool, Vec<u8>) {
        let (n, k, d) = from_zip(z).unwrap();
        (n, matches!(k, Kind::Disk), d)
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
            pick(&z),
            ("games/B.TAP".to_string(), false, b"\x16b".to_vec())
        );
    }

    #[test]
    fn disks_come_first_then_content_sniffing() {
        let z = make_zip(&[("a.tap", b"\x16"), ("game.DSK", b"MFM_DISK")]);
        assert_eq!(pick(&z).0, "game.DSK");
        assert!(pick(&z).1);
        let z = make_zip(&[("info.txt", b"x"), ("MUSHROOM", b"\x16\x16\x16\x24")]);
        assert_eq!(pick(&z).0, "MUSHROOM");
        let z = make_zip(&[("IMAGE", b"MFM_DISK....")]);
        assert!(pick(&z).1);
        let z = make_zip(&[("info.txt", b"x")]);
        assert!(from_zip(&z).is_err());
    }
}

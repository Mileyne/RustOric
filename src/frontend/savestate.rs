//! Save states — one slot per program, F5 = save, F6 = load (as in
//! Macoleco, where they are F1/F2: the Oric keeps F1-F4).
//!
//! Stored as JSON in `~/Library/Application Support/RustOric/saves/<key>.json`
//! (the platform data directory elsewhere), `<key>` being the name of the
//! last tape inserted, or `basic`. The state holds the whole machine
//! (`rustoric::Snapshot`: CPU with its interrupt pipeline, RAM, VIA, AY,
//! ULA, tape and its position) and the hash of the ROM it was taken with.

use std::path::PathBuf;

use rustoric::{Oric, Snapshot};
use serde::{Deserialize, Serialize};

/// Bumped when the file layout changes incompatibly.
const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct SaveFile {
    version: u32,
    key: String,
    state: Snapshot,
}

fn saves_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("RustOric")
        .join("saves")
}

fn path_for(key: &str) -> PathBuf {
    let safe: String = key
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.()[]".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    saves_dir().join(format!("{safe}.json"))
}

pub fn save(oric: &Oric, key: &str) -> Result<PathBuf, String> {
    let file = SaveFile {
        version: FORMAT_VERSION,
        key: key.to_string(),
        state: oric.snapshot(),
    };
    let json = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(saves_dir()).map_err(|e| e.to_string())?;
    let path = path_for(key);
    // Write then rename: a crash mid-write never corrupts the slot.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn load(oric: &mut Oric, key: &str) -> Result<PathBuf, String> {
    let path = path_for(key);
    let data = std::fs::read(&path).map_err(|_| "aucune sauvegarde".to_string())?;
    let file: SaveFile = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    if file.version != FORMAT_VERSION {
        return Err(format!("format v{} non supporté", file.version));
    }
    oric.restore(file.state).map_err(|e| match e.as_str() {
        "state saved with another ROM" => "sauvegarde faite avec une autre ROM".to_string(),
        _ => e,
    })?;
    Ok(path)
}

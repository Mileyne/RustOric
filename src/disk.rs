//! Floppy disk images in the `MFM_DISK` format (Euphoric / Oricutron), the
//! format of the Oric disk collections.
//!
//! Header (256 bytes): `MFM_DISK`, then little-endian u32 side count, track
//! count and geometry (1: all tracks of side 0, then side 1; 2: tracks
//! interleaved side by side). Each track is stored as its raw decoded byte
//! stream: 6400 bytes = one revolution at 300 rpm and 250 kbit/s (32 µs per
//! byte), gaps, sync bytes and address marks included. The controller works
//! on this stream directly, so formatting and copy protections that rely on
//! the track layout behave as on a real drive.

pub const TRACK_LEN: usize = 6400;
const HEADER_LEN: usize = 256;
const SIGNATURE: &[u8; 8] = b"MFM_DISK";

/// CRC-16/CCITT as used by the WD177x/179x (initial value FFFFh, the three
/// A1h sync bytes included in the computation).
pub fn crc16(init: u16, data: &[u8]) -> u16 {
    let mut crc = init;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// A sector ID field found in a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectorId {
    /// Offset of the FEh address mark in the track.
    pub pos: usize,
    pub track: u8,
    pub side: u8,
    pub sector: u8,
    pub size_code: u8,
    pub crc_ok: bool,
}

impl SectorId {
    pub fn size(&self) -> usize {
        128 << (self.size_code & 3)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Disk {
    pub sides: usize,
    pub tracks: usize,
    pub geometry: u32,
    /// `sides × tracks` raw tracks, indexed by `side * tracks + track`.
    pub data: Vec<Vec<u8>>,
    pub write_protected: bool,
    /// Modified since loaded.
    pub dirty: bool,
}

impl Disk {
    pub fn from_mfm(image: &[u8]) -> Result<Self, String> {
        if image.len() < HEADER_LEN || &image[..8] != SIGNATURE {
            return Err("not an MFM_DISK image".into());
        }
        let word = |i: usize| u32::from_le_bytes(image[i..i + 4].try_into().unwrap());
        let (sides, tracks, geometry) = (word(8) as usize, word(12) as usize, word(16));
        if !(1..=2).contains(&sides) || !(1..=100).contains(&tracks) {
            return Err(format!(
                "unsupported geometry: {sides} sides, {tracks} tracks"
            ));
        }
        // Some images are shorter than their header says (a missing second
        // side, partial dumps): the missing tracks read as unformatted.
        let mut data = vec![Vec::new(); sides * tracks];
        for side in 0..sides {
            for track in 0..tracks {
                let index = match geometry {
                    2 => track * sides + side,
                    _ => side * tracks + track,
                };
                let off = HEADER_LEN + index * TRACK_LEN;
                data[side * tracks + track] = match image.get(off..off + TRACK_LEN) {
                    Some(t) => t.to_vec(),
                    None => vec![0x4E; TRACK_LEN],
                };
            }
        }
        Ok(Disk {
            sides,
            tracks,
            geometry,
            data,
            write_protected: false,
            dirty: false,
        })
    }

    /// An unformatted disk (no ID fields: everything reads as Record Not
    /// Found until it is formatted).
    pub fn blank(sides: usize, tracks: usize) -> Self {
        Disk {
            sides,
            tracks,
            geometry: 1,
            data: vec![vec![0x4E; TRACK_LEN]; sides * tracks],
            write_protected: false,
            dirty: false,
        }
    }

    pub fn to_mfm(&self) -> Vec<u8> {
        let mut out = vec![0u8; HEADER_LEN + self.sides * self.tracks * TRACK_LEN];
        out[..8].copy_from_slice(SIGNATURE);
        out[8..12].copy_from_slice(&(self.sides as u32).to_le_bytes());
        out[12..16].copy_from_slice(&(self.tracks as u32).to_le_bytes());
        out[16..20].copy_from_slice(&self.geometry.to_le_bytes());
        for side in 0..self.sides {
            for track in 0..self.tracks {
                let index = match self.geometry {
                    2 => track * self.sides + side,
                    _ => side * self.tracks + track,
                };
                let off = HEADER_LEN + index * TRACK_LEN;
                out[off..off + TRACK_LEN].copy_from_slice(&self.data[side * self.tracks + track]);
            }
        }
        out
    }

    /// Raw track under the head, if it exists on the disk.
    pub fn track(&self, side: usize, track: usize) -> Option<&[u8]> {
        (side < self.sides && track < self.tracks)
            .then(|| self.data[side * self.tracks + track].as_slice())
    }

    pub fn track_mut(&mut self, side: usize, track: usize) -> Option<&mut Vec<u8>> {
        (side < self.sides && track < self.tracks)
            .then(|| &mut self.data[side * self.tracks + track])
    }

    /// ID fields of a track, in rotation order.
    pub fn ids(&self, side: usize, track: usize) -> Vec<SectorId> {
        let Some(t) = self.track(side, track) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for pos in 3..t.len().saturating_sub(6) {
            if t[pos] == 0xFE && t[pos - 3..pos] == [0xA1; 3] {
                let crc = crc16(0xFFFF, &t[pos - 3..pos + 5]);
                ids.push(SectorId {
                    pos,
                    track: t[pos + 1],
                    side: t[pos + 2],
                    sector: t[pos + 3],
                    size_code: t[pos + 4],
                    crc_ok: crc == u16::from_be_bytes([t[pos + 5], t[pos + 6]]),
                });
            }
        }
        ids
    }

    /// Offset of the data address mark (FBh / F8h) following an ID field,
    /// within the 43-byte window of the WD179x.
    pub fn data_mark(&self, side: usize, track: usize, id: &SectorId) -> Option<usize> {
        let t = self.track(side, track)?;
        (id.pos + 7..id.pos + 7 + 43)
            .find(|&p| p + 1 < t.len() && t[p - 3..p] == [0xA1; 3] && matches!(t[p], 0xF8..=0xFB))
    }

    /// The boot sector (track 0, sector 1) is written for a Jasmin: its
    /// code addresses the Jasmin registers (03F4h-03FFh) clearly more than
    /// the Microdisc ones (0310h-0318h). Disks for both interfaces exist
    /// (Pinforic): they count as Microdisc disks.
    pub fn boots_on_jasmin(&self) -> bool {
        let Some(boot) = self.read_sector(0, 0, 1) else {
            return false;
        };
        let refs = |low: std::ops::RangeInclusive<u8>| {
            boot.windows(2)
                .filter(|w| w[1] == 0x03 && low.contains(&w[0]))
                .count()
        };
        let jasmin = refs(0xF4..=0xFF);
        jasmin >= 8 && jasmin > refs(0x10..=0x18)
    }

    /// Reads a sector by its ID (convenience for tests and tools).
    pub fn read_sector(&self, side: usize, track: usize, sector: u8) -> Option<Vec<u8>> {
        let id = self
            .ids(side, track)
            .into_iter()
            .find(|i| i.sector == sector)?;
        let mark = self.data_mark(side, track, &id)?;
        let t = self.track(side, track)?;
        t.get(mark + 1..mark + 1 + id.size()).map(|s| s.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_of_an_id_field() {
        // A1 A1 A1 FE 00 00 01 01 → FA0C (seen in real images).
        assert_eq!(crc16(0xFFFF, &[0xA1, 0xA1, 0xA1, 0xFE, 0, 0, 1, 1]), 0xFA0C);
    }

    #[test]
    fn rejects_other_formats() {
        assert!(Disk::from_mfm(b"ORICDISK").is_err());
        let mut img = vec![0u8; 256];
        img[..8].copy_from_slice(SIGNATURE);
        img[8] = 3;
        img[12] = 42;
        assert!(Disk::from_mfm(&img).is_err(), "3 sides");
    }

    #[test]
    fn short_images_get_unformatted_tracks_and_round_trip() {
        let mut img = vec![0u8; 256 + TRACK_LEN];
        img[..8].copy_from_slice(SIGNATURE);
        img[8] = 2;
        img[12] = 40;
        img[16] = 1;
        img[256] = 0x12;
        let d = Disk::from_mfm(&img).unwrap();
        assert_eq!(d.track(0, 0).unwrap()[0], 0x12);
        assert!(d.ids(1, 39).is_empty());
        let full = d.to_mfm();
        assert_eq!(full.len(), 256 + 80 * TRACK_LEN);
        assert_eq!(Disk::from_mfm(&full).unwrap(), d);
    }
}

//! Cassette: .tap images played as a real signal on VIA CB1, and recording
//! of the signal written on PB7.
//!
//! Format (fast mode, from the ROM routines at E65Eh/E6C9h): each bit starts
//! with a rising edge; the ROM measures edge-to-edge time with Timer 2 and
//! reads ≤ 500 cycles as 1. The writer produces a 1 as two half-periods of
//! 210 cycles and a 0 as 210 + 418 cycles (Timer 1 latch D0h / 1A0h in
//! free-run mode). A byte is a 0 start bit, 8 data bits LSB first, an odd
//! parity bit and three 1 stop bits.
//!
//! A .tap file is the byte stream: 16h synchro bytes, 24h, a 9-byte header
//! (end and start addresses big-endian at offsets 4-7), a null-terminated
//! name, then the data. The ROM needs more synchro bytes than files usually
//! hold and a pause after the name (it prints "Loading…"), both added here.

const HALF_SHORT: u32 = 210;
const HALF_LONG: u32 = 418;
/// Edge-to-edge threshold used by the ROM (T2 high byte ≥ FEh).
const ONE_MAX: u64 = 500;

const LEAD_IN_BITS: usize = 2000;
const EXTRA_SYNC: usize = 64;
const GAP_BITS: usize = 200;

#[derive(Debug)]
pub struct TapError(pub String);

impl std::fmt::Display for TapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TapError {}

/// A program found in a .tap image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapProgram {
    pub name: String,
    pub start: u16,
    pub end: u16,
    pub basic: bool,
    pub autorun: bool,
}

/// Splits a .tap image into (header + name, data) byte blocks.
/// A program with its synchro + header + name bytes and its data bytes.
type Block<'a> = (TapProgram, &'a [u8], &'a [u8]);

fn parse(tap: &[u8]) -> Result<Vec<Block<'_>>, TapError> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tap.len() {
        let sync_start = i;
        while i < tap.len() && tap[i] == 0x16 {
            i += 1;
        }
        if i == tap.len() {
            break;
        }
        if i == sync_start || tap[i] != 0x24 {
            return Err(TapError(format!(
                "synchro 16h…24h expected at offset {sync_start}"
            )));
        }
        i += 1;
        let hdr = tap
            .get(i..i + 9)
            .ok_or_else(|| TapError("truncated header".into()))?;
        let end = u16::from_be_bytes([hdr[4], hdr[5]]);
        let start = u16::from_be_bytes([hdr[6], hdr[7]]);
        i += 9;
        let name_len = tap[i..]
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| TapError("unterminated name".into()))?;
        let name = tap[i..i + name_len].iter().map(|&b| b as char).collect();
        i += name_len + 1;
        let header = &tap[sync_start..i];
        let len = (end as usize + 1)
            .checked_sub(start as usize)
            .ok_or_else(|| TapError("end address before start address".into()))?;
        let data = tap
            .get(i..i + len)
            .ok_or_else(|| TapError("truncated data".into()))?;
        i += len;
        out.push((
            TapProgram {
                name,
                start,
                end,
                basic: hdr[2] == 0,
                autorun: hdr[3] != 0,
            },
            header,
            data,
        ));
    }
    Ok(out)
}

/// Lists the programs of a .tap image.
pub fn programs(tap: &[u8]) -> Result<Vec<TapProgram>, TapError> {
    Ok(parse(tap)?.into_iter().map(|(p, _, _)| p).collect())
}

fn push_byte(bits: &mut Vec<bool>, b: u8) {
    bits.push(false);
    for i in 0..8 {
        bits.push(b >> i & 1 != 0);
    }
    bits.push(b.count_ones().is_multiple_of(2));
    bits.extend([true; 3]);
}

/// Tape player: a .tap image turned into a bit stream.
///
/// Saved as the .tap image plus the position; the bit stream is rebuilt.
#[derive(Debug, Clone)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(into = "TapeState", try_from = "TapeState")
)]
pub struct Tape {
    tap: Vec<u8>,
    bits: Vec<bool>,
    pos: usize,
    /// Cycles elapsed in the current bit.
    phase: u32,
    pub programs: Vec<TapProgram>,
}

impl Tape {
    pub fn from_tap(tap: &[u8]) -> Result<Self, TapError> {
        let parsed = parse(tap)?;
        if parsed.is_empty() {
            return Err(TapError("no program in the image".into()));
        }
        let mut bits = Vec::new();
        for (_, header, data) in &parsed {
            bits.extend([true; LEAD_IN_BITS]);
            for _ in 0..EXTRA_SYNC {
                push_byte(&mut bits, 0x16);
            }
            for &b in *header {
                push_byte(&mut bits, b);
            }
            bits.extend([true; GAP_BITS]);
            for &b in *data {
                push_byte(&mut bits, b);
            }
        }
        bits.extend([true; LEAD_IN_BITS]);
        Ok(Tape {
            tap: tap.to_vec(),
            bits,
            pos: 0,
            phase: 0,
            programs: parsed.into_iter().map(|(p, _, _)| p).collect(),
        })
    }

    /// The .tap image being played.
    pub fn image(&self) -> &[u8] {
        &self.tap
    }

    pub fn rewind(&mut self) {
        self.pos = 0;
        self.phase = 0;
    }

    pub fn at_end(&self) -> bool {
        self.pos >= self.bits.len()
    }

    /// Fraction played, 0.0 to 1.0.
    pub fn progress(&self) -> f32 {
        self.pos as f32 / self.bits.len() as f32
    }

    /// Signal level now (high during the first half of each bit).
    pub fn level(&self) -> bool {
        !self.at_end() && self.phase < HALF_SHORT
    }

    /// One cycle with the motor running.
    pub fn tick(&mut self) {
        let Some(&bit) = self.bits.get(self.pos) else {
            return;
        };
        self.phase += 1;
        let len = HALF_SHORT + if bit { HALF_SHORT } else { HALF_LONG };
        if self.phase >= len {
            self.phase = 0;
            self.pos += 1;
        }
    }
}

#[cfg(feature = "serde")]
#[derive(serde::Serialize, serde::Deserialize)]
struct TapeState {
    tap: Vec<u8>,
    pos: usize,
    phase: u32,
}

#[cfg(feature = "serde")]
impl From<Tape> for TapeState {
    fn from(t: Tape) -> Self {
        TapeState {
            tap: t.tap,
            pos: t.pos,
            phase: t.phase,
        }
    }
}

#[cfg(feature = "serde")]
impl TryFrom<TapeState> for Tape {
    type Error = TapError;
    fn try_from(s: TapeState) -> Result<Self, TapError> {
        let mut t = Tape::from_tap(&s.tap)?;
        if s.pos > t.bits.len() {
            return Err(TapError("tape position past the end".into()));
        }
        t.pos = s.pos;
        t.phase = s.phase;
        Ok(t)
    }
}

/// Recorder: decodes the PB7 output back into bytes.
#[derive(Debug, Clone, Default)]
pub struct Recorder {
    last_level: bool,
    last_rise: Option<u64>,
    /// Bits of the byte being received (None = waiting for a start bit).
    shift: Option<Vec<bool>>,
    pub bytes: Vec<u8>,
    pub parity_errors: usize,
}

impl Recorder {
    /// Output level at cycle `now` (motor running).
    pub fn sample(&mut self, now: u64, level: bool) {
        let rising = level && !self.last_level;
        self.last_level = level;
        if !rising {
            return;
        }
        if let Some(prev) = self.last_rise.replace(now) {
            // The interval just ended belongs to the previous bit.
            self.bit(now - prev <= ONE_MAX);
        }
    }

    fn bit(&mut self, bit: bool) {
        match &mut self.shift {
            None => {
                if !bit {
                    self.shift = Some(Vec::with_capacity(9));
                }
            }
            Some(bits) => {
                bits.push(bit);
                if bits.len() == 9 {
                    let byte = (0..8).fold(0u8, |acc, i| acc | (bits[i] as u8) << i);
                    if byte.count_ones().is_multiple_of(2) != bits[8] {
                        self.parity_errors += 1;
                    }
                    self.bytes.push(byte);
                    self.shift = None;
                }
            }
        }
    }

    /// Recorded stream as a .tap image (leading noise before the first
    /// synchro byte dropped).
    pub fn to_tap(&self) -> Vec<u8> {
        let first = self.bytes.iter().position(|&b| b == 0x16).unwrap_or(0);
        self.bytes[first..].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINI: [u8; 17] = [
        0x16, 0x16, 0x16, 0x24, 0, 0, 0x80, 0, 0x05, 0x01, 0x05, 0x00, 0, b'A', 0, 0xAA, 0x55,
    ];

    #[test]
    fn parse_header() {
        let p = programs(&MINI).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].name, "A");
        assert_eq!((p[0].start, p[0].end), (0x0500, 0x0501));
        assert!(!p[0].basic);
        assert!(programs(&MINI[..16]).is_err());
    }

    #[test]
    fn player_to_recorder_round_trip() {
        let tap = &MINI[..];
        let mut tape = Tape::from_tap(tap).unwrap();
        let mut rec = Recorder::default();
        let mut now = 0;
        while !tape.at_end() {
            rec.sample(now, tape.level());
            tape.tick();
            now += 1;
        }
        let out = rec.to_tap();
        assert_eq!(rec.parity_errors, 0);
        assert!(out.ends_with(&tap[3..]));
        assert_eq!(out.len() - (tap.len() - 3), EXTRA_SYNC + 3);
    }
}

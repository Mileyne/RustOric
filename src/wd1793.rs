//! Western Digital WD1793 floppy disk controller, as used by the Oric
//! Microdisc (1 MHz clock, double density, 5.25" drives).
//!
//! The disk turns all the time: one raw byte of the track ([`crate::disk`])
//! passes under the head every 32 cycles (250 kbit/s), 6400 bytes per
//! revolution, with the index pulse at byte 0. Commands work on that stream:
//! a read waits until the wanted ID field comes round, then raises DRQ for
//! each data byte as it passes; a byte not taken before the next one
//! arrives is lost (status bit 2), exactly like the real chip. Steps take
//! 6/12/20/30 ms, the head settle delay (E flag, verify) 30 ms, and a
//! sector that does not show up within 5 index pulses gives Record Not
//! Found.
//!
//! CRCs are checked only if [`Wd1793::check_crc`] is set: many disk images
//! were made by converters that store dummy CRCs (often the F7h F7h
//! placeholder of the format command), which a real drive would reject;
//! like the other Oric emulators, the default is to accept them. CRCs
//! written by the controller (write sector, write track) are always valid.

use crate::disk::{Disk, SectorId, TRACK_LEN, crc16};

pub const CYCLES_PER_BYTE: u32 = 32;
const STEP_CYCLES: [u32; 4] = [6_000, 12_000, 20_000, 30_000];
const SETTLE_CYCLES: u32 = 30_000;
/// The index hole is seen for about 4 ms.
const INDEX_BYTES: usize = 125;

#[cfg(feature = "serde")]
fn yes() -> bool {
    true
}

pub mod status {
    pub const BUSY: u8 = 0x01;
    pub const INDEX: u8 = 0x02;
    pub const DRQ: u8 = 0x02;
    pub const TRACK0: u8 = 0x04;
    pub const LOST_DATA: u8 = 0x04;
    pub const CRC_ERROR: u8 = 0x08;
    pub const SEEK_ERROR: u8 = 0x10;
    pub const RNF: u8 = 0x10;
    pub const HEAD_LOADED: u8 = 0x20;
    pub const RECORD_TYPE: u8 = 0x20;
    pub const WRITE_PROTECT: u8 = 0x40;
    pub const NOT_READY: u8 = 0x80;
}
use status::*;

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Drive {
    pub disk: Option<Disk>,
    /// Physical head position.
    pub cylinder: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
enum Phase {
    Idle,
    /// Type I: one step every `step` cycles.
    Stepping,
    /// Waiting `timer` cycles, then searching (head settle).
    Settle,
    /// Type I verify: waiting for an ID field with the right track.
    Verify,
    /// Type II / read address: waiting for a matching ID field.
    SearchId,
    /// Type II read: waiting for the data mark after the ID.
    WaitDataMark,
    /// Transferring bytes to the CPU (`count` left, then 2 CRC bytes).
    ReadBytes,
    ReadCrc,
    /// Write sector: waiting for the first byte from the CPU.
    WriteWaitFirst,
    WriteBytes,
    /// Read / write track: waiting for the index pulse.
    TrackWaitIndex,
    ReadTrack,
    WriteTrack,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Wd1793 {
    pub command: u8,
    pub track: u8,
    pub sector: u8,
    pub data: u8,
    status: u8,
    /// Last command was type I (status bits mean index/track 0/head).
    type1: bool,
    pub intrq: bool,
    pub drq: bool,
    pub drives: [Drive; 4],
    /// Report CRC errors found on the disk (default: off, see above).
    pub check_crc: bool,
    /// Honour the side compare flag (C, bit 1) of type II/III commands
    /// (default: on; the Jasmin turns it off).
    #[cfg_attr(feature = "serde", serde(default = "yes"))]
    pub side_compare: bool,
    /// Selected drive and side (set by the board).
    pub drive: usize,
    pub side: usize,
    phase: Phase,
    timer: u32,
    /// Byte clock: cycles into the current byte, byte under the head.
    sub: u32,
    pub pos: usize,
    /// Index pulses seen since the search started.
    index_count: u32,
    /// Step direction: +1 in, −1 out.
    direction: i8,
    /// Step command: its single step is done.
    stepped: bool,
    /// Current transfer: start offset in the track, bytes done, total.
    xfer_pos: usize,
    xfer_done: usize,
    xfer_len: usize,
    crc: u16,
    /// Write track: second CRC byte pending.
    crc_low_pending: bool,
    /// ID field found by the search (read address returns it).
    found: Option<(usize, u8, u8, u8, u8)>,
    found_size: usize,
}

impl Default for Wd1793 {
    fn default() -> Self {
        Self::new()
    }
}

impl Wd1793 {
    pub fn new() -> Self {
        Wd1793 {
            command: 0,
            track: 0,
            sector: 1,
            data: 0,
            status: 0,
            type1: true,
            intrq: false,
            drq: false,
            drives: Default::default(),
            check_crc: false,
            side_compare: true,
            drive: 0,
            side: 0,
            phase: Phase::Idle,
            timer: 0,
            sub: 0,
            pos: 0,
            index_count: 0,
            direction: 1,
            stepped: false,
            xfer_pos: 0,
            xfer_done: 0,
            xfer_len: 0,
            crc: 0,
            crc_low_pending: false,
            found: None,
            found_size: 0,
        }
    }

    /// Chip reset (/MR): registers and command cleared, disks kept.
    pub fn reset(&mut self) {
        let drives = std::mem::take(&mut self.drives);
        let check_crc = self.check_crc;
        let side_compare = self.side_compare;
        *self = Wd1793::new();
        self.drives = drives;
        self.check_crc = check_crc;
        self.side_compare = side_compare;
    }

    fn disk(&self) -> Option<&Disk> {
        self.drives[self.drive].disk.as_ref()
    }

    fn cylinder(&self) -> usize {
        self.drives[self.drive].cylinder as usize
    }

    fn raw_track(&self) -> Option<&[u8]> {
        self.disk()?.track(self.side, self.cylinder())
    }

    /// Status register without side effects (debugger).
    pub fn status(&self) -> u8 {
        self.status
    }

    pub fn busy(&self) -> bool {
        self.status & BUSY != 0
    }

    pub fn read_status(&mut self) -> u8 {
        self.intrq = false;
        // Bits 1-2 mean index / track 0 after a type I command, DRQ /
        // lost data otherwise.
        let mut s = self.status & !NOT_READY;
        if self.disk().is_none() {
            s |= NOT_READY;
        }
        if self.type1 {
            s &= !(INDEX | TRACK0 | WRITE_PROTECT);
            if self.cylinder() == 0 {
                s |= TRACK0;
            }
            if self.disk().is_some() && self.pos < INDEX_BYTES {
                s |= INDEX;
            }
            if self.disk().is_some_and(|d| d.write_protected) {
                s |= WRITE_PROTECT;
            }
        } else {
            s &= !DRQ;
            if self.drq {
                s |= DRQ;
            }
        }
        s
    }

    pub fn read_data(&mut self) -> u8 {
        self.drq = false;
        self.data
    }

    pub fn write_data(&mut self, v: u8) {
        self.drq = false;
        self.data = v;
    }

    pub fn write_command(&mut self, cmd: u8) {
        if cmd & 0xF0 == 0xD0 {
            // Force interrupt: aborts any command.
            if !self.busy() {
                self.type1 = true;
            }
            self.phase = Phase::Idle;
            self.status &= !BUSY;
            self.drq = false;
            self.intrq = cmd & 0x08 != 0;
            return;
        }
        if self.busy() {
            return;
        }
        self.command = cmd;
        self.intrq = false;
        self.drq = false;
        self.status = BUSY;
        self.index_count = 0;
        self.stepped = false;
        match cmd >> 4 {
            0x0..=0x7 => {
                self.type1 = true;
                self.status |= HEAD_LOADED;
                match cmd >> 5 {
                    0 if cmd & 0x10 == 0 => {
                        // Restore: step out until track 0.
                        self.track = 0xFF;
                        self.data = 0;
                        self.direction = -1;
                    }
                    0 => {} // Seek: towards the data register.
                    1 => {} // Step: previous direction.
                    2 => self.direction = 1,
                    _ => self.direction = -1,
                }
                self.phase = Phase::Stepping;
                self.timer = 1;
            }
            _ => {
                self.type1 = false;
                if self.disk().is_none() {
                    self.finish(NOT_READY);
                    return;
                }
                let writing = matches!(cmd >> 4, 0xA | 0xB | 0xF);
                if writing && self.disk().is_some_and(|d| d.write_protected) {
                    self.finish(WRITE_PROTECT);
                    return;
                }
                match cmd >> 4 {
                    0xE | 0xF => self.phase = Phase::TrackWaitIndex,
                    _ => self.phase = Phase::SearchId,
                }
                if matches!(cmd >> 4, 0xF) {
                    // Write track asks for its first byte straight away.
                    self.drq = true;
                }
                if cmd & 0x04 != 0 {
                    self.timer = SETTLE_CYCLES;
                    self.phase = match self.phase {
                        Phase::SearchId => Phase::Settle,
                        p => p,
                    };
                }
            }
        }
    }

    fn finish(&mut self, flags: u8) {
        self.status = (self.status & !BUSY) | flags;
        self.phase = Phase::Idle;
        self.intrq = true;
    }

    /// Type I: one step every step-rate period, as in the datasheet's
    /// flowchart (Restore = seek to 0 with TR = FFh; the TR00 signal ends
    /// any step out).
    fn step_event(&mut self) {
        let cmd = self.command;
        let seek = cmd < 0x20;
        if !seek && self.stepped {
            return self.end_type1();
        }
        if seek {
            if self.track == self.data {
                return self.end_type1();
            }
            self.direction = if self.data > self.track { 1 } else { -1 };
        }
        if self.direction < 0 && self.cylinder() == 0 {
            self.track = 0;
            return self.end_type1();
        }
        if seek || cmd & 0x10 != 0 {
            self.track = self.track.wrapping_add(self.direction as u8);
        }
        let d = &mut self.drives[self.drive];
        d.cylinder = (d.cylinder as i16 + self.direction as i16).clamp(0, 85) as u8;
        self.stepped = true;
        self.timer = STEP_CYCLES[(cmd & 3) as usize];
    }

    /// End of the stepping: head settle and verify if V is set.
    fn end_type1(&mut self) {
        if self.command & 0x04 != 0 {
            self.phase = Phase::Settle;
            self.timer = SETTLE_CYCLES;
        } else {
            self.finish(0);
        }
    }

    /// One CPU cycle.
    pub fn tick(&mut self) {
        match self.phase {
            Phase::Stepping | Phase::Settle if self.timer > 0 => {
                self.timer -= 1;
                if self.timer == 0 {
                    match self.phase {
                        Phase::Stepping => self.step_event(),
                        _ => self.settle_done(),
                    }
                }
            }
            _ => {}
        }
        self.sub += 1;
        if self.sub == CYCLES_PER_BYTE {
            self.sub = 0;
            self.pos = (self.pos + 1) % TRACK_LEN;
            if self.pos == 0 {
                self.index_count += 1;
            }
            self.byte_event();
        }
    }

    fn settle_done(&mut self) {
        if self.type1 {
            self.phase = Phase::Verify;
        } else {
            self.phase = Phase::SearchId;
        }
        self.index_count = 0;
    }

    /// ID field starting at the current byte (the FEh mark), if any.
    fn id_here(&self) -> Option<SectorId> {
        let t = self.raw_track()?;
        let p = self.pos;
        if p < 3 || p + 7 > t.len() || t[p] != 0xFE || t[p - 3..p] != [0xA1; 3] {
            return None;
        }
        Some(SectorId {
            pos: p,
            track: t[p + 1],
            side: t[p + 2],
            sector: t[p + 3],
            size_code: t[p + 4],
            crc_ok: !self.check_crc
                || crc16(0xFFFF, &t[p - 3..p + 5]) == u16::from_be_bytes([t[p + 5], t[p + 6]]),
        })
    }

    fn byte_event(&mut self) {
        match self.phase {
            Phase::Verify => {
                if let Some(id) = self.id_here()
                    && id.track == self.track
                {
                    return self.finish(if id.crc_ok { 0 } else { CRC_ERROR });
                }
                if self.index_count >= 5 {
                    self.finish(SEEK_ERROR);
                }
            }
            Phase::SearchId => {
                if self.index_count >= 5 {
                    return self.finish(RNF);
                }
                let Some(id) = self.id_here() else { return };
                let cmd = self.command;
                if cmd >> 4 == 0xC {
                    // Read address: the 6 ID bytes.
                    self.sector = id.track;
                    self.xfer_pos = id.pos + 1;
                    self.xfer_done = 0;
                    self.xfer_len = 6;
                    self.phase = Phase::ReadBytes;
                    self.found = None;
                    return;
                }
                let side_ok =
                    !self.side_compare || cmd & 0x02 == 0 || (id.side & 1) == ((cmd >> 3) & 1);
                if id.track != self.track || id.sector != self.sector || !side_ok {
                    return;
                }
                if !id.crc_ok {
                    self.status |= CRC_ERROR;
                    return;
                }
                self.status &= !CRC_ERROR;
                self.found = Some((id.pos, id.track, id.side, id.sector, id.size_code));
                self.found_size = id.size();
                if cmd >> 5 == 4 {
                    self.phase = Phase::WaitDataMark;
                    self.xfer_done = 0;
                } else {
                    // Write sector: DRQ for the first byte, which must come
                    // within the 22 bytes of gap 2.
                    self.drq = true;
                    self.phase = Phase::WriteWaitFirst;
                    self.xfer_pos = id.pos + 7;
                    self.xfer_done = 0;
                }
            }
            Phase::WaitDataMark => {
                // Data mark within 43 bytes of the ID field.
                let p = self.pos;
                let Some(t) = self.raw_track() else { return };
                let mark = (p >= 3 && t[p - 3..p] == [0xA1; 3])
                    .then_some(t[p])
                    .filter(|m| matches!(m, 0xF8..=0xFB));
                if let Some(mark) = mark {
                    if mark == 0xF8 {
                        self.status |= RECORD_TYPE;
                    }
                    self.xfer_pos = p + 1;
                    self.xfer_done = 0;
                    self.xfer_len = self.found_size;
                    self.crc = crc16(0xFFFF, &[0xA1, 0xA1, 0xA1, mark]);
                    self.phase = Phase::ReadBytes;
                } else {
                    // The mark must come within 43 bytes after the ID
                    // field (6 more bytes: the rest of the ID and its CRC).
                    self.xfer_done += 1;
                    if self.xfer_done > 6 + 43 {
                        self.phase = Phase::SearchId;
                    }
                }
            }
            Phase::ReadBytes => self.read_byte(),
            Phase::ReadCrc => {
                self.xfer_done += 1;
                if self.xfer_done == 2 {
                    let (t, start) = (self.raw_track().unwrap_or(&[]), self.xfer_pos);
                    let end = start + self.xfer_len;
                    let ok = !self.check_crc
                        || t.len() >= end + 2
                            && crc16(self.crc, &t[start..end])
                                == u16::from_be_bytes([t[end], t[end + 1]]);
                    if !ok {
                        return self.finish(CRC_ERROR);
                    }
                    self.end_sector();
                }
            }
            Phase::WriteWaitFirst => {
                self.xfer_done += 1;
                if self.xfer_done == 22 {
                    if self.drq {
                        self.drq = false;
                        return self.finish(LOST_DATA);
                    }
                    // Sync, data mark, then the bytes.
                    let start = self.xfer_pos + 22;
                    let mark = if self.command & 0x01 != 0 { 0xF8 } else { 0xFB };
                    let (side, cyl) = (self.side, self.cylinder());
                    let Some(t) = self.drives[self.drive]
                        .disk
                        .as_mut()
                        .and_then(|d| d.track_mut(side, cyl))
                    else {
                        return self.finish(RNF);
                    };
                    for i in 0..12 {
                        t[(start + i) % TRACK_LEN] = 0x00;
                    }
                    for i in 12..15 {
                        t[(start + i) % TRACK_LEN] = 0xA1;
                    }
                    t[(start + 15) % TRACK_LEN] = mark;
                    self.crc = crc16(0xFFFF, &[0xA1, 0xA1, 0xA1, mark]);
                    self.xfer_pos = start + 16;
                    self.xfer_done = 0;
                    self.xfer_len = self.found_size;
                    // The first byte is already in the data register.
                    self.phase = Phase::WriteBytes;
                    self.write_byte(true);
                }
            }
            Phase::WriteBytes => self.write_byte(false),
            Phase::TrackWaitIndex => {
                if self.pos == 0 {
                    if self.command >> 4 == 0xE {
                        self.xfer_pos = 0;
                        self.xfer_done = 0;
                        self.xfer_len = TRACK_LEN;
                        self.phase = Phase::ReadTrack;
                        self.read_byte();
                    } else {
                        if self.drq {
                            self.drq = false;
                            return self.finish(LOST_DATA);
                        }
                        self.phase = Phase::WriteTrack;
                        self.xfer_done = 0;
                        self.crc_low_pending = false;
                        self.write_track_byte();
                    }
                }
            }
            Phase::ReadTrack => {
                if self.pos == 0 {
                    return self.finish(0);
                }
                self.read_byte();
            }
            Phase::WriteTrack => {
                if self.pos == 0 {
                    if let Some(d) = self.drives[self.drive].disk.as_mut() {
                        d.dirty = true;
                    }
                    return self.finish(0);
                }
                self.write_track_byte();
            }
            Phase::Idle | Phase::Stepping | Phase::Settle => {}
        }
    }

    /// Next byte of a read to the data register.
    fn read_byte(&mut self) {
        let Some(t) = self.raw_track() else {
            return self.finish(RNF);
        };
        let v = t[(self.xfer_pos + self.xfer_done) % TRACK_LEN];
        if self.drq {
            self.status |= LOST_DATA;
        }
        self.data = v;
        self.drq = true;
        self.xfer_done += 1;
        if self.phase == Phase::ReadBytes && self.xfer_done == self.xfer_len {
            if self.command >> 4 == 0xC {
                // Read address: CRC bytes were part of the 6.
                self.finish(0);
            } else {
                self.xfer_done = 0;
                self.phase = Phase::ReadCrc;
            }
        }
    }

    /// Next byte of a write sector, from the data register.
    fn write_byte(&mut self, first: bool) {
        let side = self.side;
        let cyl = self.cylinder();
        let lost = !first && self.drq;
        let v = if lost { 0 } else { self.data };
        if lost {
            self.status |= LOST_DATA;
        }
        let Some(disk) = self.drives[self.drive].disk.as_mut() else {
            return self.finish(NOT_READY);
        };
        disk.dirty = true;
        let Some(t) = disk.track_mut(side, cyl) else {
            return self.finish(RNF);
        };
        if self.xfer_done < self.xfer_len {
            t[(self.xfer_pos + self.xfer_done) % TRACK_LEN] = v;
            self.crc = crc16(self.crc, &[v]);
            self.xfer_done += 1;
            if self.xfer_done < self.xfer_len {
                self.drq = true;
            }
            return;
        }
        // CRC (2 bytes) and one gap byte, written at once.
        let end = self.xfer_pos + self.xfer_len;
        let [hi, lo] = self.crc.to_be_bytes();
        t[end % TRACK_LEN] = hi;
        t[(end + 1) % TRACK_LEN] = lo;
        t[(end + 2) % TRACK_LEN] = 0x4E;
        self.end_sector();
    }

    /// Write track: one byte from the CPU, with the F5/F6/F7 codes.
    fn write_track_byte(&mut self) {
        let side = self.side;
        let cyl = self.cylinder();
        let lost = self.drq;
        let v = if lost { 0 } else { self.data };
        if lost {
            self.status |= LOST_DATA;
        }
        let Some(t) = self.drives[self.drive]
            .disk
            .as_mut()
            .and_then(|d| d.track_mut(side, cyl))
        else {
            return self.finish(RNF);
        };
        let p = self.pos;
        if self.crc_low_pending {
            // Second CRC byte: no new byte requested this time.
            t[p] = self.crc as u8;
            self.crc_low_pending = false;
            self.drq = true;
            return;
        }
        match v {
            0xF5 => {
                t[p] = 0xA1;
                // The CRC is preset by the A1 sync bytes.
                self.crc = crc16(0xFFFF, &[0xA1]);
                if p >= 2 && t[p - 1] == 0xA1 && t[p - 2] == 0xA1 {
                    self.crc = crc16(0xFFFF, &[0xA1, 0xA1, 0xA1]);
                } else if p >= 1 && t[p - 1] == 0xA1 {
                    self.crc = crc16(0xFFFF, &[0xA1, 0xA1]);
                }
            }
            0xF6 => t[p] = 0xC2,
            0xF7 => {
                t[p] = (self.crc >> 8) as u8;
                self.crc_low_pending = true;
                return;
            }
            _ => {
                t[p] = v;
                self.crc = crc16(self.crc, &[v]);
            }
        }
        self.drq = true;
    }

    fn end_sector(&mut self) {
        if self.command & 0x10 != 0 {
            // Multiple sectors: carry on with the next one.
            self.sector = self.sector.wrapping_add(1);
            self.index_count = 0;
            self.phase = Phase::SearchId;
        } else {
            self.finish(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fdc_with(disk: Disk) -> Wd1793 {
        let mut f = Wd1793::new();
        f.drives[0].disk = Some(disk);
        f
    }

    /// Runs the current command, answering DRQs from `input` (writes) or
    /// collecting the bytes (reads). Returns (status, bytes read, cycles).
    fn run(f: &mut Wd1793, input: &[u8]) -> (u8, Vec<u8>, u32) {
        let mut out = Vec::new();
        let mut next = 0;
        for c in 0..20_000_000 {
            f.tick();
            if f.drq {
                if f.command >> 5 == 4 || f.command >> 4 == 0xC || f.command >> 4 == 0xE {
                    out.push(f.read_data());
                } else if next < input.len() {
                    f.write_data(input[next]);
                    next += 1;
                }
            }
            if !f.busy() {
                return (f.read_status(), out, c);
            }
        }
        panic!("command never ended");
    }

    /// Standard Sedoric-like format of one track (17 × 256 bytes).
    fn format_stream(track: u8, side: u8, fill: u8) -> Vec<u8> {
        let mut s = vec![0x4E; 40];
        s.extend([0x00; 12]);
        s.extend([0xF6; 3]);
        s.push(0xFC);
        s.extend([0x4E; 40]);
        for sector in 1..=17 {
            s.extend([0x00; 12]);
            s.extend([0xF5; 3]);
            s.extend([0xFE, track, side, sector, 0x01, 0xF7]);
            s.extend([0x4E; 22]);
            s.extend([0x00; 12]);
            s.extend([0xF5; 3]);
            s.push(0xFB);
            s.extend(std::iter::repeat_n(fill, 256));
            s.push(0xF7);
            s.extend([0x4E; 20]);
        }
        // Gap 4 until the index pulse ends the command.
        s.resize(TRACK_LEN + 100, 0x4E);
        s
    }

    #[test]
    fn format_then_write_and_read_sectors() {
        let mut f = fdc_with(Disk::blank(1, 42));
        f.check_crc = true;
        // Blank media: nothing to find.
        f.sector = 1;
        f.write_command(0x80);
        let (st, _, cycles) = run(&mut f, &[]);
        assert_eq!(st & RNF, RNF);
        assert!(cycles > 4 * 204_800, "RNF after 5 index pulses");

        f.write_command(0xF0); // write track
        let (st, _, _) = run(&mut f, &format_stream(0, 0, 0xE5));
        assert_eq!(st & (LOST_DATA | WRITE_PROTECT), 0);
        let d = f.drives[0].disk.as_ref().unwrap();
        assert!(d.dirty);
        let ids = d.ids(0, 0);
        assert_eq!(ids.len(), 17);
        assert!(ids.iter().all(|i| i.crc_ok), "F7 wrote valid CRCs");
        assert_eq!(d.read_sector(0, 0, 9).unwrap(), vec![0xE5; 256]);

        // Write sectors 3 and 4 (multiple), read them back.
        let data: Vec<u8> = (0..512).map(|i| (i * 7) as u8).collect();
        f.sector = 3;
        f.write_command(0xB0);
        let (st, _, _) = run(&mut f, &data);
        // The CPU stops supplying bytes after two sectors: lost data on the
        // third one.
        assert_eq!(st & 0x7F, LOST_DATA);
        assert_eq!(f.sector, 5);
        f.sector = 3;
        f.write_command(0x80);
        let (st, a, _) = run(&mut f, &[]);
        f.sector = 4;
        f.write_command(0x80);
        let (st2, b, _) = run(&mut f, &[]);
        assert_eq!((st, st2), (0, 0), "CRC written by the controller is valid");
        assert_eq!([a, b].concat(), data);
    }

    #[test]
    fn crc_errors_only_in_strict_mode() {
        let mut f = fdc_with(Disk::blank(1, 42));
        f.write_command(0xF0);
        run(&mut f, &format_stream(0, 0, 0x00));
        // Corrupt the data CRC of sector 1 (as some converters do).
        let d = f.drives[0].disk.as_mut().unwrap();
        let id = d.ids(0, 0)[0];
        let mark = d.data_mark(0, 0, &id).unwrap();
        d.track_mut(0, 0).unwrap()[mark + 1 + 256] ^= 0xFF;
        f.sector = 1;
        f.write_command(0x80);
        assert_eq!(run(&mut f, &[]).0, 0, "accepted by default");
        f.check_crc = true;
        f.write_command(0x80);
        assert_eq!(run(&mut f, &[]).0 & CRC_ERROR, CRC_ERROR);
    }

    #[test]
    fn late_reads_lose_data() {
        let mut d = Disk::blank(1, 42);
        let mut f = fdc_with(d.clone());
        f.write_command(0xF0);
        run(&mut f, &format_stream(0, 0, 0x55));
        d = f.drives[0].disk.take().unwrap();
        let mut f = fdc_with(d);
        f.sector = 1;
        f.write_command(0x80);
        // Never read the data register.
        let mut c = 0;
        while f.busy() {
            f.tick();
            c += 1;
        }
        let st = f.read_status();
        assert_ne!(st & LOST_DATA, 0, "status {st:02X} after {c} cycles");
        assert!(c < 2 * 204_800);
    }

    #[test]
    fn seek_with_verify_and_restore() {
        let mut f = fdc_with(Disk::blank(1, 42));
        for t in 0..3 {
            f.drives[0].cylinder = t;
            f.write_command(0xF0);
            run(&mut f, &format_stream(t, 0, 0));
        }
        f.drives[0].cylinder = 0;
        f.track = 0;
        f.data = 2;
        f.write_command(0x1C); // seek, verify, 6 ms
        let (st, _, cycles) = run(&mut f, &[]);
        assert_eq!(st & (SEEK_ERROR | CRC_ERROR), 0);
        assert_eq!((f.track, f.drives[0].cylinder), (2, 2));
        assert!(cycles >= 2 * 6_000 + SETTLE_CYCLES);
        // Track register out of step with the head: verify fails.
        f.track = 5;
        f.data = 6;
        f.write_command(0x14);
        let (st, _, _) = run(&mut f, &[]);
        assert_ne!(st & SEEK_ERROR, 0);
        f.write_command(0x00); // restore
        let (st, _, _) = run(&mut f, &[]);
        assert_eq!((f.track, f.drives[0].cylinder), (0, 0));
        assert_ne!(st & TRACK0, 0);
    }

    #[test]
    fn force_interrupt() {
        let mut f = fdc_with(Disk::blank(1, 42));
        f.write_command(0x80);
        f.tick();
        assert!(f.busy());
        f.write_command(0xD8);
        assert!(!f.busy() && f.intrq);
        f.write_command(0xD0);
        assert!(!f.intrq);
    }

    #[test]
    fn no_disk_is_not_ready() {
        let mut f = Wd1793::new();
        f.write_command(0x80);
        assert!(f.intrq);
        assert_ne!(f.read_status() & NOT_READY, 0);
    }
}

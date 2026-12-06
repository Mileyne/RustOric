//! Oric Microdisc interface: WD1793 controller, 8 KB boot EPROM, and the
//! glue that switches the BASIC ROM out for the 16 KB of overlay RAM.
//!
//! I/O (checked against the Microdisc EPROM):
//! - 0310h-0313h: WD1793 status/command, track, sector, data;
//! - 0314h write: control register — bit 0 FDC interrupt enable, bit 1
//!   BASIC ROM enabled (0 = /ROMDIS: overlay RAM at C000h-FFFFh), bit 3
//!   density, bit 4 side, bits 5-6 drive, bit 7 EPROM disabled (0 = EPROM
//!   at E000h-FFFFh while the BASIC ROM is off);
//! - 0314h read: bit 7 = /INTRQ;
//! - 0318h read: bit 7 = /DRQ.
//!
//! At reset the register is cleared: the EPROM is visible and the CPU
//! starts from its reset vector, which boots the disk in drive A.

use crate::wd1793::Wd1793;

pub const EPROM_SIZE: usize = 0x2000;

pub mod control {
    pub const INT_ENABLE: u8 = 0x01;
    pub const BASIC_ROM: u8 = 0x02;
    pub const SIDE: u8 = 0x10;
    pub const EPROM_OFF: u8 = 0x80;
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Microdisc {
    pub fdc: Wd1793,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub eprom: Vec<u8>,
    pub control: u8,
}

impl Microdisc {
    pub fn new(eprom: Vec<u8>) -> Result<Self, String> {
        if eprom.len() != EPROM_SIZE {
            return Err(format!(
                "Microdisc EPROM must be {EPROM_SIZE} bytes, got {}",
                eprom.len()
            ));
        }
        let mut md = Microdisc {
            fdc: Wd1793::new(),
            eprom,
            control: 0,
        };
        md.write_control(0);
        Ok(md)
    }

    pub fn reset(&mut self) {
        self.fdc.reset();
        self.write_control(0);
    }

    /// Power-up with an empty drive A: the EPROM would only print "No
    /// Operating System on Disc" and wait for a disk, so the machine starts
    /// in BASIC instead (the BASIC ROM stays selected until a disk boots).
    pub fn reset_to_basic(&mut self) {
        self.reset();
        self.write_control(control::BASIC_ROM);
    }

    fn write_control(&mut self, v: u8) {
        self.control = v;
        self.fdc.side = (v & control::SIDE != 0) as usize;
        self.fdc.drive = ((v >> 5) & 3) as usize;
    }

    /// The BASIC ROM is switched out (overlay RAM or EPROM instead).
    pub fn romdis(&self) -> bool {
        self.control & control::BASIC_ROM == 0
    }

    /// The EPROM answers at E000h-FFFFh.
    pub fn eprom_visible(&self) -> bool {
        self.romdis() && self.control & control::EPROM_OFF == 0
    }

    /// What answers at C000h-FFFFh: `None` = the BASIC ROM.
    pub fn upper(&self, addr: u16, ram: &[u8]) -> Option<u8> {
        if !self.romdis() {
            None
        } else if addr >= 0xE000 && self.eprom_visible() {
            Some(self.eprom[(addr - 0xE000) as usize])
        } else {
            Some(ram[addr as usize])
        }
    }

    /// Interrupt to the CPU.
    pub fn irq(&self) -> bool {
        self.fdc.intrq && self.control & control::INT_ENABLE != 0
    }

    /// Does this board decode `addr` (page 3)?
    pub fn decodes(addr: u16) -> bool {
        (0x0310..=0x031F).contains(&addr)
    }

    pub fn read(&mut self, addr: u16) -> u8 {
        match addr & 0x0F {
            0x0 => self.fdc.read_status(),
            0x1 => self.fdc.track,
            0x2 => self.fdc.sector,
            0x3 => self.fdc.read_data(),
            0x4 => 0x7F | if self.fdc.intrq { 0 } else { 0x80 },
            0x8 => 0x7F | if self.fdc.drq { 0 } else { 0x80 },
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, addr: u16, v: u8) {
        match addr & 0x0F {
            0x0 => self.fdc.write_command(v),
            0x1 => self.fdc.track = v,
            0x2 => self.fdc.sector = v,
            0x3 => self.fdc.write_data(v),
            0x4 => self.write_control(v),
            _ => {}
        }
    }

    /// Side-effect-free read of the board registers (debugger).
    pub fn peek(&self, addr: u16) -> u8 {
        match addr & 0x0F {
            0x1 => self.fdc.track,
            0x2 => self.fdc.sector,
            0x3 => self.fdc.data,
            _ => 0xFF,
        }
    }
}

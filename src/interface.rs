//! The disk interface plugged into the expansion port: Microdisc or Jasmin.
//! Both use a WD1793; they differ in I/O addresses, boot ROM, memory
//! switching and interrupt wiring.

use crate::jasmin::Jasmin;
use crate::microdisc::Microdisc;
use crate::wd1793::Wd1793;

#[derive(Debug, Clone)]
pub enum DiskInterface {
    Microdisc(Microdisc),
    Jasmin(Jasmin),
}

impl DiskInterface {
    pub fn name(&self) -> &'static str {
        match self {
            DiskInterface::Microdisc(_) => "Microdisc",
            DiskInterface::Jasmin(_) => "Jasmin",
        }
    }

    pub fn fdc(&self) -> &Wd1793 {
        match self {
            DiskInterface::Microdisc(m) => &m.fdc,
            DiskInterface::Jasmin(j) => &j.fdc,
        }
    }

    pub fn fdc_mut(&mut self) -> &mut Wd1793 {
        match self {
            DiskInterface::Microdisc(m) => &mut m.fdc,
            DiskInterface::Jasmin(j) => &mut j.fdc,
        }
    }

    /// Power-on / reset line.
    pub fn reset(&mut self) {
        match self {
            DiskInterface::Microdisc(m) => m.reset(),
            DiskInterface::Jasmin(j) => j.reset(),
        }
    }

    /// Does the board answer at `addr` (page 3)?
    pub fn decodes(&self, addr: u16) -> bool {
        match self {
            DiskInterface::Microdisc(_) => Microdisc::decodes(addr),
            DiskInterface::Jasmin(_) => Jasmin::decodes(addr),
        }
    }

    pub fn read(&mut self, addr: u16) -> u8 {
        match self {
            DiskInterface::Microdisc(m) => m.read(addr),
            DiskInterface::Jasmin(j) => j.read(addr),
        }
    }

    pub fn write(&mut self, addr: u16, v: u8) {
        match self {
            DiskInterface::Microdisc(m) => m.write(addr, v),
            DiskInterface::Jasmin(j) => j.write(addr, v),
        }
    }

    pub fn peek(&self, addr: u16) -> u8 {
        match self {
            DiskInterface::Microdisc(m) => m.peek(addr),
            DiskInterface::Jasmin(j) => j.peek(addr),
        }
    }

    pub fn irq(&self) -> bool {
        match self {
            DiskInterface::Microdisc(m) => m.irq(),
            DiskInterface::Jasmin(j) => j.irq(),
        }
    }

    /// What answers at C000h-FFFFh: `None` = the BASIC ROM.
    pub fn upper(&self, addr: u16, ram: &[u8]) -> Option<u8> {
        match self {
            DiskInterface::Microdisc(m) => m.upper(addr, ram),
            DiskInterface::Jasmin(j) => j.upper(addr, ram),
        }
    }

    /// The boot ROM (not part of save states).
    pub fn rom(&self) -> &[u8] {
        match self {
            DiskInterface::Microdisc(m) => &m.eprom,
            DiskInterface::Jasmin(j) => &j.rom,
        }
    }
}

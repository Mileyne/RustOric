//! Jasmin disk interface (TRAN, 1983): WD1793 controller and a 2 KB boot
//! ROM, the drive of FT-DOS.
//!
//! I/O (checked against the boot ROM):
//! - 03F4h-03F7h: WD1793 status/command, track, sector, data;
//! - 03F8h: bit 0 = side;
//! - 03F9h: controller reset;
//! - 03FAh: bit 0 = overlay RAM at C000h-FFFFh (replaces ROMs);
//! - 03FBh: bit 0 = /ROMDIS (BASIC ROM off, boot ROM at F800h-FFFFh);
//! - 03FCh-03FFh: drive 0-3 select (bit 0 = selected).
//!
//! The controller's DRQ drives the CPU interrupt line (the boot ROM reads
//! each byte in its IRQ handler); INTRQ is not wired. Status bits 7 and 5
//! do not follow the WD1793 datasheet (see [`Jasmin::status`]), and side
//! compare is off: FT-DOS reads with 88h and writes with AAh (compare for
//! side 1) on both sides. These behaviours are deduced from the software.
//!
//! The machine powers up in BASIC. The board's BOOT button asserts /ROMDIS
//! and resets the system without clearing the RAM: the CPU starts from the
//! boot ROM, which loads sector 1 of track 0 at 0400h and runs it
//! ("BOOTING FAILED" and back to BASIC if no disk answers). FT-DOS relies on
//! BASIC having initialised page 2 first.

use crate::wd1793::Wd1793;

pub const ROM_SIZE: usize = 0x800;

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Jasmin {
    pub fdc: Wd1793,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub rom: Vec<u8>,
    pub overlay: bool,
    pub romdis: bool,
}

impl Jasmin {
    pub fn new(rom: Vec<u8>) -> Result<Self, String> {
        if rom.len() != ROM_SIZE {
            return Err(format!(
                "Jasmin ROM must be {ROM_SIZE} bytes, got {}",
                rom.len()
            ));
        }
        let mut fdc = Wd1793::new();
        fdc.side_compare = false;
        let mut j = Jasmin {
            fdc,
            rom,
            overlay: false,
            romdis: false,
        };
        j.reset();
        Ok(j)
    }

    /// Power-on: BASIC ROM, overlay RAM off.
    pub fn reset(&mut self) {
        self.fdc.reset();
        self.overlay = false;
        self.romdis = false;
    }

    /// BOOT button (the caller resets the rest of the system): boot ROM
    /// visible.
    pub fn boot_button(&mut self) {
        self.reset();
        self.romdis = true;
    }

    /// What answers at C000h-FFFFh: `None` = the BASIC ROM.
    pub fn upper(&self, addr: u16, ram: &[u8]) -> Option<u8> {
        if self.overlay {
            Some(ram[addr as usize])
        } else if self.romdis {
            Some(if addr >= 0xF800 {
                self.rom[(addr - 0xF800) as usize]
            } else {
                ram[addr as usize]
            })
        } else {
            None
        }
    }

    pub fn irq(&self) -> bool {
        self.fdc.drq
    }

    pub fn decodes(addr: u16) -> bool {
        (0x03F4..=0x03FF).contains(&addr)
    }

    pub fn read(&mut self, addr: u16) -> u8 {
        match addr {
            0x03F4 => self.status(),
            0x03F5 => self.fdc.track,
            0x03F6 => self.fdc.sector,
            0x03F7 => self.fdc.read_data(),
            _ => 0xFF,
        }
    }

    /// The WD1793 status as the software of the Jasmin expects it:
    /// - bit 7 is set while a command runs on a disk, clear otherwise:
    ///   FT-DOS waits for a status of 81h or more during a read, Pinforic
    ///   retries a read whose final status is not 0;
    /// - after a type I command, bit 5 (head loaded) is set only with a disk
    ///   in the drive: this is how the boot ROM tells there is one.
    pub fn status(&mut self) -> u8 {
        let disk = self.fdc.drives[self.fdc.drive].disk.is_some();
        let mut st = self.fdc.read_status() & 0x7F;
        if disk && st & 0x01 != 0 {
            st |= 0x80;
        }
        if !disk && self.fdc.command < 0x80 {
            st &= !0x20;
        }
        st
    }

    pub fn write(&mut self, addr: u16, v: u8) {
        match addr {
            0x03F4 => self.fdc.write_command(v),
            0x03F5 => self.fdc.track = v,
            0x03F6 => self.fdc.sector = v,
            0x03F7 => self.fdc.write_data(v),
            0x03F8 => self.fdc.side = (v & 1) as usize,
            0x03F9 => {
                let (drive, side) = (self.fdc.drive, self.fdc.side);
                self.fdc.reset();
                self.fdc.drive = drive;
                self.fdc.side = side;
            }
            0x03FA => self.overlay = v & 1 != 0,
            0x03FB => self.romdis = v & 1 != 0,
            0x03FC..=0x03FF if v & 1 != 0 => self.fdc.drive = (addr & 3) as usize,
            _ => {}
        }
    }

    pub fn peek(&self, addr: u16) -> u8 {
        match addr {
            0x03F5 => self.fdc.track,
            0x03F6 => self.fdc.sector,
            0x03F7 => self.fdc.data,
            _ => 0xFF,
        }
    }
}

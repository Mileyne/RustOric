//! The Oric Atmos: 6502 + VIA 6522 + AY-3-8912 + ULA + 48 KB RAM + 16 KB ROM.
//!
//! Memory map: RAM everywhere, page 3 (0300h-03FFh) is I/O (the VIA,
//! mirrored every 16 bytes), C000h-FFFFh reads the ROM (writes go to the
//! RAM underneath).
//!
//! VIA wiring: port A = AY data bus (and printer data); CA2 = AY BC1,
//! CB2 = AY BDIR (the ROM drives them in manual mode through the PCR);
//! PB0-2 = keyboard row, PB3 = keyboard sense (input), PB4 = printer
//! strobe, PB6 = tape motor relay, PB7 = tape output (Timer 1); CB1 = tape
//! input; /IRQ = CPU /IRQ. The reset button of the Atmos is wired to /NMI.
//!
//! Everything is clocked from the CPU's bus accesses: each `read`/`write`
//! is one 1 MHz cycle, after which the VIA, ULA, AY and tape advance by
//! one cycle.

use rust6502::{Bus, Cpu};

use crate::ay::{Ay, BusMode};
use crate::disk::Disk;
use crate::interface::DiskInterface;
use crate::jasmin::Jasmin;
use crate::keyboard::{Key, Keyboard, keys_for_char};
use crate::microdisc::Microdisc;
use crate::tape::{Recorder, Tape};
use crate::ula::{Ula, UlaExt};
use crate::via::Via;

pub const ROM_SIZE: usize = 0x4000;

/// Everything the CPU sees.
pub struct OricBus {
    pub ram: Box<[u8; 0x10000]>,
    pub rom: Vec<u8>,
    pub via: Via,
    pub ay: Ay,
    pub ula: Ula,
    pub keyboard: Keyboard,
    pub tape: Option<Tape>,
    /// Disk interface, if fitted.
    pub disk_interface: Option<DiskInterface>,
    /// When set, the signal written on PB7 while the motor runs is decoded.
    pub recorder: Option<Recorder>,
    /// Cycles since power-on.
    pub cycles: u64,
    /// /NMI held low for this many more cycles.
    nmi_hold: u32,
}

impl OricBus {
    fn ay_mode(&self) -> BusMode {
        BusMode::from_pins(self.via.cb2_out(), self.via.ca2_out())
    }

    /// Re-evaluates the AY bus after a change of the VIA outputs.
    fn update_ay(&mut self) {
        let mode = self.ay_mode();
        if matches!(mode, BusMode::Write | BusMode::Latch) {
            self.ay.bus(mode, self.via.pa_out());
        }
    }

    /// Tape relay. PB6 must be driven high: as an input (the state after
    /// reset, until the ROM sets DDRB about 1.5 s later) its weak pull-up
    /// cannot switch the relay transistor.
    pub fn motor_on(&self) -> bool {
        self.via.ddrb & self.via.orb & 0x40 != 0
    }

    fn via_read(&mut self, reg: u8) -> u8 {
        let pa_in = match self.ay_mode() {
            BusMode::Read => self.ay.read_reg(self.ay.address),
            _ => 0xFF,
        };
        let row = self.via.pb_out() & 7;
        let sense = self.keyboard.sense(row, self.ay.port_a());
        let pb_in = 0xF7 | if sense { 0x08 } else { 0 };
        self.via.read(reg, pa_in, pb_in)
    }

    fn via_write(&mut self, reg: u8, value: u8) {
        self.via.write(reg, value);
        if matches!(reg, 0x1 | 0x3 | 0xC | 0xF) {
            self.update_ay();
        }
    }

    /// What answers at C000h-FFFFh: the BASIC ROM, or with a disk
    /// interface asserting /ROMDIS, its boot ROM or the overlay RAM.
    fn upper(&self, addr: u16) -> u8 {
        self.disk_interface
            .as_ref()
            .and_then(|d| d.upper(addr, &self.ram[..]))
            .unwrap_or_else(|| self.rom[(addr - 0xC000) as usize])
    }

    /// The video extension answers at `addr`.
    fn ula_ext_io(&self, addr: u16) -> bool {
        self.ula.ext.is_some() && UlaExt::decodes(addr)
    }

    fn ula_ext_read(&self, addr: u16) -> u8 {
        self.ula.ext.as_ref().unwrap().read(addr, self.ula.line)
    }

    /// The disk interface answers at `addr`.
    fn disk_io(&self, addr: u16) -> bool {
        self.disk_interface
            .as_ref()
            .is_some_and(|d| d.decodes(addr))
    }

    /// Reads memory without side effects (debugger, tests).
    pub fn peek(&self, addr: u16) -> u8 {
        match addr {
            0x0300..=0x03FF if self.disk_io(addr) => {
                self.disk_interface.as_ref().unwrap().peek(addr)
            }
            0x0300..=0x03FF if self.ula_ext_io(addr) => self.ula_ext_read(addr),
            0xC000..=0xFFFF => self.upper(addr),
            _ => self.ram[addr as usize],
        }
    }

    /// Advances the hardware by one cycle (after the CPU access).
    fn tick(&mut self) {
        self.via.tick(true);
        self.ula.tick(&self.ram[..]);
        self.ay.tick();
        if let Some(d) = &mut self.disk_interface {
            d.fdc_mut().tick();
        }
        if self.motor_on() {
            if let Some(tape) = &mut self.tape {
                tape.tick();
                self.via.set_cb1(tape.level());
            }
            if let Some(rec) = &mut self.recorder {
                rec.sample(self.cycles, self.via.pb_out() & 0x80 != 0);
            }
        }
        self.nmi_hold = self.nmi_hold.saturating_sub(1);
        self.cycles += 1;
    }
}

impl Bus for OricBus {
    fn read(&mut self, addr: u16) -> u8 {
        let v = match addr {
            0x0300..=0x03FF if self.disk_io(addr) => {
                self.disk_interface.as_mut().unwrap().read(addr)
            }
            0x0300..=0x03FF if self.ula_ext_io(addr) => self.ula_ext_read(addr),
            0x0300..=0x03FF => self.via_read(addr as u8 & 0x0F),
            0xC000..=0xFFFF => self.upper(addr),
            _ => self.ram[addr as usize],
        };
        self.tick();
        v
    }

    fn write(&mut self, addr: u16, value: u8) {
        match addr {
            0x0300..=0x03FF if self.disk_io(addr) => {
                self.disk_interface.as_mut().unwrap().write(addr, value)
            }
            0x0300..=0x03FF if self.ula_ext_io(addr) => {
                self.ula.ext.as_mut().unwrap().write(addr, value)
            }
            0x0300..=0x03FF => self.via_write(addr as u8 & 0x0F, value),
            _ => self.ram[addr as usize] = value,
        }
        self.tick();
    }

    fn irq_line(&mut self) -> bool {
        self.via.irq() || self.disk_interface.as_ref().is_some_and(|d| d.irq())
    }

    fn nmi_line(&mut self) -> bool {
        self.nmi_hold > 0
    }
}

/// Keys typed by [`Oric::type_text`]: the current one, its phase and the
/// frames left in it.
struct Typing {
    queue: std::collections::VecDeque<Vec<Key>>,
    current: Option<(Vec<Key>, TypePhase, u32)>,
}

/// Like a typist: modifiers (SHIFT…) go down first and come up last, so
/// that a keyboard scan never sees the key without them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TypePhase {
    Modifiers,
    Hold,
    ModifiersOnly,
    Released,
}

const TYPE_MODIFIER_FRAMES: u32 = 1;
const TYPE_HOLD_FRAMES: u32 = 3;
const TYPE_RELEASE_FRAMES: u32 = 2;

fn is_modifier(k: Key) -> bool {
    matches!(k, Key::LeftShift | Key::RightShift | Key::Ctrl | Key::Funct)
}

/// The machine.
pub struct Oric {
    pub cpu: Cpu,
    pub bus: OricBus,
    typing: Typing,
}

impl Oric {
    /// Builds an Atmos with the given 16 KB ROM and resets it.
    pub fn new(rom: Vec<u8>) -> Result<Self, String> {
        if rom.len() != ROM_SIZE {
            return Err(format!("ROM must be {ROM_SIZE} bytes, got {}", rom.len()));
        }
        let mut oric = Oric {
            cpu: Cpu::new(),
            bus: OricBus {
                ram: Box::new([0; 0x10000]),
                rom,
                via: Via::new(),
                ay: Ay::new(),
                ula: Ula::new(),
                keyboard: Keyboard::default(),
                tape: None,
                disk_interface: None,
                recorder: None,
                cycles: 0,
                nmi_hold: 0,
            },
            typing: Typing {
                queue: Default::default(),
                current: None,
            },
        };
        oric.hard_reset();
        Ok(oric)
    }

    /// Power cycle: chips and CPU reset, RAM back to its power-on state.
    ///
    /// DRAM does not come up empty: like other Oric emulators, the RAM is
    /// filled with alternating 128-byte blocks of 00h and FFh, the stripes
    /// seen on a real machine. Software depends on it: Sedoric's boot
    /// sector sums 0080h-37FFh and loads only 4 sectors if it finds 0.
    pub fn hard_reset(&mut self) {
        for (i, b) in self.bus.ram.iter_mut().enumerate() {
            *b = if i & 0x80 == 0 { 0x00 } else { 0xFF };
        }
        self.bus.via = Via::new();
        self.bus.ay.reset();
        self.bus.keyboard.release_all();
        if let Some(d) = &mut self.bus.disk_interface {
            match d {
                DiskInterface::Microdisc(m) if d_empty(&m.fdc) => m.reset_to_basic(),
                _ => d.reset(),
            }
        }
        if let Some(ext) = &mut self.bus.ula.ext {
            *ext = UlaExt::default();
        }
        self.cpu.reset(&mut self.bus);
    }

    /// Fits a Microdisc interface with its 8 KB EPROM (drives empty) and
    /// powers the machine up again, so that it boots from the EPROM.
    pub fn attach_microdisc(&mut self, eprom: Vec<u8>) -> Result<(), String> {
        self.attach(DiskInterface::Microdisc(Microdisc::new(eprom)?));
        Ok(())
    }

    /// Fits a Jasmin interface with its 2 KB boot ROM (drives empty) and
    /// powers the machine up again, into BASIC: boot with [`Oric::jasmin_boot`].
    pub fn attach_jasmin(&mut self, rom: Vec<u8>) -> Result<(), String> {
        self.attach(DiskInterface::Jasmin(Jasmin::new(rom)?));
        Ok(())
    }

    fn attach(&mut self, interface: DiskInterface) {
        self.bus.disk_interface = Some(interface);
        self.hard_reset();
    }

    /// Fits the video extension (not on the real machine: see
    /// [`UlaExt`]); its registers start at their defaults, so the picture
    /// is unchanged until a program uses them.
    pub fn attach_ula_ext(&mut self) {
        self.bus.ula.ext = Some(UlaExt::default());
    }

    /// The Jasmin BOOT button: system reset with the boot ROM switched in
    /// (RAM kept). Returns false without a Jasmin.
    pub fn jasmin_boot(&mut self) -> bool {
        let Some(DiskInterface::Jasmin(j)) = &mut self.bus.disk_interface else {
            return false;
        };
        j.boot_button();
        self.bus.via = Via::new();
        self.bus.ay.reset();
        self.cpu.reset(&mut self.bus);
        true
    }

    /// Inserts a disk in a drive (0-3) of the disk interface.
    pub fn insert_disk(&mut self, drive: usize, disk: Disk) -> Result<(), String> {
        let d = self
            .bus
            .disk_interface
            .as_mut()
            .ok_or("no disk interface fitted")?;
        d.fdc_mut()
            .drives
            .get_mut(drive)
            .ok_or("drive must be 0-3")?
            .disk = Some(disk);
        Ok(())
    }

    /// The disk in a drive.
    pub fn disk(&self, drive: usize) -> Option<&Disk> {
        self.bus
            .disk_interface
            .as_ref()?
            .fdc()
            .drives
            .get(drive)?
            .disk
            .as_ref()
    }

    /// The Atmos reset button (pulses /NMI: warm start, program kept).
    pub fn nmi_button(&mut self) {
        self.bus.nmi_hold = 20;
    }

    /// Executes one instruction; returns its cycle count.
    pub fn step(&mut self) -> u32 {
        self.cpu.step(&mut self.bus)
    }

    /// Debugger "step over": a JSR runs until it returns to the next
    /// instruction with the stack back at its level (interrupts taken
    /// meanwhile run too); anything else is a single step. Gives up after
    /// 10 s of emulated time, for subroutines that never return.
    pub fn step_over(&mut self) {
        let (pc, s) = (self.cpu.pc, self.cpu.s);
        self.step();
        if self.bus.peek(pc) != 0x20 {
            return;
        }
        let ret = pc.wrapping_add(3);
        let limit = self.bus.cycles + 10 * crate::CPU_CLOCK as u64;
        while !(self.cpu.pc == ret && self.cpu.s == s)
            && self.bus.cycles < limit
            && !self.cpu.jammed
        {
            self.step();
        }
    }

    /// Runs until the ULA completes a frame (20 ms at 50 Hz).
    pub fn run_frame(&mut self) {
        while !self.bus.ula.take_frame_ready() {
            self.cpu.step(&mut self.bus);
        }
        self.update_typing();
    }

    /// Runs until BASIC shows `Ready` (about 2.5 s after power-on), plus a
    /// few frames so that the keyboard is being scanned; gives up after
    /// `max_frames`. Returns whether `Ready` was seen.
    pub fn run_until_ready(&mut self, max_frames: u32) -> bool {
        for _ in 0..max_frames {
            self.run_frame();
            if self.screen_text().iter().any(|l| l.trim() == "Ready") {
                for _ in 0..10 {
                    self.run_frame();
                }
                return true;
            }
        }
        false
    }

    /// Runs at least `cycles` cycles.
    pub fn run_cycles(&mut self, cycles: u64) {
        let end = self.bus.cycles + cycles;
        while self.bus.cycles < end {
            self.cpu.step(&mut self.bus);
            if self.bus.ula.take_frame_ready() {
                self.update_typing();
            }
        }
    }

    pub fn set_key(&mut self, key: Key, pressed: bool) {
        self.bus.keyboard.set(key, pressed);
    }

    /// Queues text to be typed, one key every 5 frames (`\n` = RETURN).
    /// Unsupported characters are skipped.
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            if let Some(keys) = keys_for_char(c) {
                self.typing.queue.push_back(keys);
            }
        }
    }

    pub fn typing_done(&self) -> bool {
        self.typing.queue.is_empty() && self.typing.current.is_none()
    }

    fn update_typing(&mut self) {
        let t = &mut self.typing;
        let kb = &mut self.bus.keyboard;
        let Some((keys, phase, frames)) = &mut t.current else {
            if let Some(keys) = t.queue.pop_front() {
                let has_mods = keys.iter().any(|&k| is_modifier(k));
                let (phase, frames) = if has_mods {
                    for &k in keys.iter().filter(|&&k| is_modifier(k)) {
                        kb.set(k, true);
                    }
                    (TypePhase::Modifiers, TYPE_MODIFIER_FRAMES)
                } else {
                    for &k in &keys {
                        kb.set(k, true);
                    }
                    (TypePhase::Hold, TYPE_HOLD_FRAMES)
                };
                t.current = Some((keys, phase, frames));
            }
            return;
        };
        *frames -= 1;
        if *frames > 0 {
            return;
        }
        (*phase, *frames) = match *phase {
            TypePhase::Modifiers => {
                for &k in keys.iter().filter(|&&k| !is_modifier(k)) {
                    kb.set(k, true);
                }
                (TypePhase::Hold, TYPE_HOLD_FRAMES)
            }
            TypePhase::Hold => {
                for &k in keys.iter().filter(|&&k| !is_modifier(k)) {
                    kb.set(k, false);
                }
                if keys.iter().any(|&k| is_modifier(k)) {
                    (TypePhase::ModifiersOnly, TYPE_MODIFIER_FRAMES)
                } else {
                    (TypePhase::Released, TYPE_RELEASE_FRAMES)
                }
            }
            TypePhase::ModifiersOnly => {
                for &k in keys.iter() {
                    kb.set(k, false);
                }
                (TypePhase::Released, TYPE_RELEASE_FRAMES)
            }
            TypePhase::Released => {
                t.current = None;
                return;
            }
        };
    }

    pub fn insert_tape(&mut self, tape: Tape) {
        self.bus.tape = Some(tape);
    }

    /// The 28 lines of text mode screen memory (BB80h), attributes shown
    /// as spaces.
    pub fn screen_text(&self) -> Vec<String> {
        (0..28)
            .map(|row| {
                (0..40)
                    .map(|col| {
                        let b = self.bus.ram[0xBB80 + row * 40 + col] & 0x7F;
                        if b < 0x20 || b == 0x7F {
                            ' '
                        } else {
                            b as char
                        }
                    })
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    /// Frame as 0xRRGGBB pixels.
    pub fn frame_rgb(&self) -> impl Iterator<Item = u32> + '_ {
        self.bus
            .ula
            .frame
            .iter()
            .map(|&c| crate::ula::PALETTE[c as usize])
    }
}

#[cfg(feature = "serde")]
/// FNV-1a hash of the ROM, to refuse restoring a state with another ROM.
fn rom_hash(rom: &[u8]) -> u64 {
    rom.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01B3)
    })
}

/// Complete machine state (save states). The ROM itself is not included,
/// only its hash; keys held and pending auto-typing are not saved.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    pub rom_hash: u64,
    pub cpu: Cpu,
    pub ram: Vec<u8>,
    pub via: Via,
    pub ay: Ay,
    pub ula: Ula,
    pub tape: Option<Tape>,
    /// Disk interface with its drives and disks (its ROM is not saved).
    #[serde(default)]
    pub microdisc: Option<Microdisc>,
    #[serde(default)]
    pub jasmin: Option<Jasmin>,
    pub cycles: u64,
    pub nmi_hold: u32,
}

#[cfg(feature = "serde")]
impl Oric {
    pub fn snapshot(&self) -> Snapshot {
        let b = &self.bus;
        Snapshot {
            rom_hash: rom_hash(&b.rom),
            cpu: self.cpu.clone(),
            ram: b.ram.to_vec(),
            via: b.via.clone(),
            ay: b.ay.clone(),
            ula: b.ula.clone(),
            tape: b.tape.clone(),
            microdisc: match &b.disk_interface {
                Some(DiskInterface::Microdisc(m)) => Some(m.clone()),
                _ => None,
            },
            jasmin: match &b.disk_interface {
                Some(DiskInterface::Jasmin(j)) => Some(j.clone()),
                _ => None,
            },
            cycles: b.cycles,
            nmi_hold: b.nmi_hold,
        }
    }

    /// Restores a snapshot taken with the same ROM. The machine is left
    /// untouched on error.
    pub fn restore(&mut self, s: Snapshot) -> Result<(), String> {
        if s.rom_hash != rom_hash(&self.bus.rom) {
            return Err("state saved with another ROM".into());
        }
        let saved = match (s.microdisc, s.jasmin) {
            (Some(m), _) => Some(DiskInterface::Microdisc(m)),
            (None, Some(j)) => Some(DiskInterface::Jasmin(j)),
            (None, None) => None,
        };
        let disk_interface = match (saved, &self.bus.disk_interface) {
            (None, _) => None,
            (Some(mut saved), Some(current)) if saved.name() == current.name() => {
                let rom = current.rom().to_vec();
                match &mut saved {
                    DiskInterface::Microdisc(m) => m.eprom = rom,
                    DiskInterface::Jasmin(j) => j.rom = rom,
                }
                Some(saved)
            }
            (Some(saved), _) => {
                return Err(format!(
                    "state saved with a {} interface, not fitted",
                    saved.name()
                ));
            }
        };
        let ram: Box<[u8; 0x10000]> = s
            .ram
            .into_boxed_slice()
            .try_into()
            .map_err(|_| "RAM must be 64 KB".to_string())?;
        let rate = self.bus.ay.sample_rate();
        let b = &mut self.bus;
        b.ram = ram;
        b.via = s.via;
        b.ay = s.ay;
        b.ay.set_sample_rate(rate);
        b.ula = s.ula;
        b.tape = s.tape;
        b.disk_interface = disk_interface;
        b.cycles = s.cycles;
        b.nmi_hold = s.nmi_hold;
        b.keyboard.release_all();
        self.cpu = s.cpu;
        self.typing.queue.clear();
        self.typing.current = None;
        Ok(())
    }
}

/// No disk in drive A.
fn d_empty(fdc: &crate::wd1793::Wd1793) -> bool {
    fdc.drives[0].disk.is_none()
}

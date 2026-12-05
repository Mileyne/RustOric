//! MOS 6522 VIA (Versatile Interface Adapter), clocked cycle by cycle.
//!
//! The chip alone: the Oric wiring (keyboard, AY, tape, printer) lives in
//! `oric.rs`, which supplies the port input levels on each read and reads
//! back the output pins and CA2/CB2 levels.
//!
//! Timer behaviour follows the datasheet: a counter loaded by a write starts
//! decrementing on the next cycle, the interrupt flag is set when it rolls
//! over from 0000h to FFFFh (N + 1.5 cycles after the write, rounded to
//! N + 1 here since the core is cycle-granular), and in free-run mode
//! Timer 1 reloads one cycle later (period N + 2).

/// Interrupt flag bits.
pub mod irq {
    pub const CA2: u8 = 0x01;
    pub const CA1: u8 = 0x02;
    pub const SR: u8 = 0x04;
    pub const CB2: u8 = 0x08;
    pub const CB1: u8 = 0x10;
    pub const T2: u8 = 0x20;
    pub const T1: u8 = 0x40;
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Via {
    pub orb: u8,
    pub ora: u8,
    pub ddrb: u8,
    pub ddra: u8,
    pub t1_counter: u16,
    pub t1_latch: u16,
    /// Timer 1 will raise its interrupt at the next rollover (one-shot mode
    /// disarms after the first one).
    t1_armed: bool,
    /// Free-run reload scheduled for the next cycle.
    t1_reload: bool,
    /// Counter written this cycle: do not decrement it yet.
    t1_loaded: bool,
    /// PB7 output level driven by Timer 1 (ACR bit 7).
    t1_pb7: bool,
    pub t2_counter: u16,
    pub t2_latch_lo: u8,
    t2_armed: bool,
    t2_loaded: bool,
    pub sr: u8,
    pub acr: u8,
    pub pcr: u8,
    pub ifr: u8,
    pub ier: u8,
    /// Current levels of the CA1/CB1 inputs, for edge detection.
    ca1: bool,
    cb1: bool,
    /// Previous PB6 level (Timer 2 pulse counting).
    pb6_prev: bool,
}

impl Default for Via {
    fn default() -> Self {
        Self::new()
    }
}

impl Via {
    pub fn new() -> Self {
        Via {
            orb: 0,
            ora: 0,
            ddrb: 0,
            ddra: 0,
            t1_counter: 0xFFFF,
            t1_latch: 0xFFFF,
            t1_armed: false,
            t1_reload: false,
            t1_loaded: false,
            t1_pb7: true,
            t2_counter: 0xFFFF,
            t2_latch_lo: 0xFF,
            t2_armed: false,
            t2_loaded: false,
            sr: 0,
            acr: 0,
            pcr: 0,
            ifr: 0,
            ier: 0,
            ca1: true,
            cb1: true,
            pb6_prev: true,
        }
    }

    /// /IRQ output.
    pub fn irq(&self) -> bool {
        self.ifr & self.ier & 0x7F != 0
    }

    fn ifr_value(&self) -> u8 {
        let flags = self.ifr & 0x7F;
        flags | if self.irq() { 0x80 } else { 0 }
    }

    /// Port A output pins (inputs read as 1, pulled up).
    pub fn pa_out(&self) -> u8 {
        (self.ora & self.ddra) | !self.ddra
    }

    /// Port B output pins (inputs read as 1); PB7 driven by Timer 1 when
    /// ACR bit 7 is set.
    pub fn pb_out(&self) -> u8 {
        let mut v = (self.orb & self.ddrb) | !self.ddrb;
        if self.acr & 0x80 != 0 {
            v = (v & 0x7F) | if self.t1_pb7 { 0x80 } else { 0 };
        }
        v
    }

    /// Level of CA2 when in manual output mode (PCR bits 3-1 = 11x).
    pub fn ca2_out(&self) -> bool {
        match (self.pcr >> 1) & 7 {
            6 => false,
            7 => true,
            _ => true,
        }
    }

    /// Level of CB2 when in manual output mode (PCR bits 7-5 = 11x).
    pub fn cb2_out(&self) -> bool {
        match (self.pcr >> 5) & 7 {
            6 => false,
            7 => true,
            _ => true,
        }
    }

    /// Register read. `pa_in`/`pb_in` are the external levels on the port
    /// pins (only their input bits matter).
    pub fn read(&mut self, reg: u8, pa_in: u8, pb_in: u8) -> u8 {
        match reg & 0x0F {
            0x0 => {
                self.ifr &= !(irq::CB1 | self.cb2_handshake_clear());
                let pins = (self.pb_out() & self.ddrb) | (pb_in & !self.ddrb);
                // Output bits read the output register, not the pins.
                let mut v = (self.orb & self.ddrb) | (pins & !self.ddrb);
                if self.acr & 0x80 != 0 {
                    v = (v & 0x7F) | if self.t1_pb7 { 0x80 } else { 0 };
                }
                v
            }
            0x1 | 0xF => {
                if reg & 0x0F == 0x1 {
                    self.ifr &= !(irq::CA1 | self.ca2_handshake_clear());
                }
                (self.ora & self.ddra) | (pa_in & !self.ddra)
            }
            0x2 => self.ddrb,
            0x3 => self.ddra,
            0x4 => {
                self.ifr &= !irq::T1;
                self.t1_counter as u8
            }
            0x5 => (self.t1_counter >> 8) as u8,
            0x6 => self.t1_latch as u8,
            0x7 => (self.t1_latch >> 8) as u8,
            0x8 => {
                self.ifr &= !irq::T2;
                self.t2_counter as u8
            }
            0x9 => (self.t2_counter >> 8) as u8,
            0xA => {
                self.ifr &= !irq::SR;
                self.sr
            }
            0xB => self.acr,
            0xC => self.pcr,
            0xD => self.ifr_value(),
            _ => self.ier | 0x80,
        }
    }

    /// Register write.
    pub fn write(&mut self, reg: u8, v: u8) {
        match reg & 0x0F {
            0x0 => {
                self.ifr &= !(irq::CB1 | self.cb2_handshake_clear());
                self.orb = v;
            }
            0x1 => {
                self.ifr &= !(irq::CA1 | self.ca2_handshake_clear());
                self.ora = v;
            }
            0xF => self.ora = v,
            0x2 => self.ddrb = v,
            0x3 => self.ddra = v,
            0x4 | 0x6 => self.t1_latch = (self.t1_latch & 0xFF00) | v as u16,
            0x5 => {
                self.t1_latch = (self.t1_latch & 0x00FF) | (v as u16) << 8;
                self.t1_counter = self.t1_latch;
                self.ifr &= !irq::T1;
                self.t1_armed = true;
                self.t1_reload = false;
                self.t1_loaded = true;
                if self.acr & 0x80 != 0 {
                    self.t1_pb7 = false;
                }
            }
            0x7 => {
                self.t1_latch = (self.t1_latch & 0x00FF) | (v as u16) << 8;
                self.ifr &= !irq::T1;
            }
            0x8 => self.t2_latch_lo = v,
            0x9 => {
                self.t2_counter = u16::from_le_bytes([self.t2_latch_lo, v]);
                self.ifr &= !irq::T2;
                self.t2_armed = true;
                self.t2_loaded = true;
            }
            0xA => {
                self.ifr &= !irq::SR;
                self.sr = v;
            }
            0xB => self.acr = v,
            0xC => self.pcr = v,
            0xD => self.ifr &= !(v & 0x7F),
            _ => {
                if v & 0x80 != 0 {
                    self.ier |= v & 0x7F;
                } else {
                    self.ier &= !(v & 0x7F);
                }
            }
        }
    }

    /// CA2 flag cleared by ORA accesses unless CA2 is in "independent
    /// interrupt" input mode (PCR 001 / 011).
    fn ca2_handshake_clear(&self) -> u8 {
        if self.pcr & 0x0A == 0x02 { 0 } else { irq::CA2 }
    }

    fn cb2_handshake_clear(&self) -> u8 {
        if self.pcr & 0xA0 == 0x20 { 0 } else { irq::CB2 }
    }

    /// CA1 input level (printer ACK on the Oric).
    pub fn set_ca1(&mut self, level: bool) {
        let positive = self.pcr & 0x01 != 0;
        if level != self.ca1 && level == positive {
            self.ifr |= irq::CA1;
        }
        self.ca1 = level;
    }

    /// CB1 input level (tape input on the Oric).
    pub fn set_cb1(&mut self, level: bool) {
        let positive = self.pcr & 0x10 != 0;
        if level != self.cb1 && level == positive {
            self.ifr |= irq::CB1;
        }
        self.cb1 = level;
    }

    /// One φ2 cycle. `pb6` is the external level of PB6 (Timer 2 pulse
    /// counting mode).
    pub fn tick(&mut self, pb6: bool) {
        // Timer 1
        if self.t1_loaded {
            self.t1_loaded = false;
        } else if self.t1_reload {
            self.t1_reload = false;
            self.t1_counter = self.t1_latch;
        } else {
            self.t1_counter = self.t1_counter.wrapping_sub(1);
            if self.t1_counter == 0xFFFF {
                let free_run = self.acr & 0x40 != 0;
                if self.t1_armed {
                    self.ifr |= irq::T1;
                    if self.acr & 0x80 != 0 {
                        self.t1_pb7 = if free_run { !self.t1_pb7 } else { true };
                    }
                    if !free_run {
                        self.t1_armed = false;
                    }
                }
                if free_run {
                    self.t1_reload = true;
                }
            }
        }

        // Timer 2: φ2 countdown, or PB6 falling edges in pulse mode.
        let count = if self.acr & 0x20 != 0 {
            let edge = self.pb6_prev && !pb6;
            self.pb6_prev = pb6;
            edge
        } else {
            true
        };
        if self.t2_loaded {
            self.t2_loaded = false;
        } else if count {
            self.t2_counter = self.t2_counter.wrapping_sub(1);
            if self.t2_counter == 0xFFFF && self.t2_armed {
                self.ifr |= irq::T2;
                self.t2_armed = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t1_one_shot_fires_once_after_n_plus_1_cycles() {
        // The first tick is the write cycle itself.
        let mut via = Via::new();
        via.write(0xE, 0x80 | irq::T1);
        via.write(0x4, 10);
        via.write(0x5, 0); // load 10
        for _ in 0..11 {
            via.tick(true);
            assert!(!via.irq());
        }
        via.tick(true);
        assert!(via.irq(), "rollover after N + 1 cycles");
        via.read(0x4, 0xFF, 0xFF); // acknowledge
        for _ in 0..0x20000 {
            via.tick(true);
        }
        assert!(!via.irq(), "one-shot: no second interrupt");
    }

    #[test]
    fn t1_free_run_period_is_n_plus_2() {
        let mut via = Via::new();
        via.write(0xB, 0x40);
        via.write(0x4, 100);
        via.write(0x5, 0);
        let mut fires = Vec::new();
        for cycle in 1..=1000u32 {
            via.tick(true);
            if via.ifr & irq::T1 != 0 {
                fires.push(cycle);
                via.write(0xD, irq::T1);
            }
        }
        assert_eq!(fires[0], 102);
        assert!(fires.windows(2).all(|w| w[1] - w[0] == 102));
    }

    #[test]
    fn t2_one_shot() {
        let mut via = Via::new();
        via.write(0x8, 5);
        via.write(0x9, 0);
        for _ in 0..6 {
            via.tick(true);
        }
        assert_eq!(via.ifr & irq::T2, 0);
        via.tick(true);
        assert_ne!(via.ifr & irq::T2, 0);
        via.read(0x8, 0xFF, 0xFF);
        assert_eq!(via.ifr & irq::T2, 0);
    }

    #[test]
    fn ier_masks_and_ifr_bit7() {
        let mut via = Via::new();
        via.write(0x8, 0);
        via.write(0x9, 0);
        via.tick(true);
        via.tick(true);
        assert_eq!(via.read(0xD, 0xFF, 0xFF), irq::T2, "flag set, not enabled");
        via.write(0xE, 0x80 | irq::T2);
        assert_eq!(via.read(0xD, 0xFF, 0xFF), 0x80 | irq::T2);
        assert_eq!(via.read(0xE, 0xFF, 0xFF), 0x80 | irq::T2);
        via.write(0xE, irq::T2);
        assert!(!via.irq());
    }

    #[test]
    fn ports_mix_outputs_and_inputs() {
        let mut via = Via::new();
        via.write(0x2, 0x0F); // PB0-3 out
        via.write(0x0, 0xA5);
        assert_eq!(via.read(0x0, 0xFF, 0x30), 0x35);
        via.write(0x3, 0xFF);
        via.write(0x1, 0x42);
        assert_eq!(via.read(0x1, 0x00, 0xFF), 0x42);
    }

    #[test]
    fn cb1_edge_sets_flag() {
        let mut via = Via::new();
        via.set_cb1(false); // negative edge, PCR = 0
        assert_ne!(via.ifr & irq::CB1, 0);
        via.read(0x0, 0xFF, 0xFF);
        assert_eq!(via.ifr & irq::CB1, 0);
    }
}

//! General Instrument AY-3-8912 sound generator (one 8-bit I/O port).
//!
//! On the Oric it is clocked at 1 MHz by the CPU clock. Tone counters run
//! at clock/8 and toggle their output when they reach the period (tone
//! frequency = clock / (16 × TP)); noise and envelope run at clock/16. The
//! output is produced every 8 CPU cycles and resampled by [`Ay::take_samples`].

/// Bus control as decoded from BDIR/BC1 (BC2 is tied high on the Oric).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusMode {
    Inactive,
    Read,
    Write,
    Latch,
}

impl BusMode {
    pub fn from_pins(bdir: bool, bc1: bool) -> Self {
        match (bdir, bc1) {
            (false, false) => BusMode::Inactive,
            (false, true) => BusMode::Read,
            (true, false) => BusMode::Write,
            (true, true) => BusMode::Latch,
        }
    }
}

/// Logarithmic DAC levels (measured AY curve, normalised).
const LEVELS: [f32; 16] = [
    0.0, 0.0137, 0.0205, 0.0291, 0.0423, 0.0618, 0.0847, 0.1369, 0.1691, 0.2647, 0.3527, 0.4499,
    0.5704, 0.6873, 0.8482, 1.0,
];

/// Register width masks.
const MASKS: [u8; 16] = [
    0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0xFF, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF,
];

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Ay {
    pub regs: [u8; 16],
    pub address: u8,
    tone_count: [u16; 3],
    tone_out: [bool; 3],
    noise_count: u8,
    noise_lfsr: u32,
    noise_out: bool,
    env_count: u16,
    env_step: u8,
    env_holding: bool,
    env_attack: bool,
    /// Divider: tone at every tick (clock/8), noise/envelope every other.
    half: bool,
    /// Cycles since the last generator tick.
    prescale: u8,
    /// Resampling state.
    sample_rate: u32,
    phase: u32,
    acc: f32,
    acc_n: u32,
    #[cfg_attr(feature = "serde", serde(skip))]
    samples: Vec<f32>,
}

impl Default for Ay {
    fn default() -> Self {
        Self::new()
    }
}

impl Ay {
    pub fn new() -> Self {
        Ay {
            regs: [0; 16],
            address: 0,
            tone_count: [0; 3],
            tone_out: [false; 3],
            noise_count: 0,
            noise_lfsr: 1,
            noise_out: false,
            env_count: 0,
            env_step: 0,
            env_holding: false,
            env_attack: false,
            half: false,
            prescale: 0,
            sample_rate: 44_100,
            phase: 0,
            acc: 0.0,
            acc_n: 0,
            samples: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        let rate = self.sample_rate;
        *self = Ay::new();
        self.sample_rate = rate;
    }

    /// Output sample rate (default 44.1 kHz).
    pub fn set_sample_rate(&mut self, rate: u32) {
        self.sample_rate = rate;
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// One bus transaction with the given control lines and data.
    /// Returns the data driven by the AY in read mode.
    pub fn bus(&mut self, mode: BusMode, data: u8) -> Option<u8> {
        match mode {
            BusMode::Inactive => None,
            BusMode::Latch => {
                self.address = data;
                None
            }
            BusMode::Write => {
                self.write_reg(self.address, data);
                None
            }
            BusMode::Read => Some(self.read_reg(self.address)),
        }
    }

    pub fn read_reg(&self, r: u8) -> u8 {
        if r < 16 { self.regs[r as usize] } else { 0xFF }
    }

    pub fn write_reg(&mut self, r: u8, v: u8) {
        if r >= 16 {
            return;
        }
        self.regs[r as usize] = v & MASKS[r as usize];
        if r == 13 {
            self.env_step = 0;
            self.env_count = 0;
            self.env_holding = false;
            self.env_attack = v & 0x04 != 0;
        }
    }

    /// I/O port A output value (keyboard column mask on the Oric).
    pub fn port_a(&self) -> u8 {
        self.regs[14]
    }

    fn tone_period(&self, ch: usize) -> u16 {
        let p = u16::from_le_bytes([self.regs[ch * 2], self.regs[ch * 2 + 1]]);
        p.max(1)
    }

    fn env_level(&self) -> u8 {
        if self.env_attack {
            self.env_step
        } else {
            15 - self.env_step
        }
    }

    /// Advances the envelope by one step.
    fn env_tick(&mut self) {
        if self.env_holding {
            return;
        }
        if self.env_step < 15 {
            self.env_step += 1;
            return;
        }
        // End of a ramp.
        let shape = self.regs[13];
        let cont = shape & 0x08 != 0;
        let alt = shape & 0x02 != 0;
        let hold = shape & 0x01 != 0;
        if !cont {
            // Shapes 0-7: end at 0.
            self.env_attack = false;
            self.env_holding = true;
            self.env_step = 15; // level 0
        } else if hold {
            if alt {
                self.env_attack = !self.env_attack;
            }
            self.env_holding = true;
        } else {
            if alt {
                self.env_attack = !self.env_attack;
            }
            self.env_step = 0;
        }
    }

    /// One CPU cycle (1 MHz).
    pub fn tick(&mut self) {
        self.prescale += 1;
        if self.prescale == 8 {
            self.prescale = 0;
            self.generators();
        }
        self.mix();
    }

    fn generators(&mut self) {
        for ch in 0..3 {
            self.tone_count[ch] += 1;
            if self.tone_count[ch] >= self.tone_period(ch) {
                self.tone_count[ch] = 0;
                self.tone_out[ch] = !self.tone_out[ch];
            }
        }
        self.half = !self.half;
        if self.half {
            return;
        }
        self.noise_count += 1;
        if self.noise_count >= (self.regs[6] & 0x1F).max(1) {
            self.noise_count = 0;
            // 17-bit LFSR, taps 0 and 3.
            let bit = (self.noise_lfsr ^ (self.noise_lfsr >> 3)) & 1;
            self.noise_lfsr = (self.noise_lfsr >> 1) | (bit << 16);
            self.noise_out = self.noise_lfsr & 1 != 0;
        }
        self.env_count += 1;
        let ep = u16::from_le_bytes([self.regs[11], self.regs[12]]).max(1);
        if self.env_count >= ep {
            self.env_count = 0;
            self.env_tick();
        }
    }

    /// Current analogue output (0.0 to 3.0).
    pub fn output(&self) -> f32 {
        let mixer = self.regs[7];
        let mut out = 0.0;
        for ch in 0..3 {
            let tone = self.tone_out[ch] || mixer & (1 << ch) != 0;
            let noise = self.noise_out || mixer & (8 << ch) != 0;
            if tone && noise {
                let vol = self.regs[8 + ch];
                let level = if vol & 0x10 != 0 {
                    self.env_level()
                } else {
                    vol & 0x0F
                };
                out += LEVELS[level as usize];
            }
        }
        out
    }

    fn mix(&mut self) {
        self.acc += self.output();
        self.acc_n += 1;
        self.phase += self.sample_rate;
        if self.phase >= crate::CPU_CLOCK {
            self.phase -= crate::CPU_CLOCK;
            let v = self.acc / self.acc_n as f32 / 3.0;
            self.samples.push(v);
            self.acc = 0.0;
            self.acc_n = 0;
        }
    }

    /// Takes the samples produced so far (mono, 0.0..1.0).
    pub fn take_samples(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latch_then_write_then_read() {
        let mut ay = Ay::new();
        ay.bus(BusMode::Latch, 7);
        ay.bus(BusMode::Write, 0x3F);
        assert_eq!(ay.bus(BusMode::Read, 0), Some(0x3F));
        ay.bus(BusMode::Latch, 1);
        ay.bus(BusMode::Write, 0xFF);
        assert_eq!(ay.read_reg(1), 0x0F, "coarse tune is 4 bits");
    }

    #[test]
    fn tone_frequency() {
        // TP = 125 → 1 MHz / (16 × 125) = 500 Hz: one toggle per 1000 cycles.
        let mut ay = Ay::new();
        ay.write_reg(0, 125);
        ay.write_reg(7, 0x3E);
        ay.write_reg(8, 15);
        let mut toggles = 0;
        let mut prev = ay.tone_out[0];
        for _ in 0..100_000 {
            ay.tick();
            if ay.tone_out[0] != prev {
                toggles += 1;
                prev = ay.tone_out[0];
            }
        }
        assert_eq!(toggles, 100);
    }

    #[test]
    fn envelope_decay_then_zero() {
        let mut ay = Ay::new();
        ay.write_reg(11, 1);
        ay.write_reg(13, 0x00); // \___
        assert_eq!(ay.env_level(), 15);
        for _ in 0..16 * 16 * 2 {
            ay.tick();
        }
        assert_eq!(ay.env_level(), 0);
        for _ in 0..10_000 {
            ay.tick();
        }
        assert_eq!(ay.env_level(), 0, "held at 0");
    }

    #[test]
    fn sample_rate_conversion() {
        let mut ay = Ay::new();
        for _ in 0..crate::CPU_CLOCK {
            ay.tick();
        }
        assert_eq!(ay.take_samples().len(), 44_100);
    }
}

//! Oric ULA (HCS10017): video generation.
//!
//! A line lasts 64 cycles, a frame 312 lines (50 Hz) or 264 (60 Hz). The
//! ULA reads video memory on the opposite clock phase from the CPU, so it
//! never stalls it; it is modelled one cycle at a time: during the first
//! 40 cycles of each of the 224 active lines, it fetches one byte and draws
//! 6 pixels. Writes to video memory therefore show up mid-line, as on the
//! real machine.
//!
//! Each byte is either an attribute (bits 6-5 = 00, drawn as paper) or a
//! character / hires pattern; bit 7 inverts the cell. Serial attributes
//! (ink, paper, charset, double height, blink) are reset at the start of
//! each line; the video mode (text/hires, 50/60 Hz) is kept from line to
//! line.

pub const WIDTH: usize = 240;
pub const HEIGHT: usize = 224;
pub const CYCLES_PER_LINE: u32 = 64;

/// The 8 colours, as 0xRRGGBB.
pub const PALETTE: [u32; 8] = [
    0x000000, 0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
];

#[cfg(feature = "serde")]
fn blank_frame() -> Vec<u8> {
    vec![0; WIDTH * HEIGHT]
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Ula {
    /// Colour indices (0-7), `WIDTH` × `HEIGHT` (not saved: redrawn).
    #[cfg_attr(feature = "serde", serde(skip, default = "blank_frame"))]
    pub frame: Vec<u8>,
    pub line: u32,
    pub cycle: u32,
    pub frames: u64,
    /// Video mode attribute bits: hires (bit 2), 50 Hz (bit 1).
    pub mode: u8,
    /// Mode in effect for the current frame/line.
    hires: bool,
    ink: u8,
    paper: u8,
    alt_charset: bool,
    double: bool,
    blink: bool,
    /// A frame was completed since the last call to `take_frame_ready`.
    frame_ready: bool,
}

impl Default for Ula {
    fn default() -> Self {
        Self::new()
    }
}

impl Ula {
    pub fn new() -> Self {
        Ula {
            frame: vec![0; WIDTH * HEIGHT],
            line: 0,
            cycle: 0,
            frames: 0,
            mode: 0x02,
            hires: false,
            ink: 7,
            paper: 0,
            alt_charset: false,
            double: false,
            blink: false,
            frame_ready: false,
        }
    }

    pub fn lines_per_frame(&self) -> u32 {
        if self.mode & 0x02 != 0 { 312 } else { 264 }
    }

    pub fn take_frame_ready(&mut self) -> bool {
        std::mem::replace(&mut self.frame_ready, false)
    }

    /// One cycle; `ram` is the 64 KB RAM (the ULA only sees RAM).
    pub fn tick(&mut self, ram: &[u8]) {
        let line = self.line as usize;
        if line < HEIGHT && self.cycle < 40 {
            if self.cycle == 0 {
                self.ink = 7;
                self.paper = 0;
                self.alt_charset = false;
                self.double = false;
                self.blink = false;
                self.hires = self.mode & 0x04 != 0;
            }
            self.fetch(ram, line, self.cycle as usize);
        }
        self.cycle += 1;
        if self.cycle == CYCLES_PER_LINE {
            self.cycle = 0;
            self.line += 1;
            if self.line >= self.lines_per_frame() {
                self.line = 0;
                self.frames += 1;
                self.frame_ready = true;
            }
        }
    }

    fn fetch(&mut self, ram: &[u8], line: usize, col: usize) {
        let hires_area = self.hires && line < 200;
        let addr = if hires_area {
            0xA000 + line * 40 + col
        } else {
            // Text rows (in hires mode, rows 25-27 at BF68h).
            0xBB80 + (line / 8) * 40 + col
        };
        let b = ram[addr];
        let inverse = b & 0x80 != 0;
        let mut pixels: u8 = 0;
        if b & 0x60 == 0 {
            // Serial attribute.
            let v = b & 0x07;
            match b & 0x18 {
                0x00 => self.ink = v,
                0x08 => {
                    self.alt_charset = v & 1 != 0;
                    self.double = v & 2 != 0;
                    self.blink = v & 4 != 0;
                }
                0x10 => self.paper = v,
                _ => {
                    self.mode = b & 0x07;
                    // A hires switch also changes this line's fetches
                    // from the next byte on.
                    self.hires = self.mode & 0x04 != 0;
                }
            }
        } else if hires_area {
            pixels = b & 0x3F;
        } else {
            let mut row = line % 8;
            if self.double {
                row = ((line / 8) % 2 * 8 + row) / 2;
            }
            let charset = match (self.hires, self.alt_charset) {
                (false, false) => 0xB400,
                (false, true) => 0xB800,
                (true, false) => 0x9800,
                (true, true) => 0x9C00,
            };
            pixels = ram[charset + (b & 0x7F) as usize * 8 + row] & 0x3F;
        }
        if self.blink && self.frames & 0x20 != 0 {
            pixels = 0;
        }
        let (mut fg, mut bg) = (self.ink, self.paper);
        if inverse {
            fg ^= 7;
            bg ^= 7;
        }
        let out = &mut self.frame[line * WIDTH + col * 6..][..6];
        for (i, px) in out.iter_mut().enumerate() {
            *px = if pixels & (0x20 >> i) != 0 { fg } else { bg };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_frame(ula: &mut Ula, ram: &[u8]) {
        for _ in 0..ula.lines_per_frame() * CYCLES_PER_LINE {
            ula.tick(ram);
        }
    }

    #[test]
    fn text_char_and_attributes() {
        let mut ram = vec![0u8; 0x10000];
        // 'A' glyph: a single pixel line pattern.
        ram[0xB400 + 0x41 * 8] = 0b10_0001;
        ram[0xBB80] = 0x11; // paper red
        ram[0xBB81] = 0x02; // ink green
        ram[0xBB82] = 0x41;
        ram[0xBB83] = 0xC1; // inverse
        let mut ula = Ula::new();
        run_frame(&mut ula, &ram);
        let px = |x: usize, y: usize| ula.frame[y * WIDTH + x];
        assert_eq!(px(0, 0), 1, "attribute cell shows paper");
        assert_eq!(px(12, 0), 2);
        assert_eq!(px(13, 0), 1);
        assert_eq!(px(17, 0), 2);
        assert_eq!(px(18, 0), 2 ^ 7);
        assert_eq!(px(19, 0), 1 ^ 7);
        assert_eq!(px(0, 8), 0, "attributes reset each line");
    }

    #[test]
    fn hires_mode_switch() {
        let mut ram = vec![0u8; 0x10000];
        ram[0xBB80] = 0x1E; // hires, 50 Hz
        ram[0xA000 + 40] = 0x10; // line 1: paper black (00h would set ink black)
        ram[0xA000 + 41] = 0x7F; // line 1, column 1, all pixels on
        let mut ula = Ula::new();
        run_frame(&mut ula, &ram); // mode is picked up during this frame
        run_frame(&mut ula, &ram);
        assert_eq!(ula.mode & 0x04, 0x04);
        assert!(ula.frame[WIDTH + 6..WIDTH + 12].iter().all(|&c| c == 7));
        assert_eq!(ula.frame[WIDTH], 0);
    }

    #[test]
    fn frame_lengths() {
        let mut ula = Ula::new();
        let ram = vec![0u8; 0x10000];
        assert_eq!(ula.lines_per_frame(), 312);
        run_frame(&mut ula, &ram);
        assert!(ula.take_frame_ready());
    }
}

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
//!
//! [`UlaExt`] is an **experimental**, optional extension that the real
//! machine never had (registers at 0380h-038Fh, see its documentation): movable screen
//! addresses and a hires mode with separate colours. Unfitted or untouched,
//! the picture is exactly the stock ULA's.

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

/// Default addresses of the stock ULA.
pub const HIRES_BASE: u16 = 0xA000;
pub const TEXT_BASE: u16 = 0xBB80;
/// Default colour map of the extension: 8000 bytes under the hires
/// charsets (9800h).
pub const COLOUR_BASE: u16 = 0x7800;

/// Extended video registers (**experimental**, not on the real Oric):
///
/// | Address | Access | Meaning |
/// |---|---|---|
/// | 0380h | R/W | mode: 0 = stock, 1 = hires with separate colours |
/// | 0381h-0382h | R/W | hires bitmap address (low, high), default A000h |
/// | 0383h-0384h | R/W | text screen address, default BB80h |
/// | 0385h-0386h | R/W | colour map address, default 7800h |
/// | 0387h | R | current line, low byte |
/// | 0388h | R | bit 0 = line bit 8, bit 7 = vertical blank (line ≥ 224) |
/// | 038Fh | R | identification: E1h |
///
/// The registers are taken into account at the start of each line, so a
/// change shows from the next line (screen splits are possible). To flip
/// between two screens without tearing, write the address during the
/// vertical blank.
///
/// Separate-colour mode: lines 0-199 show 240×200 pixels; each bitmap byte
/// gives 6 pixels (bits 5-0, bit 7 inverts, bit 6 ignored, no serial
/// attributes), and the colour map byte at the same offset gives their
/// colours: bits 2-0 ink, bits 6-4 paper, bit 7 blink. Lines 200-223 show
/// text rows 25-27 as in stock hires mode.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UlaExt {
    pub mode: u8,
    pub hires_base: u16,
    pub text_base: u16,
    pub colour_base: u16,
}

pub const EXT_ID: u8 = 0xE1;

impl Default for UlaExt {
    fn default() -> Self {
        UlaExt {
            mode: 0,
            hires_base: HIRES_BASE,
            text_base: TEXT_BASE,
            colour_base: COLOUR_BASE,
        }
    }
}

impl UlaExt {
    pub fn decodes(addr: u16) -> bool {
        (0x0380..=0x038F).contains(&addr)
    }

    pub fn write(&mut self, addr: u16, v: u8) {
        let set_lo = |w: &mut u16| *w = (*w & 0xFF00) | v as u16;
        let set_hi = |w: &mut u16| *w = (*w & 0x00FF) | (v as u16) << 8;
        match addr & 0x0F {
            0x0 => self.mode = v,
            0x1 => set_lo(&mut self.hires_base),
            0x2 => set_hi(&mut self.hires_base),
            0x3 => set_lo(&mut self.text_base),
            0x4 => set_hi(&mut self.text_base),
            0x5 => set_lo(&mut self.colour_base),
            0x6 => set_hi(&mut self.colour_base),
            _ => {}
        }
    }

    /// Register read; `line` is the ULA's current line.
    pub fn read(&self, addr: u16, line: u32) -> u8 {
        match addr & 0x0F {
            0x0 => self.mode,
            0x1 => self.hires_base as u8,
            0x2 => (self.hires_base >> 8) as u8,
            0x3 => self.text_base as u8,
            0x4 => (self.text_base >> 8) as u8,
            0x5 => self.colour_base as u8,
            0x6 => (self.colour_base >> 8) as u8,
            0x7 => line as u8,
            0x8 => (line >> 8) as u8 & 1 | if line >= HEIGHT as u32 { 0x80 } else { 0 },
            0xF => EXT_ID,
            _ => 0xFF,
        }
    }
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
    /// Extension registers, if the extension is fitted.
    #[cfg_attr(feature = "serde", serde(default))]
    pub ext: Option<UlaExt>,
    /// Registers in effect for the current line.
    #[cfg_attr(feature = "serde", serde(default))]
    line_regs: UlaExt,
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
            ext: None,
            line_regs: UlaExt::default(),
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
                self.line_regs = self.ext.clone().unwrap_or_default();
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
        if self.line_regs.mode == 1 && line < 200 {
            return self.fetch_colour(ram, line, col);
        }
        let hires_area = self.hires && line < 200;
        let addr = if hires_area {
            self.line_regs.hires_base as usize + line * 40 + col
        } else {
            // Text rows (in hires mode, rows 25-27 at BF68h).
            self.line_regs.text_base as usize + (line / 8) * 40 + col
        };
        let b = ram[addr & 0xFFFF];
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
        self.put(line, col, pixels, fg, bg);
    }

    /// Separate-colour hires (extension mode 1): bitmap byte + colour byte.
    fn fetch_colour(&mut self, ram: &[u8], line: usize, col: usize) {
        let offset = line * 40 + col;
        let b = ram[(self.line_regs.hires_base as usize + offset) & 0xFFFF];
        let c = ram[(self.line_regs.colour_base as usize + offset) & 0xFFFF];
        let mut pixels = b & 0x3F;
        if c & 0x80 != 0 && self.frames & 0x20 != 0 {
            pixels = 0;
        }
        let (mut fg, mut bg) = (c & 0x07, (c >> 4) & 0x07);
        if b & 0x80 != 0 {
            fg ^= 7;
            bg ^= 7;
        }
        self.put(line, col, pixels, fg, bg);
    }

    fn put(&mut self, line: usize, col: usize, pixels: u8, fg: u8, bg: u8) {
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

    /// A screen with text, attributes and a hires part.
    fn busy_ram() -> Vec<u8> {
        let mut ram: Vec<u8> = (0..0x10000).map(|i| (i * 7 + i / 256) as u8).collect();
        ram[0xBB80] = 0x1E; // switch to hires from the first frame on
        ram
    }

    #[test]
    fn extension_untouched_changes_nothing() {
        let ram = busy_ram();
        let mut stock = Ula::new();
        let mut ext = Ula::new();
        ext.ext = Some(UlaExt::default());
        for _ in 0..3 {
            run_frame(&mut stock, &ram);
            run_frame(&mut ext, &ram);
            assert_eq!(stock.frame, ext.frame);
        }
    }

    #[test]
    fn moved_text_screen() {
        let mut ram = vec![0u8; 0x10000];
        ram[0x8000] = 0x01; // ink red, at the new text address
        ram[0x8001] = 0x7F; // DEL glyph: all pixels from the charset
        ram[0xB400 + 0x7F * 8] = 0x3F;
        let mut ula = Ula::new();
        let mut ext = UlaExt::default();
        ext.write(0x0383, 0x00);
        ext.write(0x0384, 0x80);
        ula.ext = Some(ext);
        run_frame(&mut ula, &ram);
        assert!(ula.frame[6..12].iter().all(|&c| c == 1));
    }

    #[test]
    fn separate_colour_hires() {
        let mut ram = vec![0u8; 0x10000];
        ram[0xA000] = 0x00; // would be an attribute (ink black) in stock mode
        ram[0xA001] = 0x61; // bit 6 ignored: pixels 100001
        ram[0xA002] = 0xBF; // all on, inverted
        ram[0x7800] = 0x14; // paper red, ink blue
        ram[0x7801] = 0x52; // paper magenta, ink green
        ram[0x7802] = 0x03; // paper black, ink yellow
        ram[0xBB80 + 25 * 40] = 0x02; // text row 25: ink green
        let mut ula = Ula::new();
        let mut ext = UlaExt::default();
        ext.write(0x0380, 1);
        ula.ext = Some(ext);
        run_frame(&mut ula, &ram);
        let px = |x: usize, y: usize| ula.frame[y * WIDTH + x];
        assert!((0..6).all(|x| px(x, 0) == 1), "paper on an all-0 byte");
        assert_eq!(px(6, 0), 2);
        assert_eq!(px(7, 0), 5);
        assert_eq!(px(11, 0), 2);
        assert!((12..18).all(|x| px(x, 0) == 3 ^ 7), "inverted ink");
        assert_eq!(px(0, 1), 0, "next line: its own colour bytes");
        assert_eq!(px(0, 200), 0, "text rows below the bitmap");
        assert_eq!(ula.mode & 0x04, 0, "the stock mode is left alone");
    }

    #[test]
    fn registers_apply_from_the_next_line() {
        let mut ram = vec![0u8; 0x10000];
        ram[0x7800 + 10 * 40] = 0x60; // line 10: paper cyan
        let mut ula = Ula::new();
        ula.ext = Some(UlaExt::default());
        let regs = |u: &Ula| u.ext.clone().unwrap();
        // Run to the middle of line 9, switch to colour mode.
        for _ in 0..(9 * CYCLES_PER_LINE + 20) {
            ula.tick(&ram);
        }
        assert_eq!(regs(&ula).read(0x0387, ula.line), 9);
        ula.ext.as_mut().unwrap().write(0x0380, 1);
        for _ in 0..(2 * CYCLES_PER_LINE) {
            ula.tick(&ram);
        }
        assert_eq!(ula.frame[9 * WIDTH + 239], 0, "line 9 kept its mode");
        assert_eq!(ula.frame[10 * WIDTH], 6, "line 10 in colour mode");
        while ula.line < 230 {
            ula.tick(&ram);
        }
        let ext = regs(&ula);
        assert_eq!(ext.read(0x0387, ula.line), 230);
        assert_eq!(ext.read(0x0388, ula.line), 0x80, "vertical blank");
        assert_eq!(ext.read(0x038F, 0), EXT_ID);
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

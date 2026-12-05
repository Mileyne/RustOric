//! System-font text renderer (fontdue + San Francisco), as in Macoleco.
//!
//! Draws into an ARGB buffer: text is blended over the existing colour and
//! the destination alpha is kept, so text must be drawn on an opaque or
//! semi-transparent panel.

use fontdue::{Font, FontSettings};

const FONTS: [&str; 3] = [
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/HelveticaNeue.ttc",
    "/System/Library/Fonts/Helvetica.ttc",
];

pub struct TextRenderer {
    font: Font,
}

impl TextRenderer {
    pub fn new() -> Result<Self, String> {
        let data = FONTS
            .iter()
            .find_map(|p| std::fs::read(p).ok())
            .ok_or("no usable system font found")?;
        let font = Font::from_bytes(data.as_slice(), FontSettings::default())?;
        Ok(TextRenderer { font })
    }

    /// Draws `text` with its top at `y`; returns the width used.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        buf: &mut [u32],
        buf_w: usize,
        buf_h: usize,
        x: usize,
        y: usize,
        text: &str,
        fg: u32,
        px: f32,
    ) -> usize {
        let ascent = self
            .font
            .horizontal_line_metrics(px)
            .map(|lm| lm.ascent.ceil() as isize)
            .unwrap_or(px as isize * 3 / 4);
        let mut cursor_x = x;
        for ch in text.chars() {
            let (m, bitmap) = self.font.rasterize(ch, px);
            let top = y as isize + ascent - m.height as isize - m.ymin as isize;
            for row in 0..m.height {
                let dy = top + row as isize;
                if dy < 0 || dy as usize >= buf_h {
                    continue;
                }
                for col in 0..m.width {
                    let dx = cursor_x as isize + col as isize + m.xmin as isize;
                    if dx < 0 || dx as usize >= buf_w {
                        continue;
                    }
                    let a = bitmap[row * m.width + col] as u32;
                    if a == 0 {
                        continue;
                    }
                    let idx = dy as usize * buf_w + dx as usize;
                    let dst = buf[idx];
                    let mix = |shift: u32| {
                        let f = (fg >> shift) & 0xFF;
                        let d = (dst >> shift) & 0xFF;
                        ((f * a + d * (255 - a)) / 255) << shift
                    };
                    buf[idx] = (dst & 0xFF00_0000) | mix(16) | mix(8) | mix(0);
                }
            }
            cursor_x += m.advance_width as usize;
        }
        cursor_x - x
    }

    pub fn measure(&self, text: &str, px: f32) -> usize {
        text.chars()
            .map(|c| self.font.metrics(c, px).advance_width as usize)
            .sum()
    }

    /// Line height for a font size.
    pub fn line_height(&self, px: f32) -> usize {
        match self.font.horizontal_line_metrics(px) {
            Some(lm) => (lm.ascent - lm.descent).ceil() as usize,
            None => px as usize,
        }
    }
}

/// Fills a rectangle (clipped) with an ARGB colour.
#[allow(clippy::too_many_arguments)]
pub fn fill(
    buf: &mut [u32],
    buf_w: usize,
    buf_h: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    argb: u32,
) {
    for row in y.min(buf_h)..(y + h).min(buf_h) {
        let line = &mut buf[row * buf_w..][..buf_w];
        for p in &mut line[x.min(buf_w)..(x + w).min(buf_w)] {
            *p = argb;
        }
    }
}

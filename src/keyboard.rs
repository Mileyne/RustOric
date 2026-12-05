//! Oric Atmos keyboard matrix.
//!
//! 8 rows selected by VIA PB0-2, 8 columns selected by the AY I/O port
//! (a column is tested when its bit is 0). PB3 reads 1 when a pressed key
//! lies in the selected row and in a tested column.
//!
//! The layout below comes from the ROM's translation table (FF78h, entry
//! `column × 8 + row`) and its scanning routine (F523h).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Space,
    Return,
    Escape,
    Delete,
    Ctrl,
    LeftShift,
    RightShift,
    Funct,
    Up,
    Down,
    Left,
    Right,
}

/// `(row, column)` of a key.
pub fn position(key: Key) -> Option<(u8, u8)> {
    use Key::*;
    const COLS: [&str; 8] = [
        "7JMK\0UY8",
        "NT69,IHL",
        "5RB;.OG0",
        "VF4-\0PE/",
        "\0\0\0\0\0\0\0\0",
        "1\0Z\0\0\0A\0",
        "XQ2\\\0]S\0",
        "3DC'\0[W=",
    ];
    let pos = match key {
        Space => (4, 0),
        Up => (4, 3),
        Ctrl => (2, 4),
        LeftShift => (4, 4),
        Funct => (5, 4),
        RightShift => (7, 4),
        Escape => (1, 5),
        Left => (4, 5),
        Delete => (5, 5),
        Return => (7, 5),
        Down => (4, 6),
        Right => (4, 7),
        Char(c) => {
            let c = c.to_ascii_uppercase();
            if c == '\0' {
                return None;
            }
            return COLS.iter().enumerate().find_map(|(col, s)| {
                s.chars()
                    .position(|k| k == c)
                    .map(|row| (row as u8, col as u8))
            });
        }
    };
    Some(pos)
}

/// Keys to press for a character typed on a US-like Atmos layout
/// (lowercase letters give uppercase in the default CAPS mode).
pub fn keys_for_char(c: char) -> Option<Vec<Key>> {
    use Key::*;
    let shifted = |k: char| Some(vec![LeftShift, Char(k)]);
    match c {
        '\n' => Some(vec![Return]),
        ' ' => Some(vec![Space]),
        '!' => shifted('1'),
        '@' => shifted('2'),
        '#' => shifted('3'),
        '$' => shifted('4'),
        '%' => shifted('5'),
        '^' => shifted('6'),
        '&' => shifted('7'),
        '*' => shifted('8'),
        '(' => shifted('9'),
        ')' => shifted('0'),
        '_' => shifted('-'),
        '+' => shifted('='),
        '|' => shifted('\\'),
        '{' => shifted('['),
        '}' => shifted(']'),
        ':' => shifted(';'),
        '"' => shifted('\''),
        '<' => shifted(','),
        '>' => shifted('.'),
        '?' => shifted('/'),
        c if position(Char(c)).is_some() => Some(vec![Char(c)]),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
pub struct Keyboard {
    /// One byte per row, bit = column; 1 = pressed.
    pub rows: [u8; 8],
}

impl Keyboard {
    pub fn set(&mut self, key: Key, pressed: bool) {
        if let Some((row, col)) = position(key) {
            if pressed {
                self.rows[row as usize] |= 1 << col;
            } else {
                self.rows[row as usize] &= !(1 << col);
            }
        }
    }

    pub fn release_all(&mut self) {
        self.rows = [0; 8];
    }

    /// PB3 level for the row on PB0-2 and the AY port A column mask.
    pub fn sense(&self, row: u8, columns: u8) -> bool {
        self.rows[(row & 7) as usize] & !columns != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_rom_table() {
        let rom = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/basic11b.rom"));
        let Ok(rom) = rom else { return };
        let table = &rom[0x3F78..0x3F78 + 64];
        for (i, &code) in table.iter().enumerate() {
            let (col, row) = (i / 8, i % 8);
            let ch = (code & 0x7F) as char;
            let key = match code & 0x7F {
                0 => continue,
                0x0D => Key::Return,
                0x1B => Key::Escape,
                0x7F => Key::Delete,
                0x08 => Key::Left,
                0x09 => Key::Right,
                0x0A => Key::Down,
                0x0B => Key::Up,
                0x20 => Key::Space,
                _ => Key::Char(ch),
            };
            assert_eq!(position(key), Some((row as u8, col as u8)), "{code:02X}");
        }
    }

    #[test]
    fn sense() {
        let mut kb = Keyboard::default();
        kb.set(Key::Char('A'), true); // row 6, column 5
        assert!(kb.sense(6, !0x20));
        assert!(!kb.sense(6, !0x10));
        assert!(!kb.sense(5, 0x00));
    }
}

//! Host keyboard → Oric keys.
//!
//! Letters and the special keys (RETURN, arrows, SHIFT, CTRL…) follow the
//! physical keys: a game sees SHIFT+A as on the machine. Digits and symbols
//! follow the *character typed* (SDL text input), whatever the host layout:
//! on an AZERTY keyboard the ":" key gives the Oric's SHIFT+";", and SHIFT+&
//! gives "1". While such a key is held, the Oric SHIFT (and FUNCT, as
//! macOS composes some symbols with Option) is forced to what the character
//! needs, then restored to the physical state on release.

use std::collections::HashMap;

use rustoric::keyboard::keys_for_char;
use rustoric::{Key, Oric};
use sdl2::keyboard::Scancode;

/// A key typed by its character.
#[derive(Debug, Clone, Copy)]
struct Symbol {
    key: Key,
    shift: bool,
}

#[derive(Default)]
pub struct Input {
    /// Physical keys held (letters, modifiers, special keys).
    physical: HashMap<Scancode, Key>,
    /// Character keys held, oldest first; the last one sets the modifiers.
    symbols: Vec<(Scancode, Symbol)>,
    /// A key went down that should produce a character: waiting for its
    /// text event.
    awaiting_text: Option<Scancode>,
}

impl Input {
    /// A key went down (not a repeat). `key` is its physical mapping, None
    /// for keys typed by their character.
    pub fn key_down(&mut self, oric: &mut Oric, sc: Scancode, key: Option<Key>) {
        match key {
            Some(k) => {
                self.physical.insert(sc, k);
                oric.set_key(k, true);
                self.awaiting_text = None;
            }
            None => self.awaiting_text = Some(sc),
        }
        self.sync_modifiers(oric);
    }

    /// Text produced by the last key down.
    pub fn text(&mut self, oric: &mut Oric, text: &str) {
        let Some(sc) = self.awaiting_text.take() else {
            return; // letters and space are already handled physically
        };
        let Some(keys) = text.chars().next().and_then(keys_for_char) else {
            return;
        };
        let Some(&key) = keys.last() else {
            return;
        };
        let shift = keys.contains(&Key::LeftShift);
        self.release_symbol(oric, sc);
        self.symbols.push((sc, Symbol { key, shift }));
        oric.set_key(key, true);
        self.sync_modifiers(oric);
    }

    pub fn key_up(&mut self, oric: &mut Oric, sc: Scancode) {
        if self.awaiting_text == Some(sc) {
            self.awaiting_text = None;
        }
        if let Some(k) = self.physical.remove(&sc) {
            oric.set_key(k, false);
        }
        self.release_symbol(oric, sc);
        self.sync_modifiers(oric);
    }

    /// Releases everything (state loaded, focus lost).
    pub fn release_all(&mut self, oric: &mut Oric) {
        for (_, k) in self.physical.drain() {
            oric.set_key(k, false);
        }
        for (_, s) in self.symbols.drain(..) {
            oric.set_key(s.key, false);
        }
        self.awaiting_text = None;
        self.sync_modifiers(oric);
    }

    fn release_symbol(&mut self, oric: &mut Oric, sc: Scancode) {
        if let Some(i) = self.symbols.iter().position(|(s, _)| *s == sc) {
            let (_, sym) = self.symbols.remove(i);
            // The same Oric key may still be held by another host key.
            if !self.symbols.iter().any(|(_, s)| s.key == sym.key)
                && !self.physical.values().any(|k| *k == sym.key)
            {
                oric.set_key(sym.key, false);
            }
        }
    }

    fn sync_modifiers(&self, oric: &mut Oric) {
        let held = |k: Key| self.physical.values().any(|p| *p == k);
        match self.symbols.last() {
            Some((_, sym)) => {
                oric.set_key(Key::LeftShift, sym.shift);
                oric.set_key(Key::RightShift, false);
                oric.set_key(Key::Funct, false);
            }
            None => {
                for k in [Key::LeftShift, Key::RightShift, Key::Funct] {
                    oric.set_key(k, held(k));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustoric::keyboard::position;

    fn oric() -> Oric {
        Oric::new(vec![0; 0x4000]).unwrap()
    }

    fn down(oric: &Oric, k: Key) -> bool {
        let (row, col) = position(k).unwrap();
        oric.bus.keyboard.rows[row as usize] & (1 << col) != 0
    }

    #[test]
    fn azerty_colon_is_shift_semicolon() {
        let (mut o, mut i) = (oric(), Input::default());
        // The ":" key of an AZERTY keyboard (US "." position), no Shift.
        i.key_down(&mut o, Scancode::Period, None);
        i.text(&mut o, ":");
        assert!(down(&o, Key::Char(';')) && down(&o, Key::LeftShift));
        i.key_up(&mut o, Scancode::Period);
        assert!(!down(&o, Key::Char(';')) && !down(&o, Key::LeftShift));
    }

    #[test]
    fn shifted_digit_drops_the_shift_then_restores_it() {
        let (mut o, mut i) = (oric(), Input::default());
        i.key_down(&mut o, Scancode::LShift, Some(Key::LeftShift));
        i.key_down(&mut o, Scancode::Num1, None);
        i.text(&mut o, "1");
        assert!(down(&o, Key::Char('1')) && !down(&o, Key::LeftShift));
        i.key_up(&mut o, Scancode::Num1);
        assert!(!down(&o, Key::Char('1')) && down(&o, Key::LeftShift));
    }

    #[test]
    fn letters_are_physical_and_their_text_is_ignored() {
        let (mut o, mut i) = (oric(), Input::default());
        i.key_down(&mut o, Scancode::A, Some(Key::Char('A')));
        i.text(&mut o, "a");
        assert!(down(&o, Key::Char('A')));
        i.key_up(&mut o, Scancode::A);
        assert!(!down(&o, Key::Char('A')));
    }
}

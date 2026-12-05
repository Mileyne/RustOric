//! # RustOric
//!
//! Cycle-exact Oric Atmos emulator built on the
//! [Rust6502](https://github.com/Mileyne/Rust6502) core: VIA 6522, AY-3-8912
//! sound, ULA video (text, hires, serial attributes), keyboard matrix and
//! cassette (.tap images played as a real signal on CB1), Microdisc and
//! Jasmin disk interfaces (WD1793, MFM_DISK images).

pub mod ay;
pub mod disk;
pub mod interface;
pub mod jasmin;
pub mod keyboard;
pub mod microdisc;
pub mod oric;
pub mod tape;
pub mod ula;
pub mod via;
pub mod wd1793;

pub use disk::Disk;
pub use interface::DiskInterface;
pub use keyboard::Key;
#[cfg(feature = "serde")]
pub use oric::Snapshot;
pub use oric::{Oric, OricBus};
pub use tape::{Recorder, TapProgram, Tape};

/// CPU clock (Hz).
pub const CPU_CLOCK: u32 = 1_000_000;

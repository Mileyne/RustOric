//! Window GUI: a toolbar on top (buttons) and a status bar at the bottom
//! (emulation speed, tape, drives). The layout and the hit-testing are pure
//! functions of the window width and of a [`Status`], so they are testable
//! without a window.

use super::text::{TextRenderer, fill};

/// Font size of the toolbar and the status bar.
pub const PX: f32 = 14.0;
const PAD: usize = 6;
const GAP: usize = 4;
const GROUP_GAP: usize = 14;

const BAR: u32 = 0xFF1F_2937;
const BTN: u32 = 0xFF37_4151;
const BTN_HOT: u32 = 0xFF4B_5563;
const BTN_ON: u32 = 0xFF1D_4ED8;
const BTN_OFF: u32 = 0xFF29_303C;
const FG: u32 = 0xE5E7EB;
const DIM: u32 = 0x6B7280;
const GREEN: u32 = 0x4ADE80;
const AMBER: u32 = 0xFBBF24;
const RED: u32 = 0xF87171;
const LED_OFF: u32 = 0xFF4B_5563;

/// What a button (or a key) asks the emulator to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// The Atmos reset button (NMI).
    Reset,
    PowerCycle,
    JasminBoot,
    Pause,
    /// Toggles full-speed emulation (the Tab key does it while held).
    Turbo,
    TapeInsert,
    TapeEject,
    TapeRewind,
    TapeRecord,
    DiskInsert(usize),
    DiskEject(usize),
    SaveState,
    LoadState,
    Debug,
    Quit,
}

#[derive(Clone, Default)]
pub struct TapeInfo {
    pub name: String,
    pub progress: f32,
    /// The motor is on and the tape is moving.
    pub running: bool,
}

#[derive(Clone, Default)]
pub struct DiskInfo {
    pub name: String,
    /// Modified since it was read.
    pub dirty: bool,
}

/// Everything the GUI shows.
#[derive(Clone, Default)]
pub struct Status {
    pub paused: bool,
    pub turbo: bool,
    pub debug: bool,
    /// Bytes recorded so far while recording a CSAVE.
    pub recording: Option<usize>,
    pub tape: Option<TapeInfo>,
    /// Name of the disk interface fitted, if any.
    pub interface: Option<&'static str>,
    pub jasmin: bool,
    pub disks: [Option<DiskInfo>; 2],
    /// Drive LEDs (A to D): the controller has been busy lately.
    pub active: [bool; 4],
    /// Emulation speed in % of real time (None: not measured, e.g. paused).
    pub speed: Option<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rc {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rc {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x as i32
            && y >= self.y as i32
            && x < (self.x + self.w) as i32
            && y < (self.y + self.h) as i32
    }
}

#[derive(Clone, Debug)]
pub struct Button {
    pub rc: Rc,
    pub action: Action,
    pub label: String,
    /// Shown pressed (pause, turbo, recording, debug panel).
    pub on: bool,
    pub enabled: bool,
}

pub struct Layout {
    pub buttons: Vec<Button>,
    /// Height of the toolbar (top of the window).
    pub top: usize,
    /// Height of the status bar (bottom of the window).
    pub bottom: usize,
}

impl Layout {
    /// The enabled button under the pointer.
    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.buttons
            .iter()
            .position(|b| b.enabled && b.rc.contains(x, y))
    }

    /// Part of the window left to the emulated screen.
    pub fn game_area(&self, win_w: usize, win_h: usize) -> Rc {
        Rc {
            x: 0,
            y: self.top,
            w: win_w,
            h: win_h.saturating_sub(self.top + self.bottom).max(1),
        }
    }
}

/// The buttons, grouped (a wider gap between groups).
fn buttons(st: &Status) -> Vec<(usize, Action, &'static str, bool, bool)> {
    let tape = st.tape.is_some();
    let disk = |d: usize| st.disks[d].is_some();
    let mut v = vec![
        (0, Action::Reset, "Reset", false, true),
        (0, Action::PowerCycle, "Power", false, true),
    ];
    if st.jasmin {
        v.push((0, Action::JasminBoot, "BOOT", false, true));
    }
    v.extend([
        (1, Action::Pause, "Pause", st.paused, true),
        (1, Action::Turbo, "Turbo", st.turbo, true),
        (2, Action::TapeInsert, "Cassette…", false, true),
        (2, Action::TapeEject, "Éjecter", false, tape),
        (2, Action::TapeRewind, "Rembobiner", false, tape),
        (
            2,
            Action::TapeRecord,
            "Enregistrer",
            st.recording.is_some(),
            true,
        ),
        (3, Action::DiskInsert(0), "Disque A…", false, true),
        (3, Action::DiskEject(0), "Éjecter A", false, disk(0)),
        (3, Action::DiskInsert(1), "Disque B…", false, true),
        (3, Action::DiskEject(1), "Éjecter B", false, disk(1)),
        (4, Action::SaveState, "Sauver", false, true),
        (4, Action::LoadState, "Charger", false, true),
        (4, Action::Debug, "Debug", st.debug, true),
    ]);
    v
}

/// Places the buttons in rows that fit `width`. `measure` gives the width
/// of a text and `line_h` the height of a line.
pub fn layout(width: usize, line_h: usize, measure: &dyn Fn(&str) -> usize, st: &Status) -> Layout {
    let bh = line_h + 8;
    let (mut x, mut row) = (PAD, 0);
    let mut last_group = 0;
    let mut out = Vec::new();
    for (group, action, label, on, enabled) in buttons(st) {
        let w = measure(label) + 16;
        if x > PAD {
            x += if group != last_group { GROUP_GAP } else { GAP };
        }
        if x + w + PAD > width && x > PAD {
            x = PAD;
            row += 1;
        }
        out.push(Button {
            rc: Rc {
                x,
                y: PAD / 2 + row * (bh + GAP),
                w,
                h: bh,
            },
            action,
            label: label.to_string(),
            on,
            enabled,
        });
        x += w;
        last_group = group;
    }
    Layout {
        buttons: out,
        top: PAD + (row + 1) * bh + row * GAP,
        bottom: line_h + 10,
    }
}

/// Which drive LED is lit, hover state and so on are drawn here.
#[allow(clippy::too_many_arguments)]
pub fn render(
    buf: &mut [u32],
    w: usize,
    h: usize,
    tr: &TextRenderer,
    layout: &Layout,
    st: &Status,
    hover: Option<usize>,
) {
    fill(buf, w, h, 0, 0, w, layout.top, BAR);
    for (i, b) in layout.buttons.iter().enumerate() {
        let bg = match (b.enabled, b.on, hover == Some(i)) {
            (false, _, _) => BTN_OFF,
            (_, true, _) => BTN_ON,
            (_, _, true) => BTN_HOT,
            _ => BTN,
        };
        fill(buf, w, h, b.rc.x, b.rc.y, b.rc.w, b.rc.h, bg);
        let fg = if b.enabled { FG } else { DIM };
        tr.draw(buf, w, h, b.rc.x + 8, b.rc.y + 4, &b.label, fg, PX);
    }

    // Status bar.
    let y0 = h.saturating_sub(layout.bottom);
    fill(buf, w, h, 0, y0, w, layout.bottom, BAR);
    let ty = y0 + 5;
    let mut x = PAD + 2;
    let text = |buf: &mut [u32], x: &mut usize, s: &str, col: u32| {
        *x += tr.draw(buf, w, h, *x, ty, s, col, PX) + 4;
    };
    let lh = tr.line_height(PX);

    match (st.paused, st.speed) {
        (true, _) => text(buf, &mut x, "PAUSE", AMBER),
        (_, Some(s)) => {
            let col = if s >= 95.0 { GREEN } else { AMBER };
            text(buf, &mut x, &format!("{s:.0} %"), col);
        }
        _ => text(buf, &mut x, "— %", DIM),
    }
    if st.turbo && !st.paused {
        text(buf, &mut x, "TURBO", AMBER);
    }
    x += 12;

    // Tape.
    if let Some(rec) = st.recording {
        text(buf, &mut x, &format!("REC {rec} octets"), RED);
    } else if let Some(t) = &st.tape {
        text(buf, &mut x, &format!("K7 {}", t.name), FG);
        let (bw, bh) = (70, lh / 2);
        let by = ty + lh / 4;
        fill(buf, w, h, x, by, bw, bh, LED_OFF);
        let done = (t.progress.clamp(0.0, 1.0) * bw as f32) as usize;
        fill(
            buf,
            w,
            h,
            x,
            by,
            done,
            bh,
            if t.running { GREEN } else { AMBER },
        );
        x += bw + 6;
        text(buf, &mut x, &format!("{:.0} %", t.progress * 100.0), FG);
    } else {
        text(buf, &mut x, "K7 —", DIM);
    }
    x += 12;

    // Drives.
    for (d, disk) in st.disks.iter().enumerate() {
        let name = ["A", "B"][d];
        let lit = st.active[d];
        let led = lh / 2;
        fill(
            buf,
            w,
            h,
            x,
            ty + lh / 4,
            led,
            led,
            if lit { 0xFFEF_4444 } else { LED_OFF },
        );
        x += led + 4;
        match disk {
            Some(i) => text(
                buf,
                &mut x,
                &format!("{name} {}{}", i.name, if i.dirty { " *" } else { "" }),
                FG,
            ),
            None => text(buf, &mut x, &format!("{name} —"), DIM),
        }
        x += 8;
    }

    // Interface, right-aligned if there is room.
    let label = st.interface.unwrap_or("pas de contrôleur de disque");
    let lw = tr.measure(label, PX);
    let rx = w.saturating_sub(lw + PAD + 2);
    if rx > x {
        tr.draw(buf, w, h, rx, ty, label, DIM, PX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 8 pixels per character.
    fn measure(s: &str) -> usize {
        s.chars().count() * 8
    }

    fn lay(width: usize, st: &Status) -> Layout {
        layout(width, 16, &measure, st)
    }

    fn find(l: &Layout, a: Action) -> &Button {
        l.buttons.iter().find(|b| b.action == a).unwrap()
    }

    #[test]
    fn wide_window_has_one_row() {
        let l = lay(2000, &Status::default());
        assert!(l.buttons.iter().all(|b| b.rc.y == l.buttons[0].rc.y));
        assert!(l.top > l.buttons[0].rc.h);
    }

    #[test]
    fn narrow_window_wraps_without_overflow() {
        let st = Status::default();
        let wide = lay(2000, &st);
        let l = lay(400, &st);
        assert!(l.top > wide.top, "more rows");
        for b in &l.buttons {
            assert!(b.rc.x + b.rc.w <= 400, "{} overflows", b.label);
            assert!(b.rc.y + b.rc.h <= l.top, "{} outside the bar", b.label);
        }
        // No two buttons overlap.
        for (i, a) in l.buttons.iter().enumerate() {
            for b in &l.buttons[i + 1..] {
                let apart = a.rc.x + a.rc.w <= b.rc.x
                    || b.rc.x + b.rc.w <= a.rc.x
                    || a.rc.y + a.rc.h <= b.rc.y
                    || b.rc.y + b.rc.h <= a.rc.y;
                assert!(apart, "{} / {}", a.label, b.label);
            }
        }
    }

    #[test]
    fn ejects_follow_the_media() {
        let mut st = Status::default();
        let l = lay(2000, &st);
        for a in [
            Action::TapeEject,
            Action::DiskEject(0),
            Action::DiskEject(1),
        ] {
            assert!(!find(&l, a).enabled);
        }
        st.tape = Some(TapeInfo::default());
        st.disks[1] = Some(DiskInfo::default());
        let l = lay(2000, &st);
        assert!(find(&l, Action::TapeEject).enabled);
        assert!(find(&l, Action::TapeRewind).enabled);
        assert!(!find(&l, Action::DiskEject(0)).enabled);
        assert!(find(&l, Action::DiskEject(1)).enabled);
    }

    #[test]
    fn boot_button_only_with_a_jasmin() {
        let mut st = Status::default();
        assert!(lay(2000, &st).buttons.iter().all(|b| b.label != "BOOT"));
        st.jasmin = true;
        assert!(lay(2000, &st).buttons.iter().any(|b| b.label == "BOOT"));
    }

    #[test]
    fn toggles_show_pressed() {
        let st = Status {
            paused: true,
            recording: Some(0),
            ..Default::default()
        };
        let l = lay(2000, &st);
        assert!(find(&l, Action::Pause).on);
        assert!(find(&l, Action::TapeRecord).on);
        assert!(!find(&l, Action::Turbo).on);
    }

    #[test]
    fn hit_test_finds_enabled_buttons_only() {
        let l = lay(2000, &Status::default());
        let reset = find(&l, Action::Reset);
        let (cx, cy) = (reset.rc.x as i32 + 2, reset.rc.y as i32 + 2);
        assert_eq!(
            l.hit(cx, cy).map(|i| l.buttons[i].action),
            Some(Action::Reset)
        );
        let eject = find(&l, Action::TapeEject);
        assert_eq!(l.hit(eject.rc.x as i32 + 2, eject.rc.y as i32 + 2), None);
        assert_eq!(l.hit(-1, -1), None);
        assert_eq!(l.hit(cx, l.top as i32 + 50), None);
    }

    #[test]
    fn game_area_sits_between_the_bars() {
        let l = lay(800, &Status::default());
        let g = l.game_area(800, 600);
        assert_eq!(g.y, l.top);
        assert_eq!(g.y + g.h + l.bottom, 600);
        // A window too small for the bars still gives a valid area.
        assert!(l.game_area(800, 10).h >= 1);
    }
}

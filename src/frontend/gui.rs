//! Menu overlaid on the emulation window, shown only on request (F12): a vertical list driven by the keyboard (arrows, Enter,
//! Esc) or the mouse. Its layout and navigation are pure functions of the
//! window size and of a [`Status`], so they are testable without a window.
//! While it is closed, a small HUD in the corner reports activity (tape,
//! disk, pause, turbo).

use super::text::{TextRenderer, fill};

/// Font size of the menu.
pub const PX: f32 = 15.0;
const PAD: usize = 12;
const ROW_PAD: usize = 4;
const GROUP_GAP: usize = 8;

const BAR: u32 = 0xE01F_2937;
const SEL: u32 = 0xF01D_4ED8;
const FG: u32 = 0xE5E7EB;
const DIM: u32 = 0x9CA3AF;
const TITLE: u32 = 0xFBBF24;
const GREEN: u32 = 0x4ADE80;
const AMBER: u32 = 0xFBBF24;
const RED: u32 = 0xF87171;
const LED_OFF: u32 = 0xFF4B_5563;

/// What a menu entry (or a key) asks the emulator to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// Closes the menu.
    CloseMenu,
    OpenMenu,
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
pub struct Item {
    pub action: Action,
    pub label: String,
    /// Right-aligned complement (state, file name).
    pub detail: String,
    pub enabled: bool,
    /// Starts a new group (a little space above).
    pub gap: bool,
}

/// The entries of the menu for the current state.
pub fn items(st: &Status) -> Vec<Item> {
    let it = |action, label: &str, detail: String, enabled, gap| Item {
        action,
        label: label.to_string(),
        detail,
        enabled,
        gap,
    };
    let yn = |b: bool| if b { "oui" } else { "non" }.to_string();
    let none = String::new;
    let disk = |d: usize| st.disks[d].as_ref().map(|i| i.name.clone());
    let mut v = vec![
        it(Action::CloseMenu, "Reprendre", none(), true, false),
        it(Action::Reset, "Reset (NMI)", "F1".into(), true, true),
        it(
            Action::PowerCycle,
            "Power (redémarrage)",
            "F2".into(),
            true,
            false,
        ),
    ];
    if st.jasmin {
        v.push(it(
            Action::JasminBoot,
            "BOOT Jasmin",
            "Maj+F1".into(),
            true,
            false,
        ));
    }
    v.extend([
        it(Action::Pause, "Pause", yn(st.paused), true, true),
        it(Action::Turbo, "Turbo", yn(st.turbo), true, false),
        it(
            Action::TapeInsert,
            "Cassette…",
            st.tape.as_ref().map(|t| t.name.clone()).unwrap_or_default(),
            true,
            true,
        ),
        it(
            Action::TapeEject,
            "Éjecter la cassette",
            none(),
            st.tape.is_some(),
            false,
        ),
        it(
            Action::TapeRewind,
            "Rembobiner",
            "F3".into(),
            st.tape.is_some(),
            false,
        ),
        it(
            Action::TapeRecord,
            if st.recording.is_some() {
                "Arrêter l'enregistrement"
            } else {
                "Enregistrer (CSAVE)"
            },
            "F4".into(),
            true,
            false,
        ),
        it(
            Action::DiskInsert(0),
            "Disquette A…",
            disk(0).unwrap_or_default(),
            true,
            true,
        ),
        it(
            Action::DiskEject(0),
            "Éjecter A",
            none(),
            st.disks[0].is_some(),
            false,
        ),
        it(
            Action::DiskInsert(1),
            "Disquette B…",
            disk(1).unwrap_or_default(),
            true,
            false,
        ),
        it(
            Action::DiskEject(1),
            "Éjecter B",
            none(),
            st.disks[1].is_some(),
            false,
        ),
        it(Action::SaveState, "Sauver l'état", "F5".into(), true, true),
        it(
            Action::LoadState,
            "Charger l'état",
            "F6".into(),
            true,
            false,
        ),
        it(Action::Debug, "Panneau debug", yn(st.debug), true, false),
        it(Action::Quit, "Quitter", "⌘Q".into(), true, true),
    ]);
    v
}

/// The state shown under the entries.
pub fn status_lines(st: &Status) -> Vec<(String, u32)> {
    let mut v = Vec::new();
    let speed = match (st.paused, st.speed) {
        (true, _) => ("Pause".to_string(), AMBER),
        (_, Some(s)) => (
            format!("Vitesse {s:.0} %"),
            if s >= 95.0 { GREEN } else { AMBER },
        ),
        _ => ("Vitesse —".to_string(), DIM),
    };
    v.push(speed);
    if let Some(n) = st.recording {
        v.push((format!("Enregistrement : {n} octets"), RED));
    } else if let Some(t) = &st.tape {
        v.push((
            format!("Cassette {} : {:.0} %", t.name, t.progress * 100.0),
            FG,
        ));
    }
    for (d, name) in ["A", "B"].iter().enumerate() {
        if let Some(i) = &st.disks[d] {
            let led = if st.active[d] { " (accès)" } else { "" };
            let dirty = if i.dirty { " *" } else { "" };
            v.push((format!("Lecteur {name} : {}{dirty}{led}", i.name), FG));
        }
    }
    v.push((
        st.interface
            .unwrap_or("Pas de contrôleur de disque")
            .to_string(),
        DIM,
    ));
    v
}

/// Open state and selection of the menu.
#[derive(Default)]
pub struct Menu {
    pub open: bool,
    pub selected: usize,
}

impl Menu {
    pub fn open(&mut self, items: &[Item]) {
        self.open = true;
        self.selected = items.iter().position(|i| i.enabled).unwrap_or(0);
    }

    /// Moves the selection to the next enabled entry (wrapping around).
    pub fn step(&mut self, items: &[Item], dir: isize) {
        let n = items.len() as isize;
        for k in 1..=n {
            let j = (self.selected as isize + dir * k).rem_euclid(n) as usize;
            if items[j].enabled {
                self.selected = j;
                return;
            }
        }
    }

    pub fn current(&self, items: &[Item]) -> Option<Action> {
        items
            .get(self.selected)
            .filter(|i| i.enabled)
            .map(|i| i.action)
    }
}

pub struct Layout {
    pub panel: Rc,
    /// One rectangle per entry.
    pub rows: Vec<Rc>,
    /// Top of the status lines.
    pub status_y: usize,
    pub line_h: usize,
}

impl Layout {
    /// The enabled entry under the pointer.
    pub fn hit(&self, items: &[Item], x: i32, y: i32) -> Option<usize> {
        self.rows
            .iter()
            .zip(items)
            .position(|(r, i)| i.enabled && r.contains(x, y))
    }
}

/// Centres the panel in the window; `measure` gives the width of a text.
pub fn layout(
    win_w: usize,
    win_h: usize,
    line_h: usize,
    measure: &dyn Fn(&str) -> usize,
    items: &[Item],
    status: &[(String, u32)],
) -> Layout {
    let row_h = line_h + 2 * ROW_PAD;
    let widest = items
        .iter()
        .map(|i| measure(&i.label) + 24 + measure(&i.detail))
        .chain(status.iter().map(|(s, _)| measure(s)))
        .chain([measure("RustOric")])
        .max()
        .unwrap_or(0);
    let w = (widest + 2 * PAD).max(300).min(win_w);
    let rows_h: usize = items
        .iter()
        .map(|i| row_h + if i.gap { GROUP_GAP } else { 0 })
        .sum();
    let title_h = line_h + PAD;
    let status_h = status.len() * (line_h + 2) + PAD;
    let h = title_h + rows_h + status_h + PAD;
    let panel = Rc {
        x: win_w.saturating_sub(w) / 2,
        y: win_h.saturating_sub(h) / 2,
        w,
        h,
    };
    let mut y = panel.y + PAD + title_h;
    let mut rows = Vec::new();
    for i in items {
        if i.gap {
            y += GROUP_GAP;
        }
        rows.push(Rc {
            x: panel.x + PAD / 2,
            y,
            w: w - PAD,
            h: row_h,
        });
        y += row_h;
    }
    Layout {
        panel,
        rows,
        status_y: y + PAD / 2,
        line_h,
    }
}

/// Activity shown in the corner while the menu is hidden; empty when idle.
pub fn hud(st: &Status) -> Vec<String> {
    let mut v = Vec::new();
    if st.paused {
        v.push("PAUSE".to_string());
    } else if st.turbo || st.speed.is_some_and(|s| s > 105.0) {
        v.push(format!("TURBO {:.0} %", st.speed.unwrap_or(0.0)));
    } else if st.speed.is_some_and(|s| s < 90.0) {
        v.push(format!("{:.0} %", st.speed.unwrap_or(0.0)));
    }
    if let Some(n) = st.recording {
        v.push(format!("REC {n} octets"));
    } else if let Some(t) = st.tape.as_ref().filter(|t| t.running) {
        v.push(format!("K7 {:.0} %", t.progress * 100.0));
    }
    for (d, name) in ["A", "B", "C", "D"].iter().enumerate() {
        if st.active[d] {
            v.push(format!("Disque {name}"));
        }
    }
    v
}

/// Draws the HUD lines at the top right.
pub fn render_hud(buf: &mut [u32], w: usize, h: usize, tr: &TextRenderer, lines: &[String]) {
    let lh = tr.line_height(PX);
    let mut y = PAD;
    for l in lines {
        let lw = tr.measure(l, PX);
        let x = w.saturating_sub(lw + 2 * PAD + PAD);
        fill(buf, w, h, x, y, lw + 2 * PAD, lh + 6, BAR);
        tr.draw(buf, w, h, x + PAD, y + 3, l, FG, PX);
        y += lh + 10;
    }
}

/// Draws the menu: panel, entries (selected one highlighted), status.
#[allow(clippy::too_many_arguments)]
pub fn render(
    buf: &mut [u32],
    w: usize,
    h: usize,
    tr: &TextRenderer,
    layout: &Layout,
    items: &[Item],
    status: &[(String, u32)],
    selected: usize,
) {
    let p = layout.panel;
    fill(buf, w, h, p.x, p.y, p.w, p.h, BAR);
    tr.draw(buf, w, h, p.x + PAD, p.y + PAD / 2, "RustOric", TITLE, PX);
    for (n, (item, r)) in items.iter().zip(&layout.rows).enumerate() {
        if n == selected && item.enabled {
            fill(buf, w, h, r.x, r.y, r.w, r.h, SEL);
        }
        let fg = if item.enabled { FG } else { 0x6B7280 };
        tr.draw(buf, w, h, r.x + PAD / 2, r.y + ROW_PAD, &item.label, fg, PX);
        if !item.detail.is_empty() {
            let dw = tr.measure(&item.detail, PX);
            let x = (r.x + r.w).saturating_sub(dw + PAD / 2);
            tr.draw(buf, w, h, x, r.y + ROW_PAD, &item.detail, DIM, PX);
        }
    }
    let mut y = layout.status_y;
    fill(buf, w, h, p.x + PAD, y - PAD / 4, p.w - 2 * PAD, 1, LED_OFF);
    for (line, col) in status {
        tr.draw(buf, w, h, p.x + PAD, y + 2, line, *col, PX);
        y += layout.line_h + 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 8 pixels per character.
    fn measure(s: &str) -> usize {
        s.chars().count() * 8
    }

    fn lay(st: &Status) -> (Vec<Item>, Layout) {
        let items = items(st);
        let l = layout(800, 600, 16, &measure, &items, &status_lines(st));
        (items, l)
    }

    fn find(items: &[Item], a: Action) -> usize {
        items.iter().position(|i| i.action == a).unwrap()
    }

    #[test]
    fn panel_is_centred_and_holds_the_rows() {
        let (items, l) = lay(&Status::default());
        assert_eq!(l.rows.len(), items.len());
        let p = l.panel;
        assert_eq!(p.x * 2 + p.w, 800);
        assert_eq!(p.y * 2 + p.h, 600);
        for r in &l.rows {
            assert!(r.x >= p.x && r.x + r.w <= p.x + p.w);
            assert!(r.y >= p.y && r.y + r.h <= p.y + p.h);
        }
        for pair in l.rows.windows(2) {
            assert!(pair[0].y + pair[0].h <= pair[1].y, "rows overlap");
        }
        assert!(l.status_y >= l.rows.last().unwrap().y + l.rows[0].h);
    }

    #[test]
    fn ejects_follow_the_media() {
        let mut st = Status::default();
        let (items, _) = lay(&st);
        for a in [
            Action::TapeEject,
            Action::DiskEject(0),
            Action::DiskEject(1),
        ] {
            assert!(!items[find(&items, a)].enabled);
        }
        st.tape = Some(TapeInfo::default());
        st.disks[1] = Some(DiskInfo::default());
        let (items, _) = lay(&st);
        assert!(items[find(&items, Action::TapeEject)].enabled);
        assert!(items[find(&items, Action::TapeRewind)].enabled);
        assert!(!items[find(&items, Action::DiskEject(0))].enabled);
        assert!(items[find(&items, Action::DiskEject(1))].enabled);
    }

    #[test]
    fn boot_entry_only_with_a_jasmin() {
        let mut st = Status::default();
        assert!(items(&st).iter().all(|i| i.action != Action::JasminBoot));
        st.jasmin = true;
        assert!(items(&st).iter().any(|i| i.action == Action::JasminBoot));
    }

    #[test]
    fn details_show_the_state() {
        let st = Status {
            paused: true,
            tape: Some(TapeInfo {
                name: "game.tap".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let items = items(&st);
        assert_eq!(items[find(&items, Action::Pause)].detail, "oui");
        assert_eq!(items[find(&items, Action::Turbo)].detail, "non");
        assert_eq!(items[find(&items, Action::TapeInsert)].detail, "game.tap");
    }

    #[test]
    fn navigation_skips_disabled_entries_and_wraps() {
        let (items, _) = lay(&Status::default());
        let mut m = Menu::default();
        m.open(&items);
        assert_eq!(m.current(&items), Some(Action::CloseMenu));
        // Walking down never lands on a disabled entry.
        for _ in 0..items.len() * 2 {
            m.step(&items, 1);
            assert!(items[m.selected].enabled);
        }
        // Up from the first wraps to the last (Quitter).
        m.selected = 0;
        m.step(&items, -1);
        assert_eq!(m.current(&items), Some(Action::Quit));
    }

    #[test]
    fn hit_test_finds_enabled_entries_only() {
        let (items, l) = lay(&Status::default());
        let reset = find(&items, Action::Reset);
        let r = l.rows[reset];
        assert_eq!(l.hit(&items, r.x as i32 + 3, r.y as i32 + 3), Some(reset));
        let eject = l.rows[find(&items, Action::TapeEject)];
        assert_eq!(l.hit(&items, eject.x as i32 + 3, eject.y as i32 + 3), None);
        assert_eq!(l.hit(&items, -1, -1), None);
    }

    #[test]
    fn hud_reports_activity_only() {
        assert!(hud(&Status::default()).is_empty());
        let st = Status {
            paused: true,
            active: [true, false, false, false],
            tape: Some(TapeInfo {
                running: true,
                progress: 0.5,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(hud(&st), ["PAUSE", "K7 50 %", "Disque A"]);
    }
}

//! Debug panel (as in Macoleco): semi-transparent strip on the left of the
//! window with the CPU registers, the disassembly from PC, the state of the
//! VIA, AY, ULA and tape, and the frame timing. F10 toggles it; when the
//! emulation is paused (F7) it also lists the stepping keys.

use rustoric::{DiskInterface, Oric};

use super::text::{TextRenderer, fill};

pub const DEBUG_W: usize = 300;
/// Instructions disassembled from PC.
pub const CODE_LINES: usize = 6;

const BG: u32 = 0xCC11_1827;
const FG: u32 = 0xDDEEFF;
const HI: u32 = 0xFFFF44;
const DIM: u32 = 0x8899AA;
const GRN: u32 = 0x44EE44;
const RED: u32 = 0xFF5555;
const SIZE: f32 = 13.0;

/// Frame timing: emulation time of the last frame and of the last 3 s.
#[derive(Default)]
pub struct Perf {
    pub tick_us: u64,
    pub history: std::collections::VecDeque<u64>,
}

impl Perf {
    pub fn push(&mut self, us: u64) {
        self.tick_us = us;
        self.history.push_back(us);
        if self.history.len() > 150 {
            self.history.pop_front();
        }
    }
}

struct Painter<'a> {
    buf: &'a mut [u32],
    w: usize,
    h: usize,
    tr: &'a TextRenderer,
    y: usize,
    lh: usize,
}

impl Painter<'_> {
    fn text(&mut self, x: usize, s: &str, col: u32) -> usize {
        self.tr
            .draw(self.buf, self.w, self.h, x, self.y, s, col, SIZE)
    }
    fn line(&mut self, s: &str, col: u32) {
        self.text(6, s, col);
        self.y += self.lh;
    }
    fn head(&mut self, s: &str) {
        self.y += 4;
        self.line(s, HI);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    buf: &mut [u32],
    win_w: usize,
    win_h: usize,
    top: usize,
    oric: &Oric,
    tr: &TextRenderer,
    perf: &Perf,
    paused: bool,
) {
    fill(
        buf,
        win_w,
        win_h,
        0,
        top,
        DEBUG_W,
        win_h.saturating_sub(top),
        BG,
    );
    let mut p = Painter {
        buf,
        w: win_w,
        h: win_h,
        tr,
        y: top + 6,
        lh: tr.line_height(SIZE) + 3,
    };
    let cpu = &oric.cpu;
    let bus = &oric.bus;

    if paused {
        p.head("── PAUSE ──");
        p.line("F7 run   F8 step   ⇧F8 over   F9 frame", GRN);
    }
    p.head("── CPU 6502 ──");
    p.line(
        &format!(
            "PC {:04X}   A {:02X}   X {:02X}   Y {:02X}   S {:02X}",
            cpu.pc, cpu.a, cpu.x, cpu.y, cpu.s
        ),
        FG,
    );
    // P flags: set ones in green, clear ones dimmed.
    let mut x = 6 + p.text(6, &format!("P  {:02X}   ", cpu.p), FG);
    for (i, name) in ["N", "V", "-", "B", "D", "I", "Z", "C"].iter().enumerate() {
        let set = cpu.p & (0x80 >> i) != 0;
        x += p.text(x, name, if set { GRN } else { DIM }) + 4;
    }
    p.y += p.lh;
    let irq = if bus.via.irq() { "IRQ" } else { "" };
    let state = if cpu.jammed { "JAM" } else { "" };
    p.line(&format!("CYC {}   {irq} {state}", bus.cycles), DIM);

    p.head("── CODE ──");
    let mut addr = cpu.pc;
    for i in 0..CODE_LINES {
        let ins = rust6502::disassemble(|a| bus.peek(a), addr);
        let bytes: Vec<String> = (0..ins.len as u16)
            .map(|k| format!("{:02X}", bus.peek(addr.wrapping_add(k))))
            .collect();
        p.text(6, &format!("{addr:04X}"), DIM);
        p.text(50, &bytes.join(" "), DIM);
        let col = if i == 0 {
            GRN
        } else if ins.undocumented {
            RED
        } else {
            FG
        };
        p.text(130, &ins.text, col);
        p.y += p.lh;
        addr = addr.wrapping_add(ins.len as u16);
    }

    let v = &bus.via;
    p.head("── VIA 6522 ──");
    p.line(
        &format!(
            "ORA {:02X} DDRA {:02X}   ORB {:02X} DDRB {:02X}",
            v.ora, v.ddra, v.orb, v.ddrb
        ),
        FG,
    );
    p.line(
        &format!(
            "T1 {:04X} / {:04X}   T2 {:04X}",
            v.t1_counter, v.t1_latch, v.t2_counter
        ),
        FG,
    );
    p.line(
        &format!(
            "ACR {:02X}  PCR {:02X}  IFR {:02X}  IER {:02X}",
            v.acr, v.pcr, v.ifr, v.ier
        ),
        FG,
    );

    let r = &bus.ay.regs;
    p.head("── AY-3-8912 ──");
    for (ch, name) in ["A", "B", "C"].iter().enumerate() {
        let period = u16::from_le_bytes([r[ch * 2], r[ch * 2 + 1]]);
        let tone = r[7] & (1 << ch) == 0;
        let noise = r[7] & (8 << ch) == 0;
        let vol = if r[8 + ch] & 0x10 != 0 {
            "env".to_string()
        } else {
            format!("{:2}", r[8 + ch] & 15)
        };
        let col = if (tone || noise) && r[8 + ch] != 0 {
            FG
        } else {
            DIM
        };
        p.line(
            &format!(
                "{name}  per {period:4}  vol {vol}  {}{}",
                if tone { "T" } else { "-" },
                if noise { "N" } else { "-" }
            ),
            col,
        );
    }
    p.line(
        &format!(
            "noise {:2}  env {:5} shape {:X}  port {:02X}",
            r[6],
            u16::from_le_bytes([r[11], r[12]]),
            r[13],
            r[14]
        ),
        DIM,
    );

    let u = &bus.ula;
    p.head("── ULA ──");
    p.line(
        &format!(
            "{} {} Hz   line {:3} cyc {:2}   frame {}",
            if u.mode & 4 != 0 { "HIRES" } else { "TEXT" },
            if u.mode & 2 != 0 { 50 } else { 60 },
            u.line,
            u.cycle,
            u.frames
        ),
        FG,
    );
    if let Some(x) = &u.ext {
        p.line(
            &format!(
                "EXT (exp.) {}  HIRES {:04X}  TEXT {:04X}  COL {:04X}",
                if x.mode == 1 { "COLOUR" } else { "STOCK " },
                x.hires_base,
                x.text_base,
                x.colour_base
            ),
            if *x == Default::default() { DIM } else { GRN },
        );
    }

    p.head("── TAPE ──");
    let motor = if bus.motor_on() {
        "motor ON"
    } else {
        "motor off"
    };
    match &bus.tape {
        Some(t) => p.line(
            &format!("{motor}   {:.1} %", t.progress() * 100.0),
            if bus.motor_on() { GRN } else { FG },
        ),
        None => p.line(&format!("{motor}   no tape"), DIM),
    }
    if bus.recorder.is_some() {
        p.line("recording", RED);
    }

    if let Some(board) = &bus.disk_interface {
        let f = board.fdc();
        p.head(&format!("── {} / WD1793 ──", board.name().to_uppercase()));
        p.line(
            &format!(
                "CMD {:02X}  ST {:02X}  T {:02X}  S {:02X}  D {:02X}",
                f.command,
                f.status(),
                f.track,
                f.sector,
                f.data
            ),
            if f.busy() { GRN } else { FG },
        );
        let drive = ["A", "B", "C", "D"][f.drive];
        let disk = match &f.drives[f.drive].disk {
            Some(d) if d.dirty => "modified",
            Some(_) => "disk",
            None => "empty",
        };
        p.line(
            &format!(
                "drive {drive} ({disk})  side {}  cyl {:2}  byte {:4}",
                f.side, f.drives[f.drive].cylinder, f.pos
            ),
            FG,
        );
        let lines =
            if f.intrq { "INTRQ " } else { "" }.to_string() + if f.drq { "DRQ" } else { "" };
        let mapping = match board {
            DiskInterface::Microdisc(md) => format!(
                "CTRL {:02X}  {}  {}  {lines}",
                md.control,
                if md.romdis() { "overlay" } else { "BASIC" },
                if md.eprom_visible() { "EPROM" } else { "" },
            ),
            DiskInterface::Jasmin(j) => format!(
                "{}  {lines}",
                if j.overlay {
                    "overlay"
                } else if j.romdis {
                    "boot ROM"
                } else {
                    "BASIC"
                },
            ),
        };
        p.line(&mapping, DIM);
    }

    p.head("── PERF ──");
    const BUDGET: u64 = 20_000;
    let col = |v: u64| {
        if v < BUDGET / 2 {
            GRN
        } else if v < BUDGET * 4 / 5 {
            FG
        } else {
            RED
        }
    };
    p.line(
        &format!("TICK {} µs  (budget {BUDGET} µs)", perf.tick_us),
        col(perf.tick_us),
    );
    if let (Some(mn), Some(mx)) = (perf.history.iter().min(), perf.history.iter().max()) {
        p.line(&format!("3 s:  min {mn} µs   max {mx} µs"), col(*mx));
    }
}

/// Message box in the bottom-left corner.
pub fn render_osd(buf: &mut [u32], win_w: usize, win_h: usize, tr: &TextRenderer, text: &str) {
    let px = (win_h as f32 / 28.0).clamp(14.0, 28.0);
    let pad = (px * 0.6) as usize;
    let (bw, bh) = (tr.measure(text, px) + pad * 2, px as usize + pad * 2);
    let (bx, by) = (pad, win_h.saturating_sub(bh + pad));
    fill(buf, win_w, win_h, bx, by, bw, bh, 0xFF1F_2937);
    tr.draw(buf, win_w, win_h, bx + pad, by + pad, text, FG, px);
}

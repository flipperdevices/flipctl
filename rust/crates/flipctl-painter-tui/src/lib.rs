//! The terminal painter: draws a frame into a ratatui buffer (one cell per
//! screen unit). The `flipctl-term` binary flushes it to a real terminal; the
//! showroom converts the same buffer to HTML with [`to_html`].

use flipctl_contract::layout::{FieldKind, Frame, ItemKind, Rect};
use flipctl_contract::{ChartKind, TextAlign, Tone};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect as TRect;
use ratatui_core::style::{Color, Modifier, Style};

pub const BG: Color = Color::Rgb(24, 20, 17);
pub const FG: Color = Color::Rgb(226, 216, 204);
pub const DIM: Color = Color::Rgb(128, 118, 108);
pub const ORANGE: Color = Color::Rgb(255, 140, 30);
pub const PANEL: Color = Color::Rgb(44, 37, 31);
pub const DANGER: Color = Color::Rgb(255, 92, 72);

/// A one-cell stand-in for a pixel icon. Plain text symbols, not emoji, so
/// they take the theme's color and keep columns aligned.
pub fn symbol(icon: &str) -> &'static str {
    match icon {
        "wifi" | "wifi-small" => "≋",
        "bluetooth" => "ᛒ",
        "network" => "⌘",
        "ping" => "↯",
        "weather" => "☁",
        "radio" => "⌁",
        "thermometer" => "°",
        "dice" => "⚄",
        "apps" => "▦",
        "spinner" => "◌",
        _ => "•",
    }
}

pub fn paint(frame: &Frame) -> Buffer {
    let area = TRect::new(0, 0, frame.width as u16, frame.height as u16);
    let mut buf = Buffer::empty(area);
    buf.set_style(area, Style::default().bg(BG).fg(FG));
    let body = frame.body;
    for it in &frame.items {
        let clip = if it.in_body { body } else { Rect::new(0.0, 0.0, frame.width, frame.height) };
        let mut c = Canvas { buf: &mut buf, clip };
        c.item(&it.kind, it.rect, it.focused);
    }
    buf
}

struct Canvas<'a> {
    buf: &'a mut Buffer,
    clip: Rect,
}

impl Canvas<'_> {
    fn ok(&self, x: i32, y: i32) -> bool {
        x >= self.clip.x as i32 && y >= self.clip.y as i32 && (x as f32) < self.clip.right() && (y as f32) < self.clip.bottom()
    }
    fn put(&mut self, x: i32, y: i32, s: &str, max: i32, st: Style) {
        for (i, ch) in s.chars().take(max.max(0) as usize).enumerate() {
            let cx = x + i as i32;
            if self.ok(cx, y) {
                if let Some(cell) = self.buf.cell_mut((cx as u16, y as u16)) {
                    cell.set_char(ch).set_style(st);
                }
            }
        }
    }
    fn fill(&mut self, r: Rect, st: Style) {
        for y in r.y as i32..(r.y + r.h) as i32 {
            for x in r.x as i32..(r.x + r.w) as i32 {
                if self.ok(x, y) {
                    if let Some(cell) = self.buf.cell_mut((x as u16, y as u16)) {
                        cell.set_char(' ').set_style(st);
                    }
                }
            }
        }
    }

    fn item(&mut self, kind: &ItemKind, r: Rect, focused: bool) {
        let (x, y, w, h) = (r.x as i32, r.y as i32, r.w as i32, r.h as i32);
        let norm = Style::default().fg(FG).bg(BG);
        let dim = Style::default().fg(DIM).bg(BG);
        let hi = Style::default().fg(BG).bg(ORANGE).add_modifier(Modifier::BOLD);
        match kind {
            ItemKind::StatusBar { .. } => {}
            ItemKind::TitleBar { title, icon } => {
                let st = Style::default().fg(ORANGE).bg(PANEL).add_modifier(Modifier::BOLD);
                self.fill(r, Style::default().bg(PANEL));
                let off = match icon.as_deref().map(symbol) {
                    Some(sym) => {
                        self.put(x + 1, y, sym, 1, st);
                        2
                    }
                    None => 0,
                };
                self.put(x + 1 + off, y, title, w - 2 - off, st);
            }
            ItemKind::Softkey { label, enabled, hint, .. } => {
                let bg = Style::default().bg(PANEL);
                self.fill(r, bg);
                if let Some(l) = label {
                    let k = hint.clone().unwrap_or_default();
                    let text = if k.is_empty() { l.clone() } else { format!("{k} {l}") };
                    let n = text.chars().count() as i32;
                    let sx = x + ((w - n) / 2).max(0);
                    let kn = k.chars().count() as i32;
                    let key_st = Style::default().fg(if *enabled { ORANGE } else { DIM }).bg(PANEL).add_modifier(Modifier::BOLD);
                    let lab_st = Style::default().fg(if *enabled { FG } else { DIM }).bg(PANEL);
                    self.put(sx, y, &k, w, key_st);
                    let off = if kn > 0 { kn + 1 } else { 0 };
                    self.put(sx + off, y, l, w - off, lab_st);
                }
            }
            ItemKind::Panel { border } => {
                if *border && w >= 2 && h >= 2 {
                    let st = dim;
                    self.put(x, y, &format!("╭{}╮", "─".repeat((w - 2) as usize)), w, st);
                    for yy in y + 1..y + h - 1 {
                        self.put(x, yy, "│", 1, st);
                        self.put(x + w - 1, yy, "│", 1, st);
                    }
                    self.put(x, y + h - 1, &format!("╰{}╯", "─".repeat((w - 2) as usize)), w, st);
                }
            }
            ItemKind::Text { lines, tone, align, size } => {
                let mut st = match tone {
                    Tone::Normal => norm,
                    Tone::Dim => dim,
                    Tone::Accent => Style::default().fg(ORANGE).bg(BG),
                    Tone::Danger => Style::default().fg(DANGER).bg(BG),
                };
                if *size == flipctl_contract::TextSize::Large {
                    st = st.add_modifier(Modifier::BOLD);
                }
                for (i, l) in lines.iter().enumerate() {
                    let n = l.chars().count() as i32;
                    let tx = match align {
                        TextAlign::Start => x,
                        TextAlign::Center => x + (w - n) / 2,
                        TextAlign::End => x + w - n,
                    };
                    self.put(tx, y + i as i32, l, w, st);
                }
            }
            ItemKind::Button { label, primary, enabled } => {
                let st = if focused {
                    hi
                } else if !*enabled {
                    dim
                } else if *primary {
                    Style::default().fg(ORANGE).bg(PANEL).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(FG).bg(PANEL)
                };
                self.fill(Rect::new(r.x, r.y, r.w, 1.0), st);
                let n = label.chars().count() as i32;
                self.put(x + ((w - n) / 2).max(1), y, label, w - 2, st);
            }
            ItemKind::Row { label, detail, actionable, icon, toggle } => {
                let st = if focused { hi } else { norm };
                self.fill(Rect::new(r.x, r.y, r.w, 1.0), st);
                let mut right = w - 1;
                if let Some(on) = toggle {
                    self.put(x + w - 4, y, if *on { "[x]" } else { "[ ]" }, 3, if focused { hi } else { Style::default().fg(ORANGE).bg(BG) });
                    right -= 4;
                } else if *actionable {
                    self.put(x + w - 2, y, "›", 1, if focused { hi } else { dim });
                    right -= 2;
                }
                if let Some(d) = detail {
                    let n = d.chars().count() as i32;
                    self.put(x + right - n, y, d, n, if focused { hi } else { dim });
                    right -= n + 1;
                }
                let mut lx = x + 1;
                if let Some(sym) = icon.as_deref().map(symbol) {
                    self.put(lx, y, sym, 1, if focused { hi } else { Style::default().fg(ORANGE).bg(BG) });
                    lx += 2;
                }
                self.put(lx, y, label, right - (lx - x), st);
            }
            ItemKind::Field { label, value, field } => {
                let st = if focused { hi } else { norm };
                self.fill(Rect::new(r.x, r.y, r.w, 1.0), if focused { hi } else { Style::default().bg(BG) });
                let shown = match field {
                    FieldKind::Toggle => if value == "On" { "[x]".to_string() } else { "[ ]".to_string() },
                    FieldKind::Number { .. } | FieldKind::Select { .. } => format!("‹ {value} ›"),
                    FieldKind::Text => format!("[{value}]"),
                };
                let n = shown.chars().count() as i32;
                self.put(x + w - n - 1, y, &shown, n, if focused { hi } else { Style::default().fg(ORANGE).bg(BG) });
                self.put(x + 1, y, label, w - n - 3, st);
            }
            ItemKind::TableRow { header, cells } => {
                for (c, t) in cells {
                    let st = if *header { Style::default().fg(ORANGE).bg(BG).add_modifier(Modifier::BOLD) } else { norm };
                    self.put(c.x as i32, y, t, c.w as i32 - 1, st);
                }
            }
            ItemKind::Progress { label, value } => {
                let lab = label.clone().unwrap_or_default();
                let ln = lab.chars().count() as i32;
                self.put(x, y, &lab, w, norm);
                let bx = x + if ln > 0 { ln + 1 } else { 0 };
                let bw = (w - (bx - x)).max(1);
                let bar: String = match value {
                    Some(v) => {
                        let f = (bw as f64 * v.clamp(0.0, 1.0)).round() as usize;
                        "█".repeat(f) + &"░".repeat(bw as usize - f)
                    }
                    None => "▒░".repeat(bw as usize / 2 + 1),
                };
                self.put(bx, y, &bar, bw, Style::default().fg(ORANGE).bg(BG));
            }
            ItemKind::Gauge { label, value, min, max, text } => {
                self.put(x, y, label, w, norm);
                let n = text.chars().count() as i32;
                self.put(x + w - n, y, text, n, Style::default().fg(ORANGE).bg(BG).add_modifier(Modifier::BOLD));
                if h > 1 {
                    let frac = if value.is_finite() && max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 };
                    let f = (w as f64 * frac).round() as usize;
                    let bar = "█".repeat(f) + &"░".repeat(w as usize - f);
                    self.put(x, y + 1, &bar, w, Style::default().fg(ORANGE).bg(BG));
                }
            }
            ItemKind::Chart { label, values, kind, min, max } => {
                let mut top = y;
                if let Some(l) = label {
                    self.put(x, y, l, w, dim);
                    top += 1;
                }
                let rows = (y + h - top).max(1);
                if values.is_empty() || max <= min {
                    return;
                }
                const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
                // Resample to one column per cell.
                let n = values.len();
                let cols = w.min(if *kind == ChartKind::Bar { n as i32 } else { w }).max(1);
                for cx in 0..cols {
                    let i = (cx as usize * n) / cols as usize;
                    let frac = ((values[i.min(n - 1)] - min) / (max - min)).clamp(0.0, 1.0);
                    let eighths = (frac * (rows * 8) as f64).round() as i32;
                    for ry in 0..rows {
                        let level = (eighths - ry * 8).clamp(0, 8) as usize;
                        let ch = BLOCKS[level].to_string();
                        self.put(x + cx, top + rows - 1 - ry, &ch, 1, Style::default().fg(ORANGE).bg(BG));
                    }
                }
            }
            ItemKind::Pixels { rows, .. } | ItemKind::Surface { rows, .. } => {
                // Braille: 2x4 dots per cell.
                let ph = rows.len();
                let pw = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
                let grid: Vec<Vec<bool>> = rows.iter().map(|r| r.chars().map(|c| c == '#' || c == '+').collect()).collect();
                let on = |i: usize, j: usize| grid.get(j).and_then(|r| r.get(i)).copied().unwrap_or(false);
                const BITS: [[u32; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
                for cy in 0..ph.div_ceil(4) {
                    for cx in 0..pw.div_ceil(2) {
                        let mut b = 0;
                        for (dx, col) in BITS.iter().enumerate() {
                            for (dy, bit) in col.iter().enumerate() {
                                if on(cx * 2 + dx, cy * 4 + dy) {
                                    b |= bit;
                                }
                            }
                        }
                        let ch = char::from_u32(0x2800 + b).unwrap_or(' ').to_string();
                        let st = if matches!(kind, ItemKind::Surface { .. }) && focused { Style::default().fg(ORANGE).bg(PANEL) } else { Style::default().fg(ORANGE).bg(BG) };
                        self.put(x + cx as i32, y + cy as i32, &ch, 1, st);
                    }
                }
            }
            ItemKind::Divider => self.put(x, y, &"─".repeat(w.max(0) as usize), w, dim),
            ItemKind::Scrollbar { offset, visible, total } => {
                let th = ((h as f32) * visible / total).max(1.0) as i32;
                let ty = y + ((h - th) as f32 * offset / (total - visible).max(1.0)).round() as i32;
                for yy in y..y + h {
                    let ch = if yy >= ty && yy < ty + th { "┃" } else { "│" };
                    self.put(x, yy, ch, 1, if ch == "┃" { Style::default().fg(ORANGE).bg(BG) } else { dim });
                }
            }
        }
    }
}

fn css(c: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => "inherit".into(),
    }
}

/// Renders a buffer as `<span>`s, one line per row, merging runs of equal
/// style. Used by the showroom to show the real terminal output.
pub fn to_html(buf: &Buffer) -> String {
    let area = buf.area;
    let mut out = String::new();
    for y in 0..area.height {
        let mut run = String::new();
        let mut cur: Option<(Color, Color, bool)> = None;
        let flush = |out: &mut String, run: &mut String, st: Option<(Color, Color, bool)>| {
            if let Some((fg, bg, bold)) = st {
                out.push_str(&format!(
                    "<span style=\"color:{};background:{}{}\">{}</span>",
                    css(fg),
                    css(bg),
                    if bold { ";font-weight:700" } else { "" },
                    run
                ));
            }
            run.clear();
        };
        for x in 0..area.width {
            let cell = &buf[(x, y)];
            let st = (cell.fg, cell.bg, cell.modifier.contains(Modifier::BOLD));
            if cur != Some(st) {
                flush(&mut out, &mut run, cur);
                cur = Some(st);
            }
            for ch in cell.symbol().chars() {
                match ch {
                    '<' => run.push_str("&lt;"),
                    '>' => run.push_str("&gt;"),
                    '&' => run.push_str("&amp;"),
                    c => run.push(c),
                }
            }
        }
        flush(&mut out, &mut run, cur);
        out.push('\n');
    }
    out
}

/// Plain text, for tests and logs.
pub fn to_text(buf: &Buffer) -> String {
    let mut s = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            s.push_str(buf[(x, y)].symbol());
        }
        s.push('\n');
    }
    s
}

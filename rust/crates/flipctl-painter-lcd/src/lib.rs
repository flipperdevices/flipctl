//! The LCD painter: draws a frame into a grayscale framebuffer, in the
//! Flipper One style: a black status bar, gray title band, proportional
//! bitmap fonts, rounded pills, and a selection outline with a drop shadow
//! that slides between rows.
//!
//! Levels go from ink (0) to backlight (255) and are quantized to the
//! profile's depth; [`to_rgba`] tints them orange like the backlight.
//!
//! [`paint`] draws a frame as it is. [`Animator`] remembers the previous
//! frames of one display and returns an [`Anim`] for [`paint_at`]: the
//! selection outline and scrolling glide, pressed items flash, and the
//! focused row's icon plays.

pub mod anim;
mod canvas;

pub use anim::{Anim, Animator, Press};
use canvas::Canvas;
use flipctl_contract::layout::{FieldKind, Frame, ItemKind, Rect};
use flipctl_contract::profile::{Depth, Edge, Glyph, Profile};
use flipctl_contract::{ChartKind, SoftkeyRole, SystemStatus, TextAlign, TextSize, Tone};
use flipctl_pixels::Face;

pub const INK: u8 = 0;
pub const PAPER: u8 = 255;
/// Pills, title band.
const LIGHT: u8 = 229;
/// Dividers.
const RULE: u8 = 222;
/// Dim text.
const MID: u8 = 128;
/// Disabled and inactive outlines.
const SOFT: u8 = 190;

/// A grayscale framebuffer, row-major, one byte per pixel.
pub struct Lcd {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Paints `frame` for `profile` with no animation.
pub fn paint(frame: &Frame, profile: &Profile) -> Lcd {
    paint_at(frame, profile, &Anim::default())
}

/// Paints `frame` at one moment of an animation.
pub fn paint_at(frame: &Frame, profile: &Profile, anim: &Anim) -> Lcd {
    let (w, h) = (frame.width as i32, frame.height as i32);
    let mut c = Canvas::new(w, h, PAPER);
    let fonts = Fonts::for_profile(profile);
    let body = frame.body;
    let shift = anim.scroll_shift;
    let pressed_focus = matches!(anim.pressed, Some(Press::Focus));
    for it in &frame.items {
        let mut r = it.rect;
        if it.in_body {
            r.y += shift;
            c.clip = Some(ri(&body));
        } else {
            c.clip = None;
        }
        let st = State { focused: it.focused, pressed: it.focused && pressed_focus, now: anim.now_ms, focus_ms: anim.now_ms - anim.focus_since_ms };
        let pressed_key = match (&it.kind, anim.pressed) {
            (ItemKind::Softkey { role, .. }, Some(Press::Softkey(p))) => *role == p,
            _ => false,
        };
        draw_item(&mut c, &fonts, &it.kind, r, st, pressed_key);
    }
    // The selection outline is drawn last so it can glide over rows.
    if let Some(fr) = anim.focus_rect.or_else(|| frame.focused.map(|i| frame.focus_order[i].rect)) {
        let surface = frame.focused.is_some_and(|i| matches!(frame.focus_order[i].target, flipctl_contract::Target::Surface { .. }));
        if !pressed_focus && !surface {
            c.clip = Some(ri(&body));
            selection(&mut c, ri(&fr));
        }
    }
    c.clip = None;
    if let Some(t) = &anim.toast {
        toast(&mut c, &fonts, t);
    }
    let mut lcd = Lcd { width: w as u32, height: h as u32, pixels: c.px };
    quantize(&mut lcd, profile.screen.depth);
    lcd
}

/// Orange backlight and dark ink, like the device.
pub fn to_rgba(lcd: &Lcd) -> Vec<u8> {
    const INK_RGB: [f32; 3] = [26.0, 14.0, 6.0];
    const LIT_RGB: [f32; 3] = [255.0, 140.0, 30.0];
    let mut out = Vec::with_capacity(lcd.pixels.len() * 4);
    for &v in &lcd.pixels {
        let t = v as f32 / 255.0;
        for c in 0..3 {
            out.push((INK_RGB[c] + (LIT_RGB[c] - INK_RGB[c]) * t) as u8);
        }
        out.push(255);
    }
    out
}

fn quantize(lcd: &mut Lcd, depth: Depth) {
    let levels: u32 = match depth {
        Depth::Mono => 2,
        Depth::Gray4 => 4,
        Depth::Gray64 | Depth::Color => 64,
    };
    for v in &mut lcd.pixels {
        if levels == 2 {
            *v = if *v >= 160 { PAPER } else { INK };
        } else {
            let q = (*v as u32 * (levels - 1) + 127) / 255;
            *v = (q * 255 / (levels - 1)) as u8;
        }
    }
}

struct Fonts {
    small: &'static Face,
    normal: &'static Face,
    large: &'static Face,
    bold: &'static Face,
    small_bold: &'static Face,
}

fn face_for(g: &Glyph) -> &'static Face {
    g.face.as_deref().and_then(flipctl_pixels::face).unwrap_or_else(|| flipctl_pixels::face(if g.h >= 12.0 { "operator" } else { "operator-8" }).unwrap())
}

fn bold_for(g: &Glyph) -> &'static Face {
    g.face.as_deref().and_then(flipctl_pixels::bold).unwrap_or_else(|| flipctl_pixels::face(if g.h >= 12.0 { "operator-bold" } else { "operator-8-bold" }).unwrap())
}

impl Fonts {
    fn for_profile(p: &Profile) -> Self {
        Self {
            small: face_for(&p.font.small),
            normal: face_for(&p.font.normal),
            large: face_for(&p.font.large),
            bold: bold_for(&p.font.normal),
            small_bold: bold_for(&p.font.small),
        }
    }
    fn get(&self, s: TextSize) -> &'static Face {
        match s {
            TextSize::Small => self.small,
            TextSize::Normal => self.normal,
            TextSize::Large => self.large,
        }
    }
}

#[derive(Clone, Copy)]
struct State {
    focused: bool,
    pressed: bool,
    now: f64,
    /// Time since this item got focus, for its icon animation.
    focus_ms: f64,
}

/// Integer rectangle (x, y, w, h).
type R = (i32, i32, i32, i32);

fn ri(r: &Rect) -> R {
    (r.x.round() as i32, r.y.round() as i32, r.w.round().max(0.0) as i32, r.h.round().max(0.0) as i32)
}

/// Top of a line of `f` centered in a box of height `h`.
fn mid_y(y: i32, h: i32, f: &Face) -> i32 {
    // Center the cap height (ascent minus the padding row), not the descenders.
    y + (h - (f.ascent - 1)) / 2 - 1
}

/// The focus outline: 1px, rounded, with a 2px shadow right and below.
fn selection(c: &mut Canvas, (x, y, w, h): R) {
    if w < 4 || h < 4 {
        return;
    }
    c.round_frame(x, y, w - 1, h - 1, 3, INK);
    c.vline(x + w - 1, y + 2, h - 3, INK);
    c.hline(x + 2, y + h - 1, w - 3, INK);
}

fn icon(c: &mut Canvas, name: &str, x: i32, y: i32, frame_ms: Option<f64>, invert: bool) -> i32 {
    let Some(i) = flipctl_pixels::icon(name) else { return 0 };
    let f = frame_ms.map(|ms| i.frame_at(ms)).unwrap_or(0);
    i.draw(f, |px, py, v| c.set(x + px, y + py, if invert { 255 - v } else { v }));
    i.w
}

fn draw_item(c: &mut Canvas, fonts: &Fonts, kind: &ItemKind, r: Rect, st: State, pressed_key: bool) {
    let (x, y, w, h) = ri(&r);
    let pad = 3;
    match kind {
        ItemKind::StatusBar { status } => status_bar(c, fonts, (x, y, w, h), status, st.now),
        ItemKind::TitleBar { title, icon: ic } => {
            c.fill(x, y, w, h, LIGHT);
            let f = fonts.bold;
            let mut tx = x + 4;
            if let Some(name) = ic {
                if let Some(i) = flipctl_pixels::icon(name) {
                    icon(c, name, x + 3, y + (h - i.h) / 2, None, false);
                    tx = x + 3 + i.w + 3;
                }
            }
            c.text(f, &f.fit(title, x + w - tx - 2), tx, mid_y(y, h, f), INK);
        }
        ItemKind::Softkey { label, enabled, edge, role, .. } => {
            let Some(l) = label else { return };
            // A tab rounded on the inside, running off the screen edge.
            let ext = 5;
            let (bx, by, bw, bh) = match edge {
                Edge::Bottom => (x, y, w, h + ext),
                Edge::Top => (x, y - ext, w, h + ext),
                Edge::Left => (x - ext, y, w + ext, h),
                Edge::Right => (x, y, w + ext, h),
            };
            let pressed = pressed_key && *enabled;
            c.round_fill(bx, by, bw, bh, 3, if pressed { INK } else { PAPER });
            c.round_frame(bx, by, bw, bh, 3, if *enabled { INK } else { SOFT });
            let f = if matches!(edge, Edge::Left | Edge::Right) || h < 12 { fonts.small } else { fonts.normal };
            let fg = if pressed {
                PAPER
            } else if *enabled && *role != SoftkeyRole::Power {
                INK
            } else {
                MID
            };
            let t = f.fit(l, w - 4);
            let tw = f.width(&t);
            c.text(f, &t, x + (w - tw) / 2, mid_y(y, h, f), fg);
        }
        ItemKind::Panel { border } => {
            if *border {
                c.round_frame(x, y, w, h, 3, SOFT);
            }
        }
        ItemKind::Text { lines, size, tone, align } => {
            let f = match tone {
                Tone::Accent | Tone::Danger if *size == TextSize::Small => fonts.small_bold,
                Tone::Accent | Tone::Danger => fonts.bold,
                _ => fonts.get(*size),
            };
            let lh = f.line;
            let v = if *tone == Tone::Dim { MID } else { INK };
            for (i, l) in lines.iter().enumerate() {
                let tw = f.width(l);
                let tx = match align {
                    TextAlign::Start => x,
                    TextAlign::Center => x + (w - tw) / 2,
                    TextAlign::End => x + w - tw,
                };
                let ty = y + i as i32 * lh;
                c.text(f, l, tx, ty, v);
                if *tone == Tone::Danger {
                    c.hline(tx, ty + f.ascent + 1, tw.min(w), INK);
                }
            }
        }
        ItemKind::Button { label, primary, enabled } => {
            let f = if st.focused { fonts.bold } else { fonts.normal };
            let (fill, fg) = match (st.pressed, *primary, *enabled) {
                (true, ..) => (INK, PAPER),
                (_, _, false) => (PAPER, SOFT),
                (_, true, _) => (INK, PAPER),
                _ => (LIGHT, INK),
            };
            c.round_fill(x, y, w - 2, h - 2, 3, fill);
            if !*enabled {
                c.round_frame(x, y, w - 2, h - 2, 3, SOFT);
            }
            let t = f.fit(label, w - 2 * pad);
            let tw = f.width(&t);
            c.text(f, &t, x + (w - 2 - tw) / 2, mid_y(y, h - 2, f), fg);
        }
        ItemKind::Row { label, detail, icon: ic, actionable, toggle } => {
            if st.pressed {
                c.round_fill(x, y, w, h, 3, INK);
            } else {
                c.hline(x + pad, y + h - 1, w - 2 * pad, RULE);
            }
            let fg = if st.pressed { PAPER } else { INK };
            let f = if st.focused { fonts.bold } else { fonts.normal };
            let mut lx = x + pad + 1;
            if let Some(name) = ic {
                if let Some(i) = flipctl_pixels::icon(name) {
                    let play = (st.focused && i.animated()).then_some(st.focus_ms);
                    icon(c, name, x + pad, y + (h - i.h) / 2, play, st.pressed);
                    lx = x + pad + i.w + 4;
                }
            }
            let mut right = x + w - pad - 1;
            if let Some(on) = toggle {
                right = switch(c, right, y, h - 1, *on, st.pressed) - 5;
            } else if *actionable && ic.is_none() {
                let (ax, cy) = (right - 3, y + h / 2);
                c.line(ax, cy - 3, ax + 3, cy, if st.pressed { PAPER } else { MID });
                c.line(ax + 3, cy, ax, cy + 3, if st.pressed { PAPER } else { MID });
                right -= 7;
            }
            if let Some(det) = detail {
                let df = fonts.small;
                let t = df.fit(det, (w / 2).max(10));
                let dw = df.width(&t);
                c.text(df, &t, right - dw, mid_y(y, h, df), if st.pressed { PAPER } else { MID });
                right -= dw + 5;
            }
            c.text(f, &f.fit(label, right - lx), lx, mid_y(y, h, f), fg);
        }
        ItemKind::Field { label, value, field } => {
            let f = if st.focused { fonts.bold } else { fonts.normal };
            if st.pressed {
                c.round_fill(x, y, w, h, 3, INK);
            }
            let fg = if st.pressed { PAPER } else { INK };
            let lw = fonts.bold.width(label);
            let px = (x + lw + 10).max(x + w * 2 / 5).min(x + w - 30);
            let (pw, ph) = (x + w - 3 - px, h - 4);
            let py = y + 1;
            match field {
                FieldKind::Toggle => {
                    switch(c, x + w - 4, y, h - 2, value == "On", st.pressed);
                }
                _ => {
                    c.round_fill(px, py, pw, ph, 3, if st.pressed { MID } else { LIGHT });
                    let adjustable = matches!(field, FieldKind::Number { .. } | FieldKind::Select { .. });
                    let inner = if adjustable && st.focused { 14 } else { 6 };
                    let vf = fonts.normal;
                    let t = vf.fit(value, pw - 2 * inner);
                    let vw = vf.width(&t);
                    let vx = if matches!(field, FieldKind::Text) { px + 5 } else { px + (pw - vw) / 2 };
                    c.text(vf, &t, vx, mid_y(py, ph, vf), fg);
                    if adjustable && st.focused {
                        let cy = py + ph / 2;
                        c.line(px + 7, cy - 2, px + 5, cy, fg);
                        c.line(px + 5, cy, px + 7, cy + 2, fg);
                        c.line(px + pw - 8, cy - 2, px + pw - 6, cy, fg);
                        c.line(px + pw - 6, cy, px + pw - 8, cy + 2, fg);
                    }
                }
            }
            c.text(f, &f.fit(label, px - x - 6), x + pad + 1, mid_y(y, h - 2, f), fg);
        }
        ItemKind::TableRow { header, cells } => {
            let f = if *header { fonts.small } else { fonts.normal };
            for (cr, t) in cells {
                let (cx, _, cw, _) = ri(cr);
                c.text(f, &f.fit(t, cw - 3), cx + 1, mid_y(y, h, f), if *header { MID } else { INK });
            }
            c.hline(x, y + h - 1, w, if *header { SOFT } else { RULE });
        }
        ItemKind::Progress { label, value } => {
            let (bx, by, bw, bh) = (x, y + 1, w, (h - 2).max(4));
            c.round_fill(bx, by, bw, bh, 3, LIGHT);
            let split = match value {
                Some(v) => {
                    let fw = (bw as f64 * v.clamp(0.0, 1.0)).round() as i32;
                    if fw > 0 {
                        c.round_fill(bx, by, fw.max(6), bh, 3, INK);
                    }
                    bx + fw
                }
                None => {
                    // A block sliding back and forth.
                    let seg = (bw / 4).max(8);
                    let span = (bw - seg).max(1) as f64;
                    let t = (st.now / 1400.0).fract();
                    let pos = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
                    // Eased at both ends, so it turns around softly at each edge.
                    let sx = bx + (span * ease_in_out(pos)) as i32;
                    c.round_fill(sx, by, seg, bh, 3, INK);
                    i32::MIN
                }
            };
            if let Some(l) = label {
                let f = if bh >= 12 { fonts.normal } else { fonts.small };
                let t = f.fit(l, bw - 6);
                let tw = f.width(&t);
                let (tx, ty) = (bx + (bw - tw) / 2, mid_y(by, bh, f));
                // Paper over the filled part, ink over the track.
                f.draw(&t, tx, ty, |px, py| c.set(px, py, if px < split { PAPER } else { INK }));
            }
        }
        ItemKind::Gauge { label, value, min, max, text: t } => {
            let f = fonts.normal;
            c.text(f, &f.fit(label, w / 2), x, y, INK);
            let tw = fonts.bold.width(t);
            c.text(fonts.bold, t, x + w - tw, y, INK);
            let top = y + f.line;
            let bh = (h - (top - y) - 1).max(3);
            c.round_fill(x, top, w, bh, 3, LIGHT);
            if value.is_finite() && max > min {
                let frac = ((value - min) / (max - min)).clamp(0.0, 1.0);
                let fw = (w as f64 * frac).round() as i32;
                if fw > 0 {
                    c.round_fill(x, top, fw.max(6), bh, 3, INK);
                }
            }
        }
        ItemKind::Chart { label, values, kind, min, max } => {
            let mut top = y;
            if let Some(l) = label {
                c.text(fonts.small, l, x, y, MID);
                top += fonts.small.line;
            }
            let ch = (y + h - top - 1).max(2);
            c.hline(x, y + h - 1, w, SOFT);
            if values.is_empty() || max <= min {
                return;
            }
            let n = values.len();
            let span = max - min;
            let py = |v: f64| top + ch - 1 - (((v - min) / span).clamp(0.0, 1.0) * (ch - 1) as f64) as i32;
            match kind {
                ChartKind::Bar => {
                    // Bars stay slim and grow in from the right, like a history.
                    let bw = (w / n as i32).clamp(1, 8);
                    let x0 = x + w - bw * n as i32;
                    for (i, v) in values.iter().enumerate() {
                        let bx = x0 + i as i32 * bw;
                        let t = py(*v);
                        c.fill(bx, t, (bw - 1).max(1), y + h - 1 - t, INK);
                    }
                }
                ChartKind::Line => {
                    let step = if n > 1 { (w - 1) as f64 / (n - 1) as f64 } else { 0.0 };
                    let pts: Vec<(i32, i32)> = values.iter().enumerate().map(|(i, v)| (x + (i as f64 * step).round() as i32, py(*v))).collect();
                    // A light area under the line, then the line.
                    for win in pts.windows(2) {
                        let ((x0, y0), (x1, y1)) = (win[0], win[1]);
                        for px in x0..=x1 {
                            let t = if x1 > x0 { (px - x0) as f64 / (x1 - x0) as f64 } else { 0.0 };
                            let ly = (y0 as f64 + (y1 - y0) as f64 * t).round() as i32;
                            c.vline(px, ly + 1, y + h - 2 - ly, LIGHT);
                        }
                    }
                    for win in pts.windows(2) {
                        c.line(win[0].0, win[0].1, win[1].0, win[1].1, INK);
                    }
                    if let Some(&(lx, ly)) = pts.last() {
                        c.fill(lx - 1, ly - 1, 3, 3, INK);
                    }
                }
            }
        }
        ItemKind::Pixels { rows, pixel } | ItemKind::Surface { rows, pixel, .. } => {
            let (sx, sy) = (pixel.x.max(1.0) as i32, pixel.y.max(1.0) as i32);
            for (j, row) in rows.iter().enumerate() {
                for (i, ch) in row.chars().enumerate() {
                    let v = match ch {
                        '#' => INK,
                        '+' => MID,
                        _ => continue,
                    };
                    c.fill(x + i as i32 * sx, y + j as i32 * sy, sx, sy, v);
                }
            }
            if matches!(kind, ItemKind::Surface { .. }) {
                c.round_frame(x - 1, y - 1, w + 2, h + 2, 2, if st.focused { INK } else { SOFT });
            }
        }
        ItemKind::Divider => c.hline(x, y + h / 2, w, SOFT),
        ItemKind::Scrollbar { offset, visible, total } => {
            let cx = x + w - 2;
            for py in (y..y + h).step_by(2) {
                c.set(cx, py, INK);
            }
            let th = ((h as f32) * visible / total).max(6.0) as i32;
            let ty = y + ((h - th) as f32 * offset / (total - visible).max(1.0)) as i32;
            c.round_fill(cx - 1, ty, 3, th, 1, INK);
        }
    }
}

fn status_bar(c: &mut Canvas, fonts: &Fonts, (x, y, w, h): R, s: &SystemStatus, now: f64) {
    c.fill(x, y, w, h, INK);
    let f = fonts.small;
    let ty = y + (h - f.ascent) / 2;
    let mut lx = x + 3;
    if !s.time.is_empty() {
        c.text(f, &s.time, lx, ty, PAPER);
        lx += f.width(&s.time) + 6;
    }
    if s.wifi {
        lx += icon(c, "wifi-small", lx, y + (h - 5) / 2, None, true) + 4;
    }
    if s.busy {
        icon(c, "spinner", lx, y + (h - 7) / 2, Some(now), true);
    }
    if let Some(b) = s.battery {
        // Body, nub and charge.
        let (bw, bh) = (15, 7);
        let bx = x + w - 3 - bw - 2;
        let by = y + (h - bh) / 2;
        c.round_frame(bx, by, bw, bh, 1, PAPER);
        c.fill(bx + bw, by + 2, 2, bh - 4, PAPER);
        let fw = ((bw - 4) as f32 * b.min(100) as f32 / 100.0).round() as i32;
        c.fill(bx + 2, by + 2, fw, bh - 4, PAPER);
        let t = format!("{b}%");
        let tw = f.width(&t);
        c.text(f, &t, bx - 4 - tw, ty, PAPER);
    }
}

/// A message box near the bottom, over everything.
fn toast(c: &mut Canvas, fonts: &Fonts, text: &str) {
    let f = fonts.normal;
    let (sw, sh) = (c.w, c.h);
    let t = f.fit(text, sw - 24);
    let tw = f.width(&t);
    let (bw, bh) = (tw + 16, f.line + 8);
    let (bx, by) = ((sw - bw) / 2, sh - bh - 20);
    c.round_fill(bx, by, bw + 2, bh + 2, 4, INK);
    c.round_fill(bx, by, bw, bh, 4, PAPER);
    c.round_frame(bx, by, bw, bh, 4, INK);
    c.text(f, &t, bx + 8, mid_y(by, bh, f), INK);
}

/// Ease-out cubic.
/// An on/off switch ending at `right`, centered in a band of height `h`.
/// Returns its left edge.
fn switch(c: &mut Canvas, right: i32, y: i32, h: i32, on: bool, pressed: bool) -> i32 {
    let (tw, th) = (21, 11);
    let (tx, ty) = (right - tw, y + (h - th) / 2);
    let track = match (on, pressed) {
        (true, true) => MID,
        (true, false) => INK,
        (false, _) => LIGHT,
    };
    c.round_fill(tx, ty, tw, th, 3, track);
    let kx = if on { tx + tw - 10 } else { tx + 1 };
    c.round_fill(kx, ty + 1, 9, th - 2, 2, PAPER);
    if !on {
        c.round_frame(kx, ty + 1, 9, th - 2, 2, MID);
    }
    tx
}

pub fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Cubic ease-in-out: slow at both ends, for motion that turns around.
pub fn ease_in_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

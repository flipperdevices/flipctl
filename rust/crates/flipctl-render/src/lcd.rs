//! The LCD painter: draws a frame into a grayscale framebuffer with the
//! bitmap fonts a 256x144 panel actually uses. Levels go from ink (0) to
//! backlight (255) and are quantized to the profile's depth; [`to_rgba`]
//! tints them orange like the device's backlight.

use embedded_graphics::mono_font::{iso_8859_1::*, MonoFont, MonoTextStyle};
use embedded_graphics::pixelcolor::{Gray8, GrayColor};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{Line, PrimitiveStyle, Rectangle, RoundedRectangle};
use embedded_graphics::text::{Baseline, Text};
use flipctl_contract::layout::{FieldKind, Frame, ItemKind, Rect};
use flipctl_contract::profile::{Depth, Edge, Glyph, Profile};
use flipctl_contract::{ChartKind, TextAlign, TextSize, Tone};

const INK: u8 = 0;
const PAPER: u8 = 255;
const MID: u8 = 120;
const SOFT: u8 = 190;

/// A grayscale framebuffer, row-major, one byte per pixel.
pub struct Lcd {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl OriginDimensions for Lcd {
    fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }
}

impl DrawTarget for Lcd {
    type Color = Gray8;
    type Error = core::convert::Infallible;
    fn draw_iter<I: IntoIterator<Item = Pixel<Gray8>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, c) in pixels {
            if p.x >= 0 && p.y >= 0 && (p.x as u32) < self.width && (p.y as u32) < self.height {
                self.pixels[p.y as usize * self.width as usize + p.x as usize] = c.luma();
            }
        }
        Ok(())
    }
}

/// Paints `frame` for `profile`.
pub fn paint(frame: &Frame, profile: &Profile) -> Lcd {
    let (w, h) = (frame.width as u32, frame.height as u32);
    let mut lcd = Lcd { width: w, height: h, pixels: vec![PAPER; (w * h) as usize] };
    let fonts = Fonts::for_profile(profile);
    let radius = profile.metrics.radius as u32;
    let body = rect(&frame.body);
    for it in &frame.items {
        let r = it.rect;
        if it.in_body {
            let mut clip = lcd.clipped(&body);
            draw_item(&mut clip, &fonts, &it.kind, r, it.focused, radius);
        } else {
            draw_item(&mut lcd, &fonts, &it.kind, r, it.focused, radius);
        }
    }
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
    small: &'static MonoFont<'static>,
    normal: &'static MonoFont<'static>,
    large: &'static MonoFont<'static>,
}

impl Fonts {
    fn for_profile(p: &Profile) -> Self {
        Self { small: font_for(p.font.small), normal: font_for(p.font.normal), large: font_for(p.font.large) }
    }
    fn get(&self, s: TextSize) -> &'static MonoFont<'static> {
        match s {
            TextSize::Small => self.small,
            TextSize::Normal => self.normal,
            TextSize::Large => self.large,
        }
    }
}

/// The bitmap font matching a profile's glyph metrics.
pub fn font_for(g: Glyph) -> &'static MonoFont<'static> {
    const ALL: [(u32, u32, &MonoFont); 13] = [
        (4, 6, &FONT_4X6),
        (5, 7, &FONT_5X7),
        (5, 8, &FONT_5X8),
        (6, 9, &FONT_6X9),
        (6, 10, &FONT_6X10),
        (6, 12, &FONT_6X12),
        (6, 13, &FONT_6X13),
        (7, 13, &FONT_7X13),
        (7, 14, &FONT_7X14),
        (8, 13, &FONT_8X13),
        (9, 15, &FONT_9X15),
        (9, 18, &FONT_9X18),
        (10, 20, &FONT_10X20),
    ];
    let (w, h) = (g.w.round() as i32, g.h.round() as i32);
    ALL.iter().min_by_key(|(fw, fh, _)| (*fw as i32 - w).abs() * 4 + (*fh as i32 - h).abs()).unwrap().2
}

fn rect(r: &Rect) -> Rectangle {
    Rectangle::new(Point::new(r.x.round() as i32, r.y.round() as i32), Size::new(r.w.round().max(0.0) as u32, r.h.round().max(0.0) as u32))
}

fn fill<D: DrawTarget<Color = Gray8>>(d: &mut D, r: Rectangle, v: u8) {
    let _ = r.into_styled(PrimitiveStyle::with_fill(Gray8::new(v))).draw(d);
}

fn outline<D: DrawTarget<Color = Gray8>>(d: &mut D, r: Rectangle, v: u8, width: u32, radius: u32) {
    let st = PrimitiveStyle::with_stroke(Gray8::new(v), width);
    if radius > 0 {
        let _ = RoundedRectangle::with_equal_corners(r, Size::new(radius, radius)).into_styled(st).draw(d);
    } else {
        let _ = r.into_styled(st).draw(d);
    }
}

fn line<D: DrawTarget<Color = Gray8>>(d: &mut D, x0: i32, y0: i32, x1: i32, y1: i32, v: u8) {
    let _ = Line::new(Point::new(x0, y0), Point::new(x1, y1)).into_styled(PrimitiveStyle::with_stroke(Gray8::new(v), 1)).draw(d);
}

/// Draws `s` clipped to `max_w` pixels.
fn text<D: DrawTarget<Color = Gray8>>(d: &mut D, f: &MonoFont, s: &str, x: i32, y: i32, max_w: i32, v: u8) {
    let cw = f.character_size.width as i32 + f.character_spacing as i32;
    let cols = (max_w / cw.max(1)).max(0) as usize;
    let s: String = if s.chars().count() > cols && cols > 1 {
        s.chars().take(cols - 1).chain(std::iter::once('~')).collect()
    } else {
        s.chars().take(cols).collect()
    };
    let _ = Text::with_baseline(&s, Point::new(x, y), MonoTextStyle::new(f, Gray8::new(v)), Baseline::Top).draw(d);
}

fn text_w(f: &MonoFont, s: &str) -> i32 {
    s.chars().count() as i32 * (f.character_size.width + f.character_spacing) as i32
}

fn centered_y(r: &Rectangle, f: &MonoFont) -> i32 {
    r.top_left.y + (r.size.height as i32 - f.character_size.height as i32) / 2
}

fn draw_item<D: DrawTarget<Color = Gray8>>(d: &mut D, fonts: &Fonts, kind: &ItemKind, r: Rect, focused: bool, radius: u32) {
    let rr = rect(&r);
    let (x, y, w, h) = (rr.top_left.x, rr.top_left.y, rr.size.width as i32, rr.size.height as i32);
    let pad = 3;
    match kind {
        ItemKind::TitleBar { title } => {
            fill(d, rr, INK);
            let f = fonts.normal;
            text(d, f, title, x + pad, centered_y(&rr, f), w - 2 * pad, PAPER);
        }
        ItemKind::Softkey { label, enabled, edge, .. } => {
            let f = fonts.small;
            match edge {
                Edge::Bottom => line(d, x, y, x + w, y, INK),
                Edge::Top => line(d, x, y + h - 1, x + w, y + h - 1, INK),
                Edge::Left => line(d, x + w - 1, y, x + w - 1, y + h, INK),
                Edge::Right => line(d, x, y, x, y + h, INK),
            }
            // Separators between neighbouring keys.
            match edge {
                Edge::Bottom | Edge::Top => line(d, x, y, x, y + h, SOFT),
                Edge::Left | Edge::Right => line(d, x, y, x + w, y, SOFT),
            }
            if let Some(l) = label {
                let tw = text_w(f, l).min(w - 2);
                let v = if *enabled { INK } else { MID };
                text(d, f, l, x + (w - tw) / 2, centered_y(&rr, f), w - 2, v);
            }
        }
        ItemKind::Panel { border } => {
            if *border {
                outline(d, rr, INK, 1, radius);
            }
        }
        ItemKind::Text { lines, size, tone, align } => {
            let f = fonts.get(*size);
            let lh = f.character_size.height as i32;
            let v = match tone {
                Tone::Dim => MID,
                _ => INK,
            };
            if *tone == Tone::Accent {
                fill(d, rr, INK);
            }
            let v = if *tone == Tone::Accent { PAPER } else { v };
            for (i, l) in lines.iter().enumerate() {
                let tw = text_w(f, l);
                let tx = match align {
                    TextAlign::Start => x,
                    TextAlign::Center => x + (w - tw) / 2,
                    TextAlign::End => x + w - tw,
                };
                text(d, f, l, tx, y + i as i32 * lh, w, v);
                if *tone == Tone::Danger {
                    line(d, tx, y + (i as i32 + 1) * lh - 1, tx + tw.min(w), y + (i as i32 + 1) * lh - 1, INK);
                }
            }
        }
        ItemKind::Button { label, primary, enabled } => {
            let f = fonts.normal;
            let fg = if focused {
                fill(d, rr, INK);
                PAPER
            } else {
                outline(d, rr, if *enabled { INK } else { MID }, if *primary { 2 } else { 1 }, radius);
                if *enabled { INK } else { MID }
            };
            let tw = text_w(f, label).min(w - 2 * pad);
            text(d, f, label, x + (w - tw) / 2, centered_y(&rr, f), w - 2 * pad, fg);
        }
        ItemKind::Row { label, detail, actionable } => {
            let f = fonts.normal;
            let fg = if focused {
                fill(d, rr, INK);
                PAPER
            } else {
                INK
            };
            let mut right = w - pad;
            if *actionable {
                let ax = x + w - pad - 3;
                let cy = y + h / 2;
                line(d, ax, cy - 2, ax + 2, cy, fg);
                line(d, ax + 2, cy, ax, cy + 2, fg);
                right -= 6;
            }
            if let Some(det) = detail {
                let df = fonts.small;
                let dw = text_w(df, det);
                text(d, df, det, x + right - dw, centered_y(&rr, df), dw, if focused { PAPER } else { MID });
                right -= dw + 4;
            }
            text(d, f, label, x + pad, centered_y(&rr, f), right - pad, fg);
        }
        ItemKind::Field { label, value, field } => {
            let f = fonts.normal;
            let fg = if focused {
                fill(d, rr, INK);
                PAPER
            } else {
                line(d, x, y + h - 1, x + w, y + h - 1, SOFT);
                INK
            };
            let shown = match field {
                FieldKind::Number { .. } | FieldKind::Select { .. } if focused => format!("<{value}>"),
                FieldKind::Toggle => if value == "On" { "[x]".into() } else { "[ ]".into() },
                _ => value.clone(),
            };
            let vw = text_w(f, &shown).min(w / 2);
            text(d, f, &shown, x + w - pad - vw, centered_y(&rr, f), vw, fg);
            text(d, f, label, x + pad, centered_y(&rr, f), w - vw - 3 * pad, fg);
        }
        ItemKind::TableRow { header, cells } => {
            let f = if *header { fonts.small } else { fonts.normal };
            for (c, t) in cells {
                let cr = rect(c);
                text(d, f, t, cr.top_left.x + 1, centered_y(&rr, f), cr.size.width as i32 - 2, if *header { MID } else { INK });
            }
            if *header {
                line(d, x, y + h - 1, x + w, y + h - 1, INK);
            }
        }
        ItemKind::Progress { label, value } => {
            let bar = Rectangle::new(Point::new(x, y + 1), Size::new(w as u32, (h - 2).max(1) as u32));
            outline(d, bar, INK, 1, radius.min(2));
            match value {
                Some(v) => {
                    let fw = ((w - 4) as f64 * v.clamp(0.0, 1.0)) as u32;
                    fill(d, Rectangle::new(Point::new(x + 2, y + 3), Size::new(fw, (h - 6).max(1) as u32)), INK);
                }
                None => {
                    for i in (0..w).step_by(4) {
                        line(d, x + i, y + h - 3, x + i + (h - 4), y + 2, MID);
                    }
                }
            }
            if let Some(l) = label {
                let f = fonts.small;
                let tw = text_w(f, l);
                fill(d, Rectangle::new(Point::new(x + 3, centered_y(&rr, f) - 1), Size::new(tw as u32 + 2, f.character_size.height + 2)), PAPER);
                text(d, f, l, x + 4, centered_y(&rr, f), w, INK);
            }
        }
        ItemKind::Gauge { label, value, min, max, text: t } => {
            let f = fonts.normal;
            text(d, f, label, x, y, w, INK);
            let tw = text_w(f, t);
            text(d, f, t, x + w - tw, y, tw, INK);
            let top = y + f.character_size.height as i32 + 1;
            let bh = (h - (top - y)).max(3);
            let bar = Rectangle::new(Point::new(x, top), Size::new(w as u32, bh as u32 - 1));
            outline(d, bar, INK, 1, radius.min(2));
            if value.is_finite() && max > min {
                let frac = ((value - min) / (max - min)).clamp(0.0, 1.0);
                let fw = ((w - 4) as f64 * frac) as i32;
                // Segmented fill reads well on small panels.
                let mut sx = 2;
                while sx < fw {
                    fill(d, Rectangle::new(Point::new(x + sx, top + 2), Size::new(3.min((fw - sx) as u32), (bh - 5).max(1) as u32)), INK);
                    sx += 4;
                }
            }
        }
        ItemKind::Chart { label, values, kind, min, max } => {
            let mut top = y;
            if let Some(l) = label {
                text(d, fonts.small, l, x, y, w, MID);
                top += fonts.small.character_size.height as i32;
            }
            let ch = (y + h - top - 1).max(2);
            line(d, x, y + h - 1, x + w, y + h - 1, INK);
            if values.is_empty() || max <= min {
                return;
            }
            let n = values.len();
            let span = max - min;
            let py = |v: f64| top + ch - 1 - (((v - min) / span).clamp(0.0, 1.0) * (ch - 1) as f64) as i32;
            match kind {
                ChartKind::Bar => {
                    let bw = (w / n as i32).max(1);
                    for (i, v) in values.iter().enumerate() {
                        let bx = x + i as i32 * bw;
                        let t = py(*v);
                        fill(d, Rectangle::new(Point::new(bx, t), Size::new((bw - 1).max(1) as u32, (y + h - 1 - t).max(0) as u32)), INK);
                    }
                }
                ChartKind::Line => {
                    let step = if n > 1 { (w - 1) as f64 / (n - 1) as f64 } else { 0.0 };
                    let mut prev: Option<(i32, i32)> = None;
                    for (i, v) in values.iter().enumerate() {
                        let p = (x + (i as f64 * step) as i32, py(*v));
                        if let Some(q) = prev {
                            line(d, q.0, q.1, p.0, p.1, INK);
                        }
                        prev = Some(p);
                    }
                }
            }
        }
        ItemKind::Pixels { rows, pixel } | ItemKind::Surface { rows, pixel, .. } => {
            let (sx, sy) = (pixel.x.max(1.0) as i32, pixel.y.max(1.0) as i32);
            for (j, row) in rows.iter().enumerate() {
                for (i, c) in row.chars().enumerate() {
                    let v = match c {
                        '#' => INK,
                        '+' => MID,
                        _ => continue,
                    };
                    fill(d, Rectangle::new(Point::new(x + i as i32 * sx, y + j as i32 * sy), Size::new(sx as u32, sy as u32)), v);
                }
            }
            if matches!(kind, ItemKind::Surface { .. }) {
                outline(d, rr.offset(1), if focused { INK } else { SOFT }, 1, 0);
            }
        }
        ItemKind::Divider => line(d, x, y + h / 2, x + w, y + h / 2, MID),
        ItemKind::Scrollbar { offset, visible, total } => {
            let th = ((h as f32) * visible / total).max(4.0) as i32;
            let ty = y + ((h - th) as f32 * offset / (total - visible).max(1.0)) as i32;
            line(d, x + w / 2, y, x + w / 2, y + h, SOFT);
            fill(d, Rectangle::new(Point::new(x, ty), Size::new(w as u32, th as u32)), INK);
        }
    }
}

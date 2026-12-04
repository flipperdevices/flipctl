//! The web painter: absolutely positioned HTML for a frame. Placement comes
//! from the layout; the look (rounded corners, shadows, hover) comes from
//! the page's CSS (`.fc-*` classes), so the web keeps the device's layout
//! and palette while looking native.

use flipctl_contract::layout::{FieldKind, Frame, ItemKind, Rect};
use flipctl_contract::profile::Edge;
use flipctl_contract::{ChartKind, SoftkeyRole, TextAlign, TextSize, Tone};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn pos(r: &Rect) -> String {
    format!("left:{}px;top:{}px;width:{}px;height:{}px", r.x, r.y, r.w, r.h)
}

fn role_name(r: SoftkeyRole) -> &'static str {
    match r {
        SoftkeyRole::Escape => "escape",
        SoftkeyRole::View => "view",
        SoftkeyRole::Power => "power",
        SoftkeyRole::Edit => "edit",
        SoftkeyRole::Run => "run",
    }
}

pub fn paint(frame: &Frame) -> String {
    let mut out = format!("<div class=\"fc-screen\" style=\"width:{}px;height:{}px\">", frame.width, frame.height);
    let b = frame.body;
    out.push_str(&format!("<div class=\"fc-body\" style=\"{}\">", pos(&b)));
    for it in frame.items.iter().filter(|i| i.in_body) {
        let r = Rect::new(it.rect.x - b.x, it.rect.y - b.y, it.rect.w, it.rect.h);
        out.push_str(&item(&it.kind, &r, it.focused, it.focus));
    }
    out.push_str("</div>");
    for it in frame.items.iter().filter(|i| !i.in_body) {
        out.push_str(&item(&it.kind, &it.rect, it.focused, it.focus));
    }
    out.push_str("</div>");
    out
}

fn item(kind: &ItemKind, r: &Rect, focused: bool, focus: Option<usize>) -> String {
    let f = if focused { " fc-focused" } else { "" };
    let data = focus.map(|i| format!(" data-focus=\"{i}\"")).unwrap_or_default();
    let p = pos(r);
    match kind {
        ItemKind::StatusBar { .. } => String::new(),
        ItemKind::TitleBar { title, icon } => format!("<div class=\"fc-title\" style=\"{p}\">{}<span>{}</span></div>", icon.as_deref().map(svg_icon).unwrap_or_default(), esc(title)),
        ItemKind::Softkey { role, label, enabled, edge, .. } => {
            // The slot is the key's exact place; the pill inside is styling.
            let edge = match edge {
                Edge::Top => "top",
                Edge::Bottom => "bottom",
                Edge::Left => "left",
                Edge::Right => "right",
            };
            let inner = match label {
                None => "<span class=\"fc-key fc-key-empty\"></span>".to_string(),
                Some(l) => format!(
                    "<button class=\"fc-key{}\" data-key=\"{}\"{}>{}</button>",
                    if *enabled { "" } else { " fc-disabled" },
                    role_name(*role),
                    if *enabled { "" } else { " disabled" },
                    esc(l)
                ),
            };
            format!("<div class=\"fc-key-slot fc-edge-{edge}\" style=\"{p}\">{inner}</div>")
        }
        ItemKind::Panel { border } => format!("<div class=\"fc-panel{}\" style=\"{p}\"></div>", if *border { " fc-border" } else { "" }),
        ItemKind::Text { lines, size, tone, align } => {
            let sz = match size {
                TextSize::Small => "fc-small",
                TextSize::Normal => "fc-normal",
                TextSize::Large => "fc-large",
            };
            let tn = match tone {
                Tone::Normal => "",
                Tone::Dim => " fc-dim",
                Tone::Accent => " fc-accent",
                Tone::Danger => " fc-danger",
            };
            let al = match align {
                TextAlign::Start => "left",
                TextAlign::Center => "center",
                TextAlign::End => "right",
            };
            let body: Vec<String> = lines.iter().map(|l| esc(l)).collect();
            format!("<div class=\"fc-text {sz}{tn}\" style=\"{p};text-align:{al}\">{}</div>", body.join("<br>"))
        }
        ItemKind::Button { label, primary, enabled } => format!(
            "<button class=\"fc-btn{}{}{f}\" style=\"{p}\"{data}{}>{}</button>",
            if *primary { " fc-primary" } else { "" },
            if *enabled { "" } else { " fc-disabled" },
            if *enabled { "" } else { " disabled" },
            esc(label)
        ),
        ItemKind::Row { label, detail, icon, actionable, toggle } => format!(
            "<div class=\"fc-row{}{f}\" style=\"{p}\"{data}>{}<span class=\"fc-row-label\">{}</span>{}{}</div>",
            if *actionable { " fc-actionable" } else { "" },
            icon.as_deref().map(svg_icon).unwrap_or_default(),
            esc(label),
            detail.as_ref().map(|d| format!("<span class=\"fc-row-detail\">{}</span>", esc(d))).unwrap_or_default(),
            match toggle {
                Some(on) => format!("<span class=\"fc-switch{}\"></span>", if *on { " fc-on" } else { "" }),
                None if *actionable => "<span class=\"fc-chevron\">›</span>".to_string(),
                None => String::new(),
            }
        ),
        ItemKind::Field { label, value, field } => {
            let (cls, shown) = match field {
                FieldKind::Toggle => ("fc-toggle", format!("<span class=\"fc-switch{}\"></span>", if value == "On" { " fc-on" } else { "" })),
                FieldKind::Number { .. } => ("fc-number", format!("<span class=\"fc-step\" data-step=\"-1\">−</span><span class=\"fc-value\">{}</span><span class=\"fc-step\" data-step=\"1\">+</span>", esc(value))),
                FieldKind::Select { .. } => ("fc-select", format!("<span class=\"fc-step\" data-step=\"-1\">‹</span><span class=\"fc-value\">{}</span><span class=\"fc-step\" data-step=\"1\">›</span>", esc(value))),
                FieldKind::Text => ("fc-input", format!("<span class=\"fc-value\">{}</span>", esc(value))),
            };
            format!("<div class=\"fc-field {cls}{f}\" style=\"{p}\"{data}><span class=\"fc-field-label\">{}</span><span class=\"fc-field-value\">{shown}</span></div>", esc(label))
        }
        ItemKind::TableRow { header, cells } => {
            // Text is centered in the row layout gave it, so the rule sits under it.
            let mut s = format!("<div class=\"fc-tr{}\" style=\"{p};line-height:{}px\">", if *header { " fc-th" } else { "" }, r.h - 1.0);
            for (c, t) in cells {
                s.push_str(&format!("<span style=\"left:{}px;width:{}px\">{}</span>", c.x - r.x, c.w, esc(t)));
            }
            s + "</div>"
        }
        ItemKind::Progress { label, value } => format!(
            "<div class=\"fc-progress{}\" style=\"{p}\"><div class=\"fc-fill\" style=\"width:{}%\"></div><span>{}</span></div>",
            if value.is_none() { " fc-indeterminate" } else { "" },
            value.map(|v| (v.clamp(0.0, 1.0) * 100.0) as i32).unwrap_or(40),
            esc(label.as_deref().unwrap_or(""))
        ),
        ItemKind::Gauge { label, value, min, max, text } => {
            let frac = if value.is_finite() && max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 };
            format!(
                "<div class=\"fc-gauge\" style=\"{p}\"><div class=\"fc-gauge-head\"><span>{}</span><b>{}</b></div><div class=\"fc-gauge-bar\"><div style=\"width:{:.1}%\"></div></div></div>",
                esc(label),
                esc(text),
                frac * 100.0
            )
        }
        ItemKind::Chart { label, values, kind, min, max } => {
            let (w, h) = (r.w.max(1.0), r.h.max(1.0));
            let lh = if label.is_some() { 16.0 } else { 0.0 };
            let ch = (h - lh).max(1.0);
            let span = (max - min).max(1e-9);
            let n = values.len().max(1);
            let y = |v: f64| lh as f64 + (ch as f64 - 2.0) * (1.0 - ((v - min) / span).clamp(0.0, 1.0)) + 1.0;
            let mut svg = format!("<svg class=\"fc-chart\" style=\"{p}\" viewBox=\"0 0 {w} {h}\">");
            if let Some(l) = label {
                svg.push_str(&format!("<text x=\"0\" y=\"12\">{}</text>", esc(l)));
            }
            match kind {
                ChartKind::Line if !values.is_empty() => {
                    let step = if n > 1 { w as f64 / (n - 1) as f64 } else { 0.0 };
                    let pts: Vec<String> = values.iter().enumerate().map(|(i, v)| format!("{:.1},{:.1}", i as f64 * step, y(*v))).collect();
                    svg.push_str(&format!("<polyline points=\"{}\"/>", pts.join(" ")));
                }
                ChartKind::Bar => {
                    let bw = w as f64 / n as f64;
                    for (i, v) in values.iter().enumerate() {
                        let top = y(*v);
                        svg.push_str(&format!("<rect x=\"{:.1}\" y=\"{top:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"2\"/>", i as f64 * bw + 1.0, (bw - 2.0).max(1.0), (h as f64 - top).max(0.0)));
                    }
                }
                _ => {}
            }
            svg + "</svg>"
        }
        ItemKind::Pixels { rows, pixel } | ItemKind::Surface { rows, pixel, .. } => {
            let mut svg = format!(
                "<svg class=\"fc-pixels{}{f}\" style=\"{p}\"{data} viewBox=\"0 0 {} {}\" shape-rendering=\"crispEdges\">",
                if matches!(kind, ItemKind::Surface { .. }) { " fc-surface" } else { "" },
                r.w,
                r.h
            );
            for (j, row) in rows.iter().enumerate() {
                for (i, c) in row.chars().enumerate() {
                    let cls = match c {
                        '#' => "on",
                        '+' => "half",
                        _ => continue,
                    };
                    svg.push_str(&format!("<rect class=\"{cls}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/>", i as f32 * pixel.x, j as f32 * pixel.y, pixel.x, pixel.y));
                }
            }
            svg + "</svg>"
        }
        ItemKind::Divider => format!("<div class=\"fc-divider\" style=\"{p}\"></div>"),
        ItemKind::Scrollbar { offset, visible, total } => {
            let th = (r.h * visible / total).max(12.0);
            let ty = (r.h - th) * offset / (total - visible).max(1.0);
            format!("<div class=\"fc-scrollbar\" style=\"{p}\"><div style=\"top:{ty}px;height:{th}px\"></div></div>")
        }
    }
}

/// An icon as a crisp inline SVG in `currentColor`.
fn svg_icon(name: &str) -> String {
    let Some(i) = flipctl_pixels::icon(name) else { return String::new() };
    let mut rects = String::new();
    i.draw(0, |x, y, v| {
        if v < 250 {
            rects.push_str(&format!("<rect x=\"{x}\" y=\"{y}\" width=\"1\" height=\"1\" opacity=\"{:.2}\"/>", 1.0 - v as f32 / 255.0));
        }
    });
    format!("<svg class=\"fc-icon\" viewBox=\"0 0 {} {}\" shape-rendering=\"crispEdges\" fill=\"currentColor\" aria-hidden=\"true\">{rects}</svg>", i.w, i.h)
}

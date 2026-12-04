//! The layout middleware: a resolved [`Screen`] plus a device [`Profile`]
//! become a [`Frame`] that any painter can draw.
//!
//! - The **frame** (title bar, soft keys) is placed by the profile, so main
//!   interactions sit in the same place on every screen of a device; on
//!   Flipper One each soft key label sits above its hardware key.
//! - The **body** is a flexbox tree laid out with taffy, measured with the
//!   profile's font metrics, then clipped and scrolled to keep focus visible.
//!
//! Focus, scroll and field editing are local UI state ([`UiState`]): each
//! frontend keeps its own, and none of it needs a round trip.

use std::collections::HashMap;

use flipctl_contract::layout::{FieldKind, Focusable, Frame, Item, ItemKind, Rect, Target};
use flipctl_contract::profile::{Edge, KeySpec, Profile, Unit};
use flipctl_contract::{
    Action, Align, Direction, Justify, Key, Length, Node, Screen, SoftkeyRole, TextAlign, TextSize, Tone,
};
use taffy::prelude::*;

/// Per-frontend interaction state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiState {
    /// Key of the focused element (see [`Focusable::key`]).
    pub focus: Option<String>,
    /// Vertical scroll of the body, in screen units.
    pub scroll: f32,
}

/// Lays out `screen` for `profile`, updating `ui` (focus falls back to the
/// first focusable; scroll is clamped and follows focus).
pub fn layout(screen: &Screen, profile: &Profile, ui: &mut UiState) -> Frame {
    let p = profile;
    let (w, h) = (p.screen.width, p.screen.height);
    let mut items = Vec::new();
    let quiet = p.frame.quiet_keys;
    let label_of = |role: SoftkeyRole| -> (Option<String>, bool) {
        match role {
            SoftkeyRole::Power if quiet => (None, false),
            SoftkeyRole::Power => (Some("Power".into()), false),
            SoftkeyRole::Escape if screen.softkeys.escape.is_none() => (if quiet { None } else { Some("Back".into()) }, true),
            r => match screen.softkeys.get(r) {
                Some(k) => (Some(k.label.clone()), !k.disabled),
                None => (None, false),
            },
        }
    };
    // Bands: each edge is as thick as its thickest key; the title band is
    // at least the title height.
    let default_depth = p.font.small.h + if p.screen.unit == Unit::Px { 4.0 } else { 0.0 };
    let mut band = [0.0_f32; 4]; // top, bottom, left, right
    let edge_ix = |e: Edge| match e {
        Edge::Top => 0,
        Edge::Bottom => 1,
        Edge::Left => 2,
        Edge::Right => 3,
    };
    let mut keys: Vec<(KeySpec, Option<String>, bool)> = p
        .frame
        .keys
        .iter()
        .filter_map(|k| {
            let (label, enabled) = label_of(k.role);
            if (k.collapse || quiet) && (label.is_none() || k.role == SoftkeyRole::Power) {
                return None;
            }
            Some((k.clone(), label, enabled))
        })
        .collect();
    // Collapsed keys free their slots; the remaining collapsible keys on that
    // edge slide toward its end, keeping their order.
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        let mut slots: Vec<(f32, f32)> = p.frame.keys.iter().filter(|k| k.edge == edge && k.collapse).map(|k| (k.offset, k.length)).collect();
        slots.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut shown: Vec<&mut KeySpec> = keys.iter_mut().map(|k| &mut k.0).filter(|k| k.edge == edge && k.collapse).collect();
        shown.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        let skip = slots.len() - shown.len();
        for (k, slot) in shown.into_iter().zip(&slots[skip..]) {
            (k.offset, k.length) = *slot;
        }
    }
    for (k, _, _) in &keys {
        let d = k.depth.unwrap_or(default_depth);
        band[edge_ix(k.edge)] = band[edge_ix(k.edge)].max(d);
    }
    // The status bar sits above everything else unless the screen asks
    // for the whole display.
    let y0 = match (&p.frame.status, screen.fullscreen) {
        (Some(st), false) => {
            items.push(item(Rect::new(0.0, 0.0, w, st.height), ItemKind::StatusBar { status: screen.system.clone().unwrap_or_default() }));
            st.height
        }
        _ => 0.0,
    };
    let has_title = p.frame.title.is_some() && (screen.title.is_some() || band[0] > 0.0);
    if let Some(t) = &p.frame.title {
        if has_title {
            band[0] = band[0].max(t.height);
        }
    }
    let [top, bot_band, left, right] = band;
    let bottom = h - bot_band;
    if has_title {
        // The title stops where the first top-edge key starts.
        // Side bands only cut into the title if their keys reach up into it.
        let reaches = |e: Edge| keys.iter().any(|(k, ..)| k.edge == e && k.offset < top);
        let (l0, r0) = (if reaches(Edge::Left) { left } else { 0.0 }, if reaches(Edge::Right) { w - right } else { w });
        let end = keys.iter().filter(|(k, ..)| k.edge == Edge::Top).map(|(k, ..)| k.offset).fold(r0, f32::min);
        let icon = screen.icon.clone().filter(|_| p.metrics.icon > 0.0);
        items.push(item(Rect::new(l0, y0, (end - l0).max(0.0), top), ItemKind::TitleBar { title: screen.title.clone().unwrap_or_default(), icon }));
    }
    for (k, label, enabled) in &keys {
        let d = band[edge_ix(k.edge)];
        let rect = match k.edge {
            Edge::Top => Rect::new(k.offset, y0, k.length, d),
            Edge::Bottom => Rect::new(k.offset, h - d, k.length, d),
            Edge::Left => Rect::new(0.0, k.offset, d, k.length),
            Edge::Right => Rect::new(w - d, k.offset, d, k.length),
        };
        items.push(item(rect, ItemKind::Softkey { role: k.role, label: label.clone(), enabled: *enabled, edge: k.edge, hint: k.hint.clone() }));
    }
    let inset = p.frame.inset;
    let body = Rect::new(left + inset, y0 + top + inset, (w - left - right - 2.0 * inset).max(0.0), (bottom - y0 - top - 2.0 * inset).max(0.0));

    // A body that overflows gives up a gutter for its scrollbar.
    let gutter = if p.screen.unit == Unit::Cell { 1.0 } else { (p.spacing.x * 2.0).max(4.0) };
    let (mut b, mut abs, mut content_h) = flow(p, &screen.body, body.w, body.h);
    if content_h > body.h + 0.5 {
        (b, abs, content_h) = flow(p, &screen.body, (body.w - gutter).max(0.0), body.h);
    }

    // Focus order is document order.
    let mut focus_order: Vec<Focusable> = Vec::new();
    for e in &b.emits {
        if let Some(t) = e.target() {
            let r = abs[&e.node];
            focus_order.push(Focusable { key: e.key.clone(), rect: Rect::new(body.x + r.x, body.y + r.y, r.w, r.h), target: t });
        }
    }
    let focused = match &ui.focus {
        Some(k) => focus_order.iter().position(|f| &f.key == k).or(if focus_order.is_empty() { None } else { Some(0) }),
        None => (!focus_order.is_empty()).then_some(0),
    };
    ui.focus = focused.map(|i| focus_order[i].key.clone());

    // Scroll: keep the focused element visible, then clamp.
    let max_scroll = (content_h - body.h).max(0.0);
    if let Some(i) = focused {
        let r = focus_order[i].rect;
        let (top_y, bot_y) = (r.y - body.y, r.bottom() - body.y);
        if top_y < ui.scroll {
            ui.scroll = top_y;
        } else if bot_y > ui.scroll + body.h {
            ui.scroll = bot_y - body.h;
        }
    }
    ui.scroll = ui.scroll.clamp(0.0, max_scroll);
    if p.screen.unit == Unit::Cell {
        ui.scroll = ui.scroll.round();
    }
    for f in &mut focus_order {
        f.rect.y -= ui.scroll;
    }

    for e in &b.emits {
        let r = abs[&e.node];
        let rect = Rect::new(body.x + r.x, body.y + r.y - ui.scroll, r.w, r.h);
        // Keep a body's height of overscan so painters can animate scrolling.
        let overscan = Rect::new(body.x, body.y - body.h, body.w, body.h * 3.0);
        if !rect.intersects(&overscan) && rect.h > 0.0 {
            continue;
        }
        let is_focused = focused.is_some_and(|i| focus_order[i].key == e.key);
        let kind = e.to_kind(p, &rect);
        let focus = e.target().and_then(|_| focus_order.iter().position(|f| f.key == e.key));
        items.push(Item { rect, focused: is_focused, in_body: true, focus, kind });
    }
    if max_scroll > 0.0 {
        let sw = gutter;
        items.push(item(
            Rect::new(w - sw, body.y, sw, body.h),
            ItemKind::Scrollbar { offset: ui.scroll, visible: body.h, total: content_h },
        ));
    }
    Frame { profile: p.id.clone(), width: w, height: h, body, items, focus_order, focused }
}

/// Lays out the body tree at `width`; returns the builder, absolute rects
/// and the content height.
fn flow<'a>(p: &'a Profile, node: &Node, width: f32, min_h: f32) -> (Builder<'a>, HashMap<NodeId, Rect>, f32) {
    let mut b = Builder { p, tree: TaffyTree::new(), emits: Vec::new() };
    let root_child = b.build(node, "b");
    let root = b
        .tree
        .new_with_children(
            Style {
                flex_direction: FlexDirection::Column,
                size: Size { width: length(width), height: auto() },
                min_size: Size { width: auto(), height: length(min_h) },
                ..Default::default()
            },
            &[root_child],
        )
        .unwrap();
    // The single child should fill the body when it is shorter than it.
    let mut st = b.tree.style(root_child).unwrap().clone();
    if st.flex_grow == 0.0 {
        st.flex_grow = 1.0;
        b.tree.set_style(root_child, st).unwrap();
    }
    let p2 = p.clone();
    b.tree
        .compute_layout_with_measure(root, Size { width: AvailableSpace::Definite(width), height: AvailableSpace::MaxContent }, |input, _id, ctx, _style| {
            let size = match ctx {
                Some(c) => measure(&p2, c, input.known_dimensions, input.available_space),
                None => Size::ZERO,
            };
            taffy::LayoutOutput::from_outer_size(size)
        })
        .unwrap();
    let mut abs = HashMap::new();
    absolute(&b.tree, root, 0.0, 0.0, &mut abs);
    let content_h = b.tree.layout(root).unwrap().size.height;
    (b, abs, content_h)
}

/// What a key press means on a laid-out frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Nav {
    None,
    /// Focus or scroll changed; redraw.
    Moved,
    Activate(Target),
    /// Step a number or select field.
    Adjust { id: String, delta: i32 },
    /// A key for the focused surface.
    Surface { id: String, key: Key },
    Back,
}

/// Applies a D-pad key to local UI state.
pub fn navigate(frame: &Frame, ui: &mut UiState, key: Key) -> Nav {
    let cur = frame.focused.map(|i| &frame.focus_order[i]);
    if let Some(Focusable { target: Target::Surface { id }, .. }) = cur {
        if key != Key::Back {
            return Nav::Surface { id: id.clone(), key };
        }
    }
    let line = scroll_step(frame, key == Key::Down);
    match key {
        Key::Back => Nav::Back,
        Key::Ok => cur.map(|f| Nav::Activate(f.target.clone())).unwrap_or(Nav::None),
        Key::Up | Key::Down => {
            let n = frame.focus_order.len();
            if n == 0 {
                ui.scroll += if key == Key::Up { -line } else { line };
                return Nav::Moved;
            }
            let i = frame.focused.unwrap_or(0);
            let j = if key == Key::Up { i.saturating_sub(1) } else { (i + 1).min(n - 1) };
            if j == i {
                // At either end: scroll the rest of the body into view.
                ui.scroll += if key == Key::Up { -line } else { line };
            }
            ui.focus = Some(frame.focus_order[j].key.clone());
            Nav::Moved
        }
        Key::Left | Key::Right => {
            let delta = if key == Key::Left { -1 } else { 1 };
            if let Some(f) = cur {
                if let Target::Field { id, field: FieldKind::Number { .. } | FieldKind::Select { .. } | FieldKind::Toggle } = &f.target {
                    return Nav::Adjust { id: id.clone(), delta };
                }
                // Spatial: the nearest focusable on the same band in that direction.
                let c = center(&f.rect);
                let best = frame
                    .focus_order
                    .iter()
                    .filter(|o| o.key != f.key)
                    .filter(|o| (center(&o.rect).0 - c.0) * delta as f32 > 0.5)
                    .filter(|o| o.rect.y < f.rect.bottom() && f.rect.y < o.rect.bottom())
                    .min_by(|a, b| (center(&a.rect).0 - c.0).abs().total_cmp(&(center(&b.rect).0 - c.0).abs()));
                if let Some(o) = best {
                    ui.focus = Some(o.key.clone());
                    return Nav::Moved;
                }
            }
            Nav::None
        }
    }
}

/// How far Up or Down scrolls when focus cannot move: to the next item edge
/// out of view, so read-only lists move one row per press. Edges closer than
/// half the smallest item are skipped (a row cut off by a pixel would
/// otherwise take a whole press), and tall items move at most most of a page.
fn scroll_step(frame: &Frame, down: bool) -> f32 {
    let b = &frame.body;
    let page = (b.h * 0.8).max(1.0);
    let items: Vec<_> = frame.items.iter().filter(|i| i.in_body && !matches!(i.kind, ItemKind::Panel { .. } | ItemKind::Scrollbar { .. })).collect();
    let min_h = items.iter().map(|i| i.rect.h).filter(|h| *h > 0.0).fold(f32::INFINITY, f32::min);
    let near = if min_h.is_finite() { min_h * 0.5 } else { 0.5 };
    let mut gaps: Vec<f32> = items.iter().map(|i| if down { i.rect.bottom() - b.bottom() } else { b.y - i.rect.y }).filter(|d| *d > 0.5).collect();
    gaps.sort_by(f32::total_cmp);
    match gaps.iter().find(|d| **d >= near).or(gaps.last()) {
        Some(d) => d.min(page),
        None => 8.0_f32.min(b.h / 4.0).max(1.0),
    }
}

/// What a pointer press at (x, y) hits.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Focusable(usize),
    Softkey(SoftkeyRole),
}

pub fn hit_test(frame: &Frame, x: f32, y: f32) -> Option<Hit> {
    for it in &frame.items {
        if let ItemKind::Softkey { role, enabled: true, .. } = it.kind {
            if it.rect.contains(x, y) {
                return Some(Hit::Softkey(role));
            }
        }
    }
    if !frame.body.contains(x, y) {
        return None;
    }
    frame.focus_order.iter().position(|f| f.rect.contains(x, y)).map(Hit::Focusable)
}

/// The action bound to a soft key on this screen (Escape defaults to Back).
pub fn softkey_action(screen: &Screen, role: SoftkeyRole) -> Option<Action> {
    match (role, screen.softkeys.get(role)) {
        (_, Some(k)) if !k.disabled => Some(k.action.clone()),
        (SoftkeyRole::Escape, None) => Some(Action::Back),
        _ => None,
    }
}

/// Greedy word wrap to `cols` characters; long words are broken.
pub fn wrap(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let mut word = word.to_string();
            loop {
                let lc = line.chars().count();
                let wc = word.chars().count();
                if lc == 0 && wc > cols {
                    let head: String = word.chars().take(cols).collect();
                    out.push(head);
                    word = word.chars().skip(cols).collect();
                    continue;
                }
                if lc == 0 {
                    line = word;
                } else if lc + 1 + wc <= cols {
                    line.push(' ');
                    line.push_str(&word);
                } else {
                    out.push(std::mem::take(&mut line));
                    continue;
                }
                break;
            }
        }
        out.push(line);
    }
    out
}

fn center(r: &Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

fn item(rect: Rect, kind: ItemKind) -> Item {
    Item { rect, focused: false, in_body: false, focus: None, kind }
}

fn absolute(t: &TaffyTree<Ctx>, n: NodeId, ox: f32, oy: f32, out: &mut HashMap<NodeId, Rect>) {
    let l = t.layout(n).unwrap();
    let (x, y) = (ox + l.location.x, oy + l.location.y);
    out.insert(n, Rect::new(x, y, l.size.width, l.size.height));
    for c in t.children(n).unwrap() {
        absolute(t, c, x, y, out);
    }
}

/// How a leaf measures itself.
#[derive(Clone, Debug)]
enum Ctx {
    Text { text: String, size: TextSize },
    /// Fixed height; minimum width from a label.
    Line { min_chars: usize, extra_w: f32, h: f32 },
    Fixed { w: f32, h: f32 },
}

fn glyph(p: &Profile, s: TextSize) -> &flipctl_contract::profile::Glyph {
    match s {
        TextSize::Small => &p.font.small,
        TextSize::Normal => &p.font.normal,
        TextSize::Large => &p.font.large,
    }
}

/// Width of `s` in screen units: exact for bitmap faces, by character count
/// for monospace profiles.
pub fn text_w(p: &Profile, size: TextSize, s: &str) -> f32 {
    let g = glyph(p, size);
    match g.face.as_deref().and_then(flipctl_pixels::face) {
        Some(f) => f.width(s) as f32,
        None => s.chars().count() as f32 * g.w,
    }
}

/// Wraps `text` to `max_w` screen units with the profile's font.
pub fn wrap_text(p: &Profile, size: TextSize, text: &str, max_w: f32) -> Vec<String> {
    let g = glyph(p, size);
    match g.face.as_deref().and_then(flipctl_pixels::face) {
        Some(f) => wrap_by(text, max_w as i32, |s| f.width(s)),
        None => wrap(text, (max_w / g.w).floor().max(1.0) as usize),
    }
}

/// Greedy word wrap by measured width; words wider than a line are broken.
pub fn wrap_by(text: &str, max_w: i32, width: impl Fn(&str) -> i32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if width(&candidate) <= max_w {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            // Break a word that does not fit on its own.
            let mut part = String::new();
            for c in word.chars() {
                part.push(c);
                if width(&part) > max_w && part.chars().count() > 1 {
                    part.pop();
                    out.push(std::mem::replace(&mut part, c.to_string()));
                }
            }
            line = part;
        }
        out.push(line);
    }
    out
}

fn measure(p: &Profile, c: &Ctx, known: Size<Option<f32>>, avail: Size<AvailableSpace>) -> Size<f32> {
    match c {
        Ctx::Text { text, size } => {
            let g = glyph(p, *size);
            let full = text.split('\n').map(|l| text_w(p, *size, l)).fold(0.0, f32::max);
            let longest = text.split_whitespace().map(|w| text_w(p, *size, w)).fold(0.0, f32::max);
            let width = known.width.unwrap_or(match avail.width {
                AvailableSpace::Definite(w) => full.min(w),
                AvailableSpace::MinContent => longest,
                AvailableSpace::MaxContent => full,
            });
            let lines = wrap_text(p, *size, text, width).len().max(1) as f32;
            Size { width, height: known.height.unwrap_or(lines * g.h) }
        }
        Ctx::Line { min_chars, extra_w, h } => {
            let min_w = *min_chars as f32 * p.font.normal.w + extra_w;
            let width = known.width.unwrap_or(match avail.width {
                AvailableSpace::Definite(w) => w.max(min_w.min(w)),
                _ => min_w,
            });
            Size { width, height: known.height.unwrap_or(*h) }
        }
        Ctx::Fixed { w, h } => Size { width: known.width.unwrap_or(*w), height: known.height.unwrap_or(*h) },
    }
}

/// One body element to paint, recorded in document order.
struct Emit {
    node: NodeId,
    key: String,
    what: What,
}

enum What {
    Panel { border: bool },
    Text { text: String, size: TextSize, tone: Tone, align: TextAlign },
    Button { label: String, primary: bool, enabled: bool, action: Action },
    Row { label: String, detail: Option<String>, icon: Option<String>, action: Option<Action>, toggle: Option<bool> },
    Field { label: String, value: String, id: String, field: FieldKind },
    TableRow { header: bool, cells: Vec<(f32, String)> },
    Progress { label: Option<String>, value: Option<f64> },
    Gauge { label: String, value: f64, min: f64, max: f64, text: String },
    Chart { label: Option<String>, values: Vec<f64>, kind: flipctl_contract::ChartKind, min: f64, max: f64 },
    Pixels { rows: Vec<String> },
    Divider,
    Surface { id: String, rows: Vec<String> },
}

impl Emit {
    fn target(&self) -> Option<Target> {
        match &self.what {
            What::Button { enabled: true, action, .. } => Some(Target::Action(action.clone())),
            What::Row { action: Some(a), .. } => Some(Target::Action(a.clone())),
            What::Field { id, field, .. } => Some(Target::Field { id: id.clone(), field: field.clone() }),
            What::Surface { id, .. } => Some(Target::Surface { id: id.clone() }),
            _ => None,
        }
    }

    fn to_kind(&self, p: &Profile, rect: &Rect) -> ItemKind {
        let width = rect.w;
        match &self.what {
            What::Panel { border } => ItemKind::Panel { border: *border },
            What::Text { text, size, tone, align } => ItemKind::Text { lines: wrap_text(p, *size, text, width), size: *size, tone: *tone, align: *align },
            What::Button { label, primary, enabled, .. } => ItemKind::Button { label: label.clone(), primary: *primary, enabled: *enabled },
            What::Row { label, detail, icon, action, toggle } => ItemKind::Row { label: label.clone(), detail: detail.clone(), icon: icon.clone(), actionable: action.is_some(), toggle: *toggle },
            What::Field { label, value, field, .. } => ItemKind::Field { label: label.clone(), value: value.clone(), field: field.clone() },
            What::TableRow { header, cells } => ItemKind::TableRow { header: *header, cells: table_cells(rect, cells) },
            What::Progress { label, value } => ItemKind::Progress { label: label.clone(), value: *value },
            What::Gauge { label, value, min, max, text } => ItemKind::Gauge { label: label.clone(), value: *value, min: *min, max: *max, text: text.clone() },
            What::Chart { label, values, kind, min, max } => ItemKind::Chart { label: label.clone(), values: values.clone(), kind: *kind, min: *min, max: *max },
            What::Pixels { rows } => ItemKind::Pixels { rows: rows.clone(), pixel: p.metrics.pixel },
            What::Divider => ItemKind::Divider,
            What::Surface { id, rows } => ItemKind::Surface { id: id.clone(), rows: rows.clone(), pixel: p.metrics.pixel },
        }
    }
}

struct Builder<'a> {
    p: &'a Profile,
    tree: TaffyTree<Ctx>,
    emits: Vec<Emit>,
}

impl Builder<'_> {
    fn ux(&self, u: f32) -> f32 {
        self.round(u * self.p.spacing.x)
    }
    fn uy(&self, u: f32) -> f32 {
        self.round(u * self.p.spacing.y)
    }
    fn round(&self, v: f32) -> f32 {
        if self.p.screen.unit == Unit::Cell {
            v.round()
        } else {
            v
        }
    }
    fn dim(&self, l: &Option<Length>, horizontal: bool) -> Dimension {
        match l {
            None => auto(),
            Some(Length::Units(u)) => length(if horizontal { self.ux(*u) } else { self.uy(*u) }),
            Some(Length::Percent(s)) => percent(s.trim_end_matches('%').parse::<f32>().unwrap_or(100.0) / 100.0),
        }
    }

    fn base_style(&self, n: &Node) -> Style {
        let s = n.style();
        let pad = s.padding.unwrap_or(0) as f32;
        let border = if s.border { 1.0 } else { 0.0 };
        let (px, py) = (self.ux(pad) + border, self.uy(pad) + border);
        Style {
            flex_grow: s.grow.unwrap_or(if matches!(n, Node::Spacer(_)) { 1.0 } else { 0.0 }),
            flex_shrink: if matches!(n, Node::Text(_) | Node::Stack(_)) { 1.0 } else { 0.0 },
            size: Size { width: self.dim(&s.width, true), height: self.dim(&s.height, false) },
            padding: taffy::Rect { left: length(px), right: length(px), top: length(py), bottom: length(py) },
            ..Default::default()
        }
    }

    fn leaf(&mut self, mut style: Style, ctx: Ctx, key: String, what: What) -> NodeId {
        // A one-line control never shrinks below its text: rows wrap instead.
        if let Ctx::Line { min_chars, extra_w, .. } = &ctx {
            let min_w = *min_chars as f32 * self.p.font.normal.w + extra_w;
            if min_w > 0.0 && style.min_size.width.is_auto() {
                style.min_size.width = length(min_w);
            }
        }
        let id = self.tree.new_leaf_with_context(style, ctx).unwrap();
        self.emits.push(Emit { node: id, key, what });
        id
    }

    fn column(&mut self, style: Style, children: &[NodeId]) -> NodeId {
        self.tree.new_with_children(Style { flex_direction: FlexDirection::Column, ..style }, children).unwrap()
    }

    fn build(&mut self, n: &Node, path: &str) -> NodeId {
        let p = self.p;
        let style = self.base_style(n);
        let ch = p.metrics.control_h;
        let pad = p.metrics.pad_x;
        match n {
            Node::Stack(s) => {
                let gap = s.gap as f32;
                let st = Style {
                    flex_direction: if s.direction == Direction::Row { FlexDirection::Row } else { FlexDirection::Column },
                    gap: Size { width: length(self.ux(gap)), height: length(self.uy(gap)) },
                    flex_wrap: if s.wrap { FlexWrap::Wrap } else { FlexWrap::NoWrap },
                    align_items: match s.align {
                        Align::Start => AlignItems::START,
                        Align::Center => AlignItems::CENTER,
                        Align::End => AlignItems::END,
                        Align::Stretch => AlignItems::STRETCH,
                    },
                    justify_content: match s.justify {
                        Justify::Start => JustifyContent::START,
                        Justify::Center => JustifyContent::CENTER,
                        Justify::End => JustifyContent::END,
                        Justify::Between => JustifyContent::SPACE_BETWEEN,
                    },
                    ..style
                };
                // Panels paint before their children.
                let at = self.emits.len();
                let kids: Vec<NodeId> = s.children.iter().enumerate().map(|(i, c)| self.build(c, &format!("{path}.{i}"))).collect();
                let id = self.tree.new_with_children(st, &kids).unwrap();
                if s.style.border {
                    self.emits.insert(at, Emit { node: id, key: path.into(), what: What::Panel { border: true } });
                }
                id
            }
            Node::Text(t) => self.leaf(style, Ctx::Text { text: t.text.clone(), size: t.size }, path.into(), What::Text { text: t.text.clone(), size: t.size, tone: t.tone, align: t.align }),
            Node::Button(b) => {
                let w = text_w(p, TextSize::Normal, &b.label) + 2.0 * pad;
                let key = path.to_string();
                self.leaf(
                    style,
                    Ctx::Fixed { w: self.round(w), h: ch },
                    key,
                    What::Button { label: b.label.clone(), primary: b.primary, enabled: !b.disabled, action: b.action.clone() },
                )
            }
            Node::List(l) => {
                let items = l.items.value().cloned().unwrap_or_default();
                if items.is_empty() {
                    let text = l.empty.clone().unwrap_or_else(|| "Nothing yet".into());
                    return self.leaf(style, Ctx::Text { text: text.clone(), size: TextSize::Normal }, path.into(), What::Text { text, size: TextSize::Normal, tone: Tone::Dim, align: TextAlign::Start });
                }
                let rows: Vec<NodeId> = items
                    .iter()
                    .enumerate()
                    .map(|(i, it)| {
                        let min = it.label.chars().count().min(12);
                        let icon = it.icon.clone().filter(|_| p.metrics.icon > 0.0);
                        let (h, extra) = match (&icon, p.screen.unit) {
                            // A terminal icon is one symbol and a space.
                            (Some(_), Unit::Cell) => (ch, p.metrics.icon + 1.0),
                            (Some(_), Unit::Px) => (ch.max(p.metrics.icon + 6.0), p.metrics.icon + 4.0),
                            (None, _) => (ch, 0.0),
                        };
                        self.leaf(
                            Style { flex_shrink: 0.0, ..Default::default() },
                            Ctx::Line { min_chars: min, extra_w: 2.0 * pad + extra, h },
                            format!("{path}#{i}"),
                            What::Row { label: it.label.clone(), detail: it.detail.clone(), icon, action: it.action.clone(), toggle: it.toggle },
                        )
                    })
                    .collect();
                self.column(style, &rows)
            }
            Node::Input(f) => {
                let field = match f.kind {
                    flipctl_contract::InputKind::Text => FieldKind::Text,
                    flipctl_contract::InputKind::Number => FieldKind::Number { min: f.min, max: f.max, step: f.step.unwrap_or(1.0) },
                };
                let v = f.value.clone().unwrap_or_default();
                self.field(style, path, &f.label, v, &f.id, field)
            }
            Node::Toggle(t) => self.field(style, path, &t.label, if t.value { "On".into() } else { "Off".into() }, &t.id, FieldKind::Toggle),
            Node::Select(s) => {
                let v = s.value.clone().or_else(|| s.options.first().cloned()).unwrap_or_default();
                self.field(style, path, &s.label, v, &s.id, FieldKind::Select { options: s.options.clone() })
            }
            Node::Table(t) => {
                let rows = t.rows.value().cloned().unwrap_or_default();
                let rh = p.font.normal.h + if p.screen.unit == Unit::Px { 2.0 } else { 0.0 };
                let weights: Vec<f32> = t.columns.iter().map(|c| c.weight.unwrap_or(1.0)).collect();
                let mut kids = vec![self.leaf(
                    Style { flex_shrink: 0.0, ..Default::default() },
                    Ctx::Line { min_chars: t.columns.len() * 3, extra_w: 0.0, h: rh },
                    format!("{path}#h"),
                    What::TableRow { header: true, cells: t.columns.iter().zip(&weights).map(|(c, w)| (*w, c.label.clone().unwrap_or_else(|| c.key.clone()))).collect() },
                )];
                if rows.is_empty() {
                    let text = t.empty.clone().unwrap_or_else(|| "No data yet".into());
                    kids.push(self.leaf(Style::default(), Ctx::Text { text: text.clone(), size: TextSize::Normal }, format!("{path}#e"), What::Text { text, size: TextSize::Normal, tone: Tone::Dim, align: TextAlign::Start }));
                }
                for (i, r) in rows.iter().enumerate() {
                    let cells = t.columns.iter().zip(&weights).map(|(c, w)| (*w, r.get(&c.key).map(cell_text).unwrap_or_default())).collect();
                    kids.push(self.leaf(Style { flex_shrink: 0.0, ..Default::default() }, Ctx::Line { min_chars: 0, extra_w: 0.0, h: rh }, format!("{path}#{i}"), What::TableRow { header: false, cells }));
                }
                self.column(style, &kids)
            }
            Node::Progress(pr) => {
                let value = pr.value.as_ref().and_then(|d| d.value().copied());
                self.leaf(style, Ctx::Line { min_chars: 6, extra_w: 0.0, h: ch }, path.into(), What::Progress { label: pr.label.clone(), value })
            }
            Node::Gauge(g) => {
                let value = g.value.value().copied().unwrap_or(f64::NAN);
                let text = if value.is_nan() { "--".to_string() } else { format!("{}{}", fmt_num(value), g.unit.as_deref().unwrap_or("")) };
                let h = p.font.normal.h + p.metrics.gauge_h;
                self.leaf(style, Ctx::Line { min_chars: g.label.chars().count() + text.chars().count() + 1, extra_w: 0.0, h }, path.into(), What::Gauge { label: g.label.clone(), value, min: g.min, max: g.max, text })
            }
            Node::Chart(c) => {
                let values = c.values.value().cloned().unwrap_or_default();
                let (lo, hi) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
                let (min, max) = (c.min.unwrap_or(if lo.is_finite() { lo } else { 0.0 }), c.max.unwrap_or(if hi.is_finite() { hi } else { 1.0 }));
                let h = p.metrics.chart_h + if c.label.is_some() { p.font.small.h } else { 0.0 };
                self.leaf(style, Ctx::Line { min_chars: 8, extra_w: 0.0, h }, path.into(), What::Chart { label: c.label.clone(), values, kind: c.kind, min, max })
            }
            Node::Pixels(px) => {
                let cols = px.rows.iter().map(|r| r.chars().count()).max().unwrap_or(0) as f32;
                let (w, h) = (cols * p.metrics.pixel.x, px.rows.len() as f32 * p.metrics.pixel.y);
                self.leaf(style, Ctx::Fixed { w: w.ceil(), h: h.ceil() }, path.into(), What::Pixels { rows: px.rows.clone() })
            }
            Node::Divider(_) => {
                let h = self.p.spacing.y.max(1.0).round();
                self.leaf(Style { flex_shrink: 0.0, ..style }, Ctx::Fixed { w: 0.0, h }, path.into(), What::Divider)
            }
            Node::Spacer(_) => self.tree.new_leaf(style).unwrap(),
            Node::Surface(s) => {
                let (w, h) = (s.width as f32 * p.metrics.pixel.x, s.height as f32 * p.metrics.pixel.y);
                let key = format!("{path}:{}", s.id);
                self.leaf(style, Ctx::Fixed { w: w.ceil(), h: h.ceil() }, key, What::Surface { id: s.id.clone(), rows: s.rows.clone() })
            }
        }
    }

    fn field(&mut self, style: Style, path: &str, label: &str, value: String, id: &str, field: FieldKind) -> NodeId {
        let min = label.chars().count() + value.chars().count().min(8) + 2;
        let key = format!("{path}:{id}");
        self.leaf(
            style,
            Ctx::Line { min_chars: min, extra_w: 2.0 * self.p.metrics.pad_x, h: self.p.metrics.control_h },
            key,
            What::Field { label: label.into(), value, id: id.into(), field },
        )
    }
}

/// Table rows are laid out with their cells: column x positions are
/// computed from weights at the row's final width.
pub fn table_cells(row: &Rect, cells: &[(f32, String)]) -> Vec<(Rect, String)> {
    let total: f32 = cells.iter().map(|c| c.0).sum::<f32>().max(0.001);
    let mut x = row.x;
    cells
        .iter()
        .map(|(w, t)| {
            let cw = (row.w * w / total).floor();
            let r = Rect::new(x, row.y, cw, row.h);
            x += cw;
            (r, t.clone())
        })
        .collect()
}

pub fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn cell_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.as_f64().map(fmt_num).unwrap_or_else(|| n.to_string()),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

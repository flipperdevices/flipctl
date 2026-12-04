//! Laid-out screens (contract B): what painters draw.
//!
//! Every element has its final rectangle in the profile's screen units, text
//! is already wrapped, and the focus order is fixed. A painter for a new
//! display only has to draw these items and report key presses.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::screen::{ChartKind, SoftkeyRole, TextAlign, TextSize, Tone};

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Frame {
    pub profile: String,
    pub width: f32,
    pub height: f32,
    /// The body's visible area; body items are clipped to it.
    pub body: Rect,
    /// Paint order.
    pub items: Vec<Item>,
    /// Focusable items in traversal order.
    pub focus_order: Vec<Focusable>,
    /// Index into `focus_order`.
    pub focused: Option<usize>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Item {
    pub rect: Rect,
    #[serde(default)]
    pub focused: bool,
    /// Items inside the scrolling body are clipped to it.
    #[serde(default)]
    pub in_body: bool,
    /// Index into [`Frame::focus_order`] if this item is focusable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<usize>,
    pub kind: ItemKind,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Focusable {
    /// Stable across re-layouts of the same screen.
    pub key: String,
    pub rect: Rect,
    pub target: Target,
}

/// What activating a focusable does.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Action(Action),
    /// Edit a field (text/number), toggle, or step a select.
    Field { id: String, field: FieldKind },
    Surface { id: String },
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Number { min: Option<f64>, max: Option<f64>, step: f64 },
    Toggle,
    Select { options: Vec<String> },
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(tag = "item", rename_all = "snake_case")]
pub enum ItemKind {
    /// The system status bar.
    StatusBar { status: crate::screen::SystemStatus },
    TitleBar { title: String, icon: Option<String> },
    Softkey { role: SoftkeyRole, label: Option<String>, enabled: bool, edge: crate::profile::Edge, hint: Option<String> },
    Panel { border: bool },
    Text { lines: Vec<String>, size: TextSize, tone: Tone, align: TextAlign },
    Button { label: String, primary: bool, enabled: bool },
    Row {
        label: String,
        detail: Option<String>,
        icon: Option<String>,
        actionable: bool,
        /// An on/off switch drawn at the end of the row.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toggle: Option<bool>,
    },
    Field { label: String, value: String, field: FieldKind },
    TableRow { header: bool, cells: Vec<(Rect, String)> },
    Progress { label: Option<String>, value: Option<f64> },
    Gauge { label: String, value: f64, min: f64, max: f64, text: String },
    Chart { label: Option<String>, values: Vec<f64>, kind: ChartKind, min: f64, max: f64 },
    Pixels { rows: Vec<String>, pixel: crate::profile::Spacing },
    Divider,
    Surface { id: String, rows: Vec<String>, pixel: crate::profile::Spacing },
    /// A scroll indicator for the body.
    Scrollbar { offset: f32, visible: f32, total: f32 },
}

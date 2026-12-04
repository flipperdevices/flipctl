//! Screens: what an app shows and what can be done on it (contract A).
//!
//! A screen is a frame (optional title bar and soft keys, placed by the
//! device profile) around a body of widgets. The body is a flexbox tree, so
//! it can be as expressive as a design needs, while the frame keeps the main
//! interaction points identical on every device.
//!
//! Screens written by apps may contain bindings (`{bind: job.records}`) and
//! `{{templates}}`. The engine resolves them, so frontends only ever receive
//! plain data.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::action::Action;

/// One screen of an app.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    /// Shown in the title bar, if the profile has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Actions bound to the device's soft keys. Escape defaults to Back.
    #[serde(default, skip_serializing_if = "Softkeys::is_empty")]
    pub softkeys: Softkeys,
    /// The main area.
    pub body: Node,
    /// A command to start when the screen opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// An icon for the title; defaults to the app's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Ask for the whole display: no status bar.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fullscreen: bool,
    /// System status for the status bar. Filled in by the engine; anything an
    /// app puts here is replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<SystemStatus>,
}

/// What the status bar shows.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct SystemStatus {
    /// Local time, `HH:MM`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub time: String,
    /// Battery charge in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub wifi: bool,
    /// A command is running in the background.
    #[serde(default, skip_serializing_if = "is_false")]
    pub busy: bool,
}

/// The app-defined soft keys. Power is reserved for the system.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Softkeys {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escape: Option<Softkey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<Softkey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<Softkey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Softkey>,
}

impl Softkeys {
    pub fn is_empty(&self) -> bool {
        self.escape.is_none() && self.view.is_none() && self.edit.is_none() && self.run.is_none()
    }
    pub fn get(&self, role: SoftkeyRole) -> Option<&Softkey> {
        match role {
            SoftkeyRole::Escape => self.escape.as_ref(),
            SoftkeyRole::View => self.view.as_ref(),
            SoftkeyRole::Edit => self.edit.as_ref(),
            SoftkeyRole::Run => self.run.as_ref(),
            SoftkeyRole::Power => None,
        }
    }
    pub fn get_mut(&mut self, role: SoftkeyRole) -> Option<&mut Softkey> {
        match role {
            SoftkeyRole::Escape => self.escape.as_mut(),
            SoftkeyRole::View => self.view.as_mut(),
            SoftkeyRole::Edit => self.edit.as_mut(),
            SoftkeyRole::Run => self.run.as_mut(),
            SoftkeyRole::Power => None,
        }
    }
}

/// The physical soft keys under the Flipper One screen, left to right.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SoftkeyRole {
    Escape,
    View,
    Power,
    Edit,
    Run,
}

impl SoftkeyRole {
    pub const ALL: [SoftkeyRole; 5] = [Self::Escape, Self::View, Self::Power, Self::Edit, Self::Run];
    pub fn name(self) -> &'static str {
        match self {
            Self::Escape => "Escape",
            Self::View => "View",
            Self::Power => "Power",
            Self::Edit => "Edit",
            Self::Run => "Run",
        }
    }
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Softkey {
    pub label: String,
    pub action: Action,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

/// A widget or a layout container.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Node {
    /// Lays out children in a row or column (flexbox).
    Stack(Stack),
    Text(Text),
    Button(Button),
    /// Selectable rows; the workhorse of small screens.
    List(List),
    Input(Input),
    Toggle(Toggle),
    Select(Select),
    Table(Table),
    Progress(Progress),
    /// A labelled bar for one value in a range, e.g. signal strength.
    Gauge(Gauge),
    /// A line or bar chart of a series.
    Chart(Chart),
    /// Pixel art: rows of '#' (on), '+' (half) and '.' (off).
    Pixels(Pixels),
    Divider(Divider),
    Spacer(Spacer),
    /// A region drawn by a plugin at its own pace, with raw input while
    /// focused (level 2: games and other rich interactions).
    Surface(Surface),
}

impl Node {
    pub fn style(&self) -> &BoxStyle {
        match self {
            Node::Stack(n) => &n.style,
            Node::Text(n) => &n.style,
            Node::Button(n) => &n.style,
            Node::List(n) => &n.style,
            Node::Input(n) => &n.style,
            Node::Toggle(n) => &n.style,
            Node::Select(n) => &n.style,
            Node::Table(n) => &n.style,
            Node::Progress(n) => &n.style,
            Node::Gauge(n) => &n.style,
            Node::Chart(n) => &n.style,
            Node::Pixels(n) => &n.style,
            Node::Divider(n) => &n.style,
            Node::Spacer(n) => &n.style,
            Node::Surface(n) => &n.style,
        }
    }

    /// Visits this node and every descendant.
    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Node)) {
        f(self);
        if let Node::Stack(s) = self {
            for c in &s.children {
                c.walk(f);
            }
        }
    }

    pub fn walk_mut(&mut self, f: &mut impl FnMut(&mut Node)) {
        f(self);
        if let Node::Stack(s) = self {
            for c in &mut s.children {
                c.walk_mut(f);
            }
        }
    }
}

/// Box properties every node accepts, in abstract spacing units that each
/// profile maps to pixels or terminal cells.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct BoxStyle {
    /// Share of free space along the parent's direction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grow: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding: Option<u16>,
    /// Draw a frame around the node.
    #[serde(default, skip_serializing_if = "is_false")]
    pub border: bool,
}

impl BoxStyle {
    pub fn is_default(&self) -> bool {
        *self == BoxStyle::default()
    }
}

/// A size in spacing units (`12`) or a share of the parent (`"50%"`).
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Length {
    Units(f32),
    Percent(#[schemars(regex(pattern = r"^[0-9]+(\.[0-9]+)?%$"))] String),
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Column,
    Row,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Start,
    Center,
    End,
    #[default]
    Stretch,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    Between,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Stack {
    #[serde(default)]
    pub direction: Direction,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gap: u16,
    /// Wrap children onto new lines when they do not fit (responsive rows).
    #[serde(default, skip_serializing_if = "is_false")]
    pub wrap: bool,
    #[serde(default)]
    pub align: Align,
    #[serde(default)]
    pub justify: Justify,
    #[serde(default)]
    pub children: Vec<Node>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextSize {
    Small,
    #[default]
    Normal,
    Large,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Normal,
    Dim,
    Accent,
    Danger,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Text {
    /// May contain `{{templates}}`.
    pub text: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub size: TextSize,
    #[serde(default, skip_serializing_if = "is_default")]
    pub tone: Tone,
    #[serde(default, skip_serializing_if = "is_default")]
    pub align: TextAlign,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Button {
    pub label: String,
    pub action: Action,
    #[serde(default, skip_serializing_if = "is_false")]
    pub primary: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct List {
    pub items: Data<Vec<ListItem>>,
    /// Shown when there are no items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct ListItem {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// An icon name; animated icons play while the row is focused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// Show an on/off switch for this row. Selecting the row runs its
    /// action; the switch shows the data, so it flips when the data does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle: Option<bool>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    #[default]
    Text,
    Number,
}

/// A text or number field. Its value lives in the app's form state under `id`.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub kind: InputKind,
    /// Initial value; the engine replaces it with the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Toggle {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub value: bool,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Select {
    pub id: String,
    pub label: String,
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

pub type Record = serde_json::Map<String, serde_json::Value>;

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Data<Vec<Record>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Relative width; columns share the table's width by these weights.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f32>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 0 to 1; absent means indeterminate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Data<f64>>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Gauge {
    pub label: String,
    pub value: Data<f64>,
    pub min: f64,
    pub max: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    #[default]
    Line,
    Bar,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub values: Data<Vec<f64>>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub kind: ChartKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Pixels {
    pub rows: Vec<String>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Divider {
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Spacer {
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

/// A plugin-drawn region. `width` and `height` are in surface pixels; the
/// plugin replaces `rows` (same encoding as `pixels`) as often as it likes
/// and receives key presses while the surface is focused.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub id: String,
    pub width: u16,
    pub height: u16,
    #[serde(default)]
    pub rows: Vec<String>,
    #[serde(default, skip_serializing_if = "BoxStyle::is_default")]
    pub style: BoxStyle,
}

/// A value given inline, or bound to app state and resolved by the engine.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Data<T> {
    Bind(Binding),
    Value(T),
}

impl<T> Data<T> {
    pub fn value(&self) -> Option<&T> {
        match self {
            Data::Value(v) => Some(v),
            Data::Bind(_) => None,
        }
    }
}

/// A path into app state plus a small, fixed set of transformations.
///
/// Paths: `form.<id>`, `job.state`, `job.records` (JSON lines a command
/// printed), `job.last` (the latest record), `job.lines`, `job.count`.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub bind: String,
    /// Take one field of each record (a series), or of a single record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Keep only records whose fields equal these values (compared as text).
    #[serde(default, rename = "where", skip_serializing_if = "BTreeMap::is_empty")]
    pub filter: BTreeMap<String, String>,
    /// Keep only the latest record per value of this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_by: Option<String>,
    /// Sort by this field (numbers numerically).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub desc: bool,
    /// Keep at most this many records (after sorting), from the end if
    /// unsorted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    /// For lists: templates over each record's fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// For lists: what selecting a row does (templates allowed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// For lists: a template giving each row's switch state; `true`, `1`,
    /// `yes` and `on` are on, anything else off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle: Option<String>,
}

pub(crate) fn is_false(b: &bool) -> bool {
    !*b
}
pub(crate) fn is_zero(n: &u16) -> bool {
    *n == 0
}
pub(crate) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

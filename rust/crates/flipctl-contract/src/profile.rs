//! Device profiles: what a display and its controls can do.
//!
//! A frontend is a profile plus a painter. The layout middleware lays out a
//! screen once per profile; painters only draw the result. Profiles are data
//! (`contracts/profiles/*.json`), so a new display needs no layout code.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::screen::SoftkeyRole;

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    pub screen: ScreenSpec,
    pub font: FontSpec,
    /// Screen units per style spacing unit, per axis. Terminals use whole
    /// cells, so their vertical spacing is coarse.
    pub spacing: Spacing,
    pub frame: FrameSpec,
    pub metrics: Metrics,
    pub input: InputSpec,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ScreenSpec {
    pub width: f32,
    pub height: f32,
    pub unit: Unit,
    pub depth: Depth,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Px,
    Cell,
}

/// Color depth. Renderers map levels onto their palette (the FlipCTL palette
/// is orange on dark).
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Depth {
    Mono,
    Gray4,
    Gray64,
    Color,
}

/// Monospace metrics for each text size, in screen units.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FontSpec {
    pub small: Glyph,
    pub normal: Glyph,
    pub large: Glyph,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Glyph {
    pub w: f32,
    pub h: f32,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Spacing {
    pub x: f32,
    pub y: f32,
}

/// The fixed parts of the screen around the body.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FrameSpec {
    /// A title band across the top; absent hides titles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<TitleSpec>,
    /// Soft key labels, each placed exactly where its physical control is.
    #[serde(default)]
    pub keys: Vec<KeySpec>,
    /// Space between the frame and the body.
    pub inset: f32,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TitleSpec {
    pub height: f32,
}

/// Where one soft key's label goes. Keys on the same edge form a band as
/// thick as its thickest key; the body gets what the bands leave.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct KeySpec {
    pub role: SoftkeyRole,
    pub edge: Edge,
    /// Distance along the edge from its start (left for top/bottom, top for
    /// left/right), in screen units.
    pub offset: f32,
    /// Extent along the edge.
    pub length: f32,
    /// Recommended thickness into the screen; defaults to one line of small
    /// text plus padding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f32>,
    /// The physical control's name, for frontends that show it ("F5").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Hide the label when the screen does not bind this key (toolbars);
    /// physical keys keep their place.
    #[serde(default)]
    pub collapse: bool,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// Intrinsic sizes of controls, in screen units.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    /// Buttons, inputs and list rows.
    pub control_h: f32,
    /// Horizontal padding inside controls.
    pub pad_x: f32,
    pub gauge_h: f32,
    pub chart_h: f32,
    /// Size of one surface or pixel-art pixel, per axis (terminals draw
    /// 2x4 braille dots per cell).
    pub pixel: Spacing,
    /// Hint for painters; layout ignores it.
    #[serde(default)]
    pub radius: f32,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InputSpec {
    pub dpad: bool,
    pub pointer: bool,
    pub keyboard: bool,
}

//! The plugin protocol (level 1): JSON-RPC 2.0, one message per line, over a
//! plugin process's stdin and stdout.
//!
//! The host calls the plugin; the plugin answers with screens and may push
//! updated screens on its own (timers, live data, surfaces). Any language
//! that can read and write lines of JSON can implement it.
//!
//! | Direction | Method | Params | Result |
//! | --- | --- | --- | --- |
//! | host → plugin | `initialize` | [`Initialize`] | [`Initialized`] |
//! | host → plugin | `render` | [`Render`] | [`Reply`] |
//! | host → plugin | `call` | [`CallParams`] | [`Reply`] |
//! | host → plugin | `input` | [`InputParams`] | [`Reply`] |
//! | plugin → host | `update` (notification) | [`Update`] | none |

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::action::Key;
use crate::screen::{Record, Screen};

pub const PROTOCOL_VERSION: &str = "flipctl-plugin/1";

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Initialize {
    pub protocol: String,
    pub app: String,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
pub struct Initialized {
    /// Advisory: how often the plugin wants `input` for focused surfaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick_ms: Option<u32>,
}

/// The app state the host shares with the plugin.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
pub struct State {
    /// Current form values by field id.
    #[serde(default)]
    pub form: BTreeMap<String, String>,
    /// The latest records of the app's last command, if any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub records: Vec<Record>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Render {
    pub screen: String,
    pub state: State,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct CallParams {
    pub method: String,
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    pub state: State,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct InputParams {
    pub surface: String,
    pub key: Key,
}

/// A plugin's answer: the screen to show now, if it changed.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
pub struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<Screen>,
    /// A short message to show briefly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toast: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Update {
    pub screen: Screen,
}

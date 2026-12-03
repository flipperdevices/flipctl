//! Actions: everything a screen lets the person do.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What pressing a button, soft key or list row does. Every action is
/// declared in the screen, so frontends, agents and reviewers can see all
/// possible interactions without running anything.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Previous screen (or the launcher).
    Back,
    /// The launcher.
    Home,
    /// Another screen of the same app, by id.
    Go(String),
    /// Another app, by id.
    Open(String),
    /// Start one of the app's declared commands with the current form.
    Run(String),
    /// Cancel the app's running command.
    Cancel,
    /// Ask the app's process (level 1) for something; it answers with a
    /// screen. Templates in params are filled from the form and, in list
    /// rows, from the row's record.
    Call(Call),
    /// Approve a registration waiting for confirmation. Only honored from
    /// the device's own input (soft key or button), never from the API.
    Confirm(String),
    /// Reject a registration waiting for confirmation.
    Reject(String),
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Call {
    Method(String),
    WithParams {
        method: String,
        #[serde(default)]
        params: BTreeMap<String, String>,
    },
}

impl Call {
    pub fn method(&self) -> &str {
        match self {
            Call::Method(m) | Call::WithParams { method: m, .. } => m,
        }
    }
    pub fn params(&self) -> BTreeMap<String, String> {
        match self {
            Call::Method(_) => BTreeMap::new(),
            Call::WithParams { params, .. } => params.clone(),
        }
    }
}

/// A key press as frontends report it: the Flipper One's D-pad, Back and
/// soft keys. Keyboards and pointers are mapped onto these.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
}

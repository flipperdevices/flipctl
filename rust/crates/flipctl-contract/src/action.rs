//! Actions: everything a screen lets the person do.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What pressing a button, soft key or list row does. Every action is
/// declared in the screen, so frontends, tools and reviewers can see all
/// possible interactions without running anything.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Previous screen (or the launcher).
    Back,
    /// The launcher.
    Home,
    /// Another screen of the same app: `{go: chart}`, or
    /// `{go: {screen: host, set: {host: "{ip}"}}}` to set form values first.
    Go(Go),
    /// Another app, by id.
    Open(String),
    /// Start one of the app's declared commands with the current form:
    /// `{run: scan}`, or `{run: {command: block, set: {domain: "{name}"}}}`
    /// to set form values first (in list rows, from the row's record).
    Run(Run),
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

/// Where `go` goes, and form values to set on the way.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Go {
    Screen(String),
    WithForm {
        screen: String,
        #[serde(default)]
        set: BTreeMap<String, String>,
    },
}

impl Go {
    pub fn screen(&self) -> &str {
        match self {
            Go::Screen(s) | Go::WithForm { screen: s, .. } => s,
        }
    }
    pub fn set(&self) -> BTreeMap<String, String> {
        match self {
            Go::Screen(_) => BTreeMap::new(),
            Go::WithForm { set, .. } => set.clone(),
        }
    }
}

/// Which command `run` starts, and form values to set first.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Run {
    Command(String),
    WithForm {
        command: String,
        #[serde(default)]
        set: BTreeMap<String, String>,
    },
}

impl Run {
    pub fn command(&self) -> &str {
        match self {
            Run::Command(c) | Run::WithForm { command: c, .. } => c,
        }
    }
    pub fn set(&self) -> BTreeMap<String, String> {
        match self {
            Run::Command(_) => BTreeMap::new(),
            Run::WithForm { set, .. } => set.clone(),
        }
    }
}

impl From<&str> for Run {
    fn from(s: &str) -> Self {
        Run::Command(s.to_string())
    }
}

impl From<&str> for Go {
    fn from(s: &str) -> Self {
        Go::Screen(s.to_string())
    }
}

//! App manifests: the unit of installation and registration.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::screen::Screen;

pub const API_VERSION: &str = "flipctl.dev/v1";

/// An app, Kubernetes-style: what it is (`metadata`) and what it does
/// (`spec`).
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AppManifest {
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    pub kind: Kind,
    pub metadata: Metadata,
    pub spec: AppSpec,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub id: AppId,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// An icon name for the launcher and title bar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Who registered the app at runtime, shown when asking for approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<Owner>,
}

/// Everything the core needs to know about an app before running any of it.
///
/// - Level 0 (declarative): `screens` plus `commands` wrapping existing
///   CLI tools. Nothing to build, and easy to generate.
/// - Level 1 (process): add a `handler`, an executable in any language that
///   speaks the plugin protocol; it answers `call` actions with screens.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct AppSpec {
    /// Host effects the app needs. Anything declared here must be confirmed
    /// on the device before a runtime registration becomes active.
    #[serde(default, skip_serializing_if = "Capabilities::is_empty")]
    pub capabilities: Capabilities,
    /// CLI tools the app wraps, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub commands: BTreeMap<String, Command>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler: Option<Handler>,
    /// Screens by id. Apps with a handler may omit screens the handler renders.
    #[serde(default)]
    pub screens: BTreeMap<String, Screen>,
    /// The first screen; defaults to `main`.
    #[serde(default = "default_entry")]
    pub entry: String,
}

fn default_entry() -> String {
    "main".into()
}

/// `[a-z0-9][a-z0-9._-]*`, at most 96 characters.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(transparent)]
pub struct AppId(#[schemars(regex(pattern = r"^[a-z0-9][a-z0-9._-]{0,95}$"))] pub String);

impl AppId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn is_valid(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 96
            && s.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
    }
}

impl std::fmt::Display for AppId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for AppId {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    #[serde(default, skip_serializing_if = "crate::screen::is_false")]
    pub network: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<String>,
    #[serde(default, skip_serializing_if = "crate::screen::is_false")]
    pub rf_transmit: bool,
}

impl Capabilities {
    pub fn is_empty(&self) -> bool {
        !self.network && self.devices.is_empty() && !self.rf_transmit
    }
    pub fn covers(&self, other: &Capabilities) -> bool {
        (!other.network || self.network)
            && (!other.rf_transmit || self.rf_transmit)
            && other.devices.iter().all(|d| self.devices.contains(d))
    }
    pub fn names(&self) -> Vec<String> {
        let mut out = vec![];
        if self.network {
            out.push("network".into());
        }
        out.extend(self.devices.iter().map(|d| format!("device {d}")));
        if self.rf_transmit {
            out.push("RF transmit".into());
        }
        out
    }
}

/// A wrapped CLI tool. Arguments are templates over the form
/// (`{{form.count}}`); there is no shell.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Command {
    /// The program to run, without a shell. Use either `exec` or `sh`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub exec: String,
    /// Arguments; `{templates}` fill whole arguments. With `sh`, these are
    /// the script's `$1`, `$2`, ...
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// A POSIX shell script (`sh -c`). Pass values through `env` or `args`
    /// and quote them (`"$HOST"`): templates are never pasted into the script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sh: Option<String>,
    /// Environment variables; values may use `{templates}`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub parse: Parse,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u32,
}

impl Command {
    /// The program and arguments to start, before templates.
    pub fn argv(&self) -> (String, Vec<String>) {
        match &self.sh {
            Some(script) => {
                let mut a = vec!["-c".to_string(), script.clone(), "sh".to_string()];
                a.extend(self.args.iter().cloned());
                ("sh".to_string(), a)
            }
            None => (self.exec.clone(), self.args.clone()),
        }
    }
}

fn default_timeout() -> u32 {
    60
}

/// How output lines become records for bindings.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Parse {
    /// One JSON object per line.
    #[default]
    Jsonl,
    /// Each line becomes `{"line": "..."}`.
    Lines,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Handler {
    pub exec: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub client: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("not valid YAML or JSON: {0}")]
    Syntax(String),
    #[error("{0}")]
    Invalid(String),
}

/// Decodes YAML or JSON into a contract type, with errors that name the
/// path of the problem (`screens.main.body.children[2].items`).
pub fn from_yaml<T: serde::de::DeserializeOwned>(src: &str) -> Result<T, ManifestError> {
    let v: serde_json::Value = serde_yaml_ng::from_str(src).map_err(|e| ManifestError::Syntax(e.to_string()))?;
    from_value(v)
}

pub fn from_value<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<T, ManifestError> {
    serde_path_to_error::deserialize(v).map_err(|e| {
        let path = e.path().to_string();
        let inner = e.into_inner().to_string();
        ManifestError::Invalid(if path == "." { inner } else { format!("{path}: {inner}") })
    })
}

impl AppManifest {
    /// Parses YAML or JSON (JSON is YAML) and checks rules the types cannot.
    pub fn parse(src: &str) -> Result<Self, ManifestError> {
        let m: AppManifest = from_yaml(src)?;
        m.validate()?;
        Ok(m)
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        let bad = |s: String| Err(ManifestError::Invalid(s));
        if self.api_version != API_VERSION {
            return bad(format!("apiVersion must be {API_VERSION}"));
        }
        if !AppId::is_valid(self.metadata.id.as_str()) {
            return bad(format!("invalid app id {:?}: use lowercase letters, digits, '.', '_' and '-'", self.metadata.id.0));
        }
        if self.spec.handler.is_none() && !self.spec.screens.contains_key(&self.spec.entry) {
            return bad(format!("entry screen {:?} is not defined (screens: {})", self.spec.entry, self.spec.screens.keys().cloned().collect::<Vec<_>>().join(", ")));
        }
        for d in &self.spec.capabilities.devices {
            if !d.starts_with("/dev/") || d.contains("..") {
                return bad(format!("invalid device capability {d:?}"));
            }
        }
        for (name, c) in &self.spec.commands {
            if c.exec.is_empty() == c.sh.is_none() {
                return bad(format!("command {name}: set exactly one of exec or sh"));
            }
            for k in c.env.keys() {
                if k.is_empty() || !k.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                    return bad(format!("command {name}: invalid env name {k:?}"));
                }
            }
            for a in std::iter::once(&c.exec).chain(&c.args).chain(c.env.values()) {
                if a.contains(['\n', '\0']) {
                    return bad(format!("command {name}: arguments cannot contain newlines"));
                }
            }
        }
        // Every action must point at something that exists.
        for (sid, screen) in &self.spec.screens {
            let mut err = None;
            let mut check = |a: &crate::Action| {
                if err.is_some() {
                    return;
                }
                match a {
                    crate::Action::Go(g) if !self.spec.screens.contains_key(g.screen()) && self.spec.handler.is_none() => {
                        err = Some(format!("screen {sid}: go to unknown screen {:?}", g.screen()))
                    }
                    crate::Action::Run(r) if !self.spec.commands.contains_key(r.command()) => {
                        err = Some(format!(
                            "screen {sid}: run unknown command {:?} (commands: {})",
                            r.command(),
                            self.spec.commands.keys().cloned().collect::<Vec<_>>().join(", ")
                        ))
                    }
                    crate::Action::Call(_) if self.spec.handler.is_none() => {
                        err = Some(format!("screen {sid}: call actions need a handler"))
                    }
                    crate::Action::Confirm(_) | crate::Action::Reject(_) => {
                        err = Some(format!("screen {sid}: confirm and reject are reserved for the system"))
                    }
                    _ => {}
                }
            };
            screen.visit_actions(&mut check);
            if let Some(c) = &screen.run {
                if !self.spec.commands.contains_key(c) {
                    err = Some(format!("screen {sid}: run unknown command {c:?}"));
                }
            }
            if let Some(e) = err {
                return bad(e);
            }
        }
        Ok(())
    }
}

impl Screen {
    /// Visits every action a screen declares.
    pub fn visit_actions(&self, f: &mut impl FnMut(&crate::Action)) {
        for role in crate::SoftkeyRole::ALL {
            if let Some(k) = self.softkeys.get(role) {
                f(&k.action);
            }
        }
        self.body.walk(&mut |n| match n {
            crate::Node::Button(b) => f(&b.action),
            crate::Node::List(l) => match &l.items {
                crate::Data::Value(items) => items.iter().filter_map(|i| i.action.as_ref()).for_each(&mut *f),
                crate::Data::Bind(b) => {
                    if let Some(a) = &b.action {
                        f(a)
                    }
                }
            },
            _ => {}
        });
    }
}

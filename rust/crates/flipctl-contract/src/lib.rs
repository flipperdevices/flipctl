//! The FlipCTL contracts.
//!
//! - **Contract A** ([`screen`], [`action`], [`app`], [`protocol`]): what apps,
//!   plugins and remote clients produce. Language-neutral; the JSON Schemas in
//!   `contracts/schemas` are generated from these types.
//! - **Contract B** ([`layout`]) plus [`profile`]: what the layout middleware
//!   produces for each display, and what painters draw.

pub mod action;
pub mod app;
pub mod layout;
pub mod profile;
pub mod protocol;
pub mod screen;

pub use action::{Action, Call, Key, Run};
pub use app::{from_value, from_yaml, AppId, AppManifest, AppSpec, Capabilities, Kind, Metadata, Command, Handler, ManifestError, Owner, Parse};
pub use layout::{FieldKind, Focusable, Frame, Item, ItemKind, Rect, Target};
pub use profile::Profile;
pub use screen::*;

/// The built-in device profiles (`contracts/profiles`).
pub mod profiles {
    use super::Profile;

    pub const FLIPPER_ONE: &str = include_str!("../../../../contracts/profiles/flipper-one.json");
    pub const TERMINAL: &str = include_str!("../../../../contracts/profiles/terminal.json");
    pub const WEB: &str = include_str!("../../../../contracts/profiles/web.json");
    pub const MONO_128X64: &str = include_str!("../../../../contracts/profiles/mono-128x64.json");
    pub const PORTRAIT_144X256: &str = include_str!("../../../../contracts/profiles/portrait-144x256.json");
    pub const COLOR_320X240: &str = include_str!("../../../../contracts/profiles/color-320x240.json");

    pub fn all() -> Vec<Profile> {
        [FLIPPER_ONE, TERMINAL, WEB, MONO_128X64, PORTRAIT_144X256, COLOR_320X240]
            .iter()
            .map(|s| serde_json::from_str(s).expect("built-in profile"))
            .collect()
    }

    pub fn get(id: &str) -> Option<Profile> {
        all().into_iter().find(|p| p.id == id)
    }
}

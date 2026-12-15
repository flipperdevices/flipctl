//! What the client remembers between runs.
//!
//! Written on every change, never only at exit: the panel closes an app by killing
//! it, so a file written in `close()` is a file a killed process never writes. The
//! path is resolved once, at startup, and carried by the app state.
//!
//! Under `$XDG_CONFIG_HOME` (else `~/.config`), never beside the image's own
//! `config.json`: `$APPDIR` is a read-only squashfs, so a file created there cannot
//! be made at all and every setting is lost silently.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The values the settings page changes. Every field is optional in the file: one
/// written by an older run simply misses a field and the default stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Settings {
    /// The port last connected, so the device screen opens on it.
    pub device: Option<String>,
}

impl Settings {
    /// Write the file. A failure is logged and otherwise ignored: refusing to
    /// remember a toggle is not worth stopping the app over.
    pub fn save(&self, path: &Option<PathBuf>) {
        let Some(path) = path else {
            return;
        };
        if let Some(dir) = path.parent() {
            if let Err(err) = std::fs::create_dir_all(dir) {
                eprintln!("[meshcore] cannot create {}: {err}", dir.display());
                return;
            }
        }
        match serde_json::to_vec_pretty(self) {
            Ok(bytes) => {
                if let Err(err) = std::fs::write(path, bytes) {
                    eprintln!("[meshcore] cannot write {}: {err}", path.display());
                }
            }
            Err(err) => eprintln!("[meshcore] cannot serialise settings: {err}"),
        }
    }
}

/// Where the settings live for this run. `MESHCORE_SETTINGS` names a file outright,
/// which is what tests and a desk run use.
pub fn path() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("MESHCORE_SETTINGS") {
        return Some(PathBuf::from(named));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("meshcore").join("settings.json"))
}

/// Read the file and say where it came from. A missing or unparseable file is not
/// an error: the image's defaults are the answer, and one line says so.
pub fn load() -> (Settings, Option<PathBuf>) {
    let path = path();
    let settings = read(path.as_deref());
    (settings, path)
}

fn read(path: Option<&std::path::Path>) -> Settings {
    path.and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| match serde_json::from_str(&text) {
            Ok(settings) => Some(settings),
            Err(err) => {
                eprintln!("[meshcore] ignoring settings: {err}");
                None
            }
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-settings");
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir.join(name)
    }

    #[test]
    fn a_missing_file_means_the_defaults() {
        let missing = scratch("never-written.json");
        let _ = std::fs::remove_file(&missing);
        // Read straight from a path of the test's own: the person's real file
        // is never consulted.
        let settings = read(Some(&missing));
        assert!(settings.device.is_none());
    }

    #[test]
    fn the_file_round_trips_and_missing_fields_keep_their_defaults() {
        let path = scratch("round-trip.json");
        let settings = Settings { device: Some("/dev/ttyACM0".into()) };
        settings.save(&Some(path.clone()));
        let text = std::fs::read_to_string(&path).expect("read back");
        let read: Settings = serde_json::from_str(&text).expect("parse");
        assert_eq!(read, settings);

        std::fs::write(&path, r#"{"device": null}"#).expect("write short file");
        let short: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(short.device.is_none());
        let _ = std::fs::remove_file(&path);
    }
}

//! An app found on disk, as the folder scan reads it, and the bytes it occupies.

use std::path::{Path, PathBuf};

/// Where the image puts the apps it ships: part of the profile root, so it updates
/// with a profile reinstall and survives a wiped home.
pub const SYSTEM: &str = "/usr/share/flipctl/apps";

/// Whether a file is one the image shipped rather than one the user added: the one
/// distinction that decides what may be deleted.
pub fn shipped(path: &Path) -> bool {
    path.starts_with(SYSTEM)
}

/// Which edge of the panel is the app's own top.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum Rotate {
    /// Landscape, like the panel and like flipctl.
    #[default]
    None,
    /// Portrait, read with the device turned so the panel's left edge is up.
    Left,
    /// Portrait the other way, the panel's right edge up.
    Right,
}

/// An app found on disk, before it runs.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AppEntry {
    /// The declared name, or the bundle's file name when it says nothing.
    pub name: String,
    /// Where the manifest and the icon are: the bundle's cache directory, which is
    /// also what names its working directory.
    pub dir: PathBuf,
    /// The file this was read from: an `.AppImage`, or a script.
    pub bundle: PathBuf,
    /// What the app is filed under: its path below the Apps folder with the
    /// separators turned into dashes and the extension dropped. Two apps of one name
    /// in two folders keep their own cache and their own working directory.
    pub key: String,
    /// The folders this app sits in under `Apps`, outermost first, empty at the
    /// top level. Apps are grouped by where they live rather than by a category in
    /// the manifest: the folder is already the answer, and two apps cannot
    /// disagree about which folder they are in.
    pub group: Vec<String>,
    /// A file in `dir`. Empty when absent.
    pub icon: String,
    /// Debian packages the app needs from the device.
    pub apt: Vec<String>,
    /// The command line inside the bundle. AppRun is what runs it; here it only has
    /// to be non-empty, which is what says the manifest describes an app.
    pub wayland: String,
    /// The size the program insists on drawing, when it is not the panel's.
    ///
    /// Doom is the case this exists for: it renders 320x200 and will not accept a
    /// smaller window, so tiling it into a 256x144 output shows a corner of the
    /// frame rather than the frame. Declaring the size lets flipctl scale the
    /// output while that app is in front, so the compositor fits the whole picture
    /// onto the panel instead.
    pub size: Option<(u32, u32)>,
    /// Whether the app is allowed to reach the sound server.
    ///
    /// Off by default, because a hosted app gets a runtime directory of its own and
    /// the sockets live in the real one: silence is what absence produces. Declaring
    /// it links PipeWire's sockets in and pins the app to the panel's own speaker, so
    /// it plays there rather than following whatever sink the desktop chose, which on
    /// this device is usually HDMI.
    ///
    /// It covers capture as well as playback: a client that can reach the socket can
    /// record, and separating the two would mean PipeWire access rules rather than
    /// anything of ours.
    pub audio: bool,
    /// Whether flipctl paints its own status bar over the app's picture.
    ///
    /// For an app that cannot draw the bar itself: it has no idea what the battery or
    /// the radios are doing, so it asks flipctl for the panel's usual top row rather
    /// than drawing a picture of one, and simply loses its top 13 pixels. An app on the
    /// framework fills the real bar in itself and leaves this off.
    pub status: bool,
    /// Whether Back sends the app straight to the background, `back_leaves = true`.
    ///
    /// Off by default: an app gets Back, goes back a step itself and asks flipctl
    /// for the background with `POST /leave` when there is none left. A program not
    /// written for the panel cannot ask, so it turns this on and flipctl keeps Back
    /// for itself, or the app would have no way out.
    pub back_leaves: bool,
    /// Which way the app's picture is turned relative to the panel.
    ///
    /// The panel is landscape and some apps are drawn portrait, to be read with the
    /// device turned. flipctl needs to know because it paints over their frames: a
    /// status bar belongs on the edge that is the app's top, not on the panel's.
    pub rotate: Rotate,
    /// Environment for the command, each entry `NAME=value`.
    pub env: Vec<String>,
    /// The runtime this app is run through, e.g. `python`. Empty for a program of
    /// its own. A launcher bundle declaring the same word in `provides` is what runs
    /// it; the launchers themselves are not written yet, so today this only names
    /// what is missing.
    pub runtime: String,
    /// The runtime this bundle provides. Only a launcher says anything here.
    pub provides: String,
    /// How a comment starts in the language this launcher runs, for a language whose
    /// scripts flipctl could not otherwise find the manifest in. Only needed for a
    /// marker outside the handful tried by default.
    pub comment: String,
    /// The release, `version = "1.2.0"`. Empty when the manifest gives none.
    pub version: String,
}

/// Whether `offered` is a later release than `installed`, compared number by
/// number so 1.10.0 is after 1.9.0. An installed copy with no version is older
/// than any version on offer, and a version that is not dotted numbers is never
/// newer.
pub fn newer(offered: &str, installed: &str) -> bool {
    let numbers = |v: &str| -> Option<Vec<u64>> { v.split('.').map(|n| n.parse().ok()).collect() };
    let Some(offered) = numbers(offered) else { return false };
    if installed.is_empty() {
        return true;
    }
    numbers(installed).is_some_and(|installed| offered > installed)
}

impl AppEntry {
    /// Whether Back goes to the app when it runs through `via`. A script's keys are
    /// its launcher's code, so the launcher's manifest is the one that says.
    pub fn takes_back(&self, via: Option<&AppEntry>) -> bool {
        !via.unwrap_or(self).back_leaves
    }

    /// The program to run and the arguments to pass it.
    ///
    /// Through a shell, because what runs is a command line: the bundle, quoted, or
    /// the launcher with the bundle as its argument.
    pub fn command(&self) -> (PathBuf, Vec<PathBuf>) {
        (
            PathBuf::from("/bin/sh"),
            vec![PathBuf::from("-c"), PathBuf::from(self.launch_line(None, &[]))],
        )
    }

    /// The command line the shell runs: the bundle, or `via` with the bundle as its
    /// argument, and then `args` for the app itself, each single-quoted so a space in
    /// a file name stays in the name and nothing in an argument is the shell's.
    pub fn launch_line(&self, via: Option<&AppEntry>, args: &[String]) -> String {
        let mut line = match via {
            Some(launcher) => format!("{} {}", quoted(&launcher.bundle), quoted(&self.bundle)),
            None => quoted(&self.bundle),
        };
        for arg in args {
            line.push(' ');
            line.push_str(&quoted(Path::new(arg)));
        }
        line
    }

    /// The short word the list shows beside the name of an app that is run through
    /// something, and nothing for a bundle, which is the panel's own format.
    ///
    /// It is the runtime itself, which for a script is its extension: `py` beside a
    /// Python one, `js` beside a JavaScript one, and the same word the message names
    /// when nothing provides it.
    pub fn tag(&self) -> &str {
        &self.runtime
    }

    pub fn icon_path(&self) -> Option<PathBuf> {
        (!self.icon.is_empty()).then(|| self.dir.join(&self.icon))
    }

    /// Whether the image put this here. A shipped app is the profile's, updates
    /// with it, and is not the user's to remove.
    pub fn shipped(&self) -> bool {
        shipped(&self.bundle)
    }
}

/// Bytes an app accounts for, in the three places it can.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Footprint {
    /// The AppImage or the script.
    pub file: u64,
    /// Its working directory: saves, configuration, whatever it wrote.
    pub data: u64,
    /// The manifest and icon flipctl copied out of a bundle.
    pub cache: u64,
}

impl Footprint {
    pub fn total(&self) -> u64 {
        self.file + self.data + self.cache
    }
}

/// A path as one shell word.
pub fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn versions_compare_number_by_number() {
        assert!(newer("1.10.0", "1.9.0"));
        assert!(newer("1.0.1", "1.0.0"));
        assert!(newer("2.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("1.9.0", "1.10.0"));
    }

    #[test]
    fn an_unversioned_copy_is_older_and_a_word_is_never_newer() {
        assert!(newer("1.0.0", ""));
        assert!(!newer("", ""));
        assert!(!newer("", "1.0.0"));
        assert!(!newer("beta", "1.0.0"));
        assert!(!newer("1.0.0", "beta"));
    }
}

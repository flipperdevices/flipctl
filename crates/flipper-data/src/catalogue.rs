//! The app catalogue: what it offers, and why there is none to show.

use std::path::{Path, PathBuf};

/// One app on offer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// What to call it on the screen.
    pub name: String,
    /// Where it goes, relative to the apps folder: `Test Tools/breathing-led.fap.py`.
    pub path: String,
    /// Where to get it. Not derived from `path`: the bytes need not be laid out the
    /// way the device lays them out, and release assets are a flat namespace.
    pub url: String,
    /// What to expect, which is what gives the progress bar a denominator and the
    /// confirmation a number to show before anything is downloaded.
    pub size: u64,
    /// What it must hash to.
    pub sha256: String,
    /// The runtime it needs, for a script.
    pub runtime: String,
    /// The runtime it is, for a launcher bundle.
    pub provides: String,
    /// Its icon, inline as a script's block carries one: a `data:image/png;base64,`
    /// URI, or empty. An icon is a hundred-odd bytes, less than a request for it.
    pub icon: String,
    /// The icon decoded into the cache, for the panel's list, which draws files.
    pub icon_file: Option<PathBuf>,
    /// The release on offer, as the app's manifest gives it. Empty when it gives none.
    pub version: String,
}

/// Whether an entry is on the device already.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Have {
    #[default]
    Missing,
    Installed,
    /// Installed at an older release, the one named, empty when it had none.
    Update(String),
}

impl Listing {
    /// The folder it is filed under, empty at the top level.
    pub fn folder(&self) -> &str {
        self.path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("")
    }

    /// The file it is installed as.
    pub fn file_name(&self) -> &str {
        self.path.rsplit_once('/').map(|(_, file)| file).unwrap_or(&self.path)
    }

    /// Where it lands under `root`, or nothing when the path is one no catalogue is
    /// allowed to ask for.
    ///
    /// This is the whole of the trust boundary. `path` is a string from a server that
    /// is turned into a file to write, so anything that could escape the apps folder
    /// or name something other than a plain file below it is refused outright rather
    /// than sanitised: a catalogue with a path like that is wrong, and quietly
    /// rewriting it would install something under a name nobody published.
    pub fn dest(&self, root: &Path) -> Option<PathBuf> {
        if !safe(&self.path) {
            return None;
        }
        Some(root.join(&self.path))
    }
}

/// Whether `path` is one a catalogue may name: a plain relative path, below the apps
/// folder, naming a file.
///
/// Split out from [`Listing::dest`] so the rules are one list that a test can walk
/// rather than a chain of conditions inside a method.
pub fn safe(path: &str) -> bool {
    if path.is_empty() || path.ends_with('/') {
        return false;
    }
    // A Windows separator, a NUL and a leading tilde are not path traversal here, but
    // none of them is a thing a generated catalogue produces either.
    if path.contains('\\') || path.contains('\0') || path.starts_with('~') {
        return false;
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return false;
    }
    p.components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Why there is no catalogue to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// The Flipper itself has no Internet, behind a sign-in page included: the
    /// catalogue server is not at fault and the way on is a network.
    Offline,
    /// Online, and the catalogue still did not come.
    Failed(String),
}

impl Unavailable {
    /// For the panel, where the reason is one list row.
    pub fn short(&self) -> String {
        match self {
            Self::Offline => "Offline: connect Wi-Fi or Ethernet".into(),
            Self::Failed(why) => why.clone(),
        }
    }

    /// For the page, which has the room to say what to do.
    pub fn long(&self) -> String {
        match self {
            Self::Offline => "The Flipper is offline. Connect it to Wi-Fi or Ethernet to load the \
                              app catalogue."
                .into(),
            Self::Failed(why) => why.clone(),
        }
    }
}

impl From<Unavailable> for String {
    fn from(why: Unavailable) -> Self {
        why.long()
    }
}

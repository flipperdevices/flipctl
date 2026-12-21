//! The apps a device can install, and getting one of them onto it.
//!
//! Nothing ships with the image any more: a fresh device has an empty `~/Apps`, and
//! this is where everything in it comes from. The catalogue is one file on a server,
//! listing what is on offer and where each file actually lives, and installing is a
//! download into the folder the entry asks for. The index and the files it names need
//! not be in the same place, which is the point of an explicit `url` per entry: the
//! index can sit in a git repository while the bytes are release assets, and the
//! device neither knows nor cares.
//!
//! ```toml
//! [[app]]
//! name = "Breathing LED"
//! path = "Test Tools/breathing-led.fap.py"
//! url = "https://example/breathing-led.fap.py"
//! runtime = "python"
//! size = 9021
//! sha256 = "..."
//! ```
//!
//! `path` is the only field with any authority over the filesystem, and it arrives
//! over the network, so it is checked rather than trusted: see [`Listing::dest`]. The
//! rest is read with the same readers that parse an app's own manifest, because it is
//! the same shape of file and `runtime` and `provides` already mean there exactly
//! what they mean here.
//!
//! A script is useless without the runtime that starts it, and the runtime is itself
//! an entry in the catalogue, so [`needs`] answers what else has to come along before
//! an app will run. That question is asked before the download rather than after,
//! since the alternative is a person installing a script and finding out at launch.

use crate::app::{py_string, py_u64, AppEntry};
use std::path::{Path, PathBuf};

/// Where the catalogue is published.
///
/// `FLIPCTL_APPS_URL` overrides it, for pointing a device at a catalogue being worked
/// on rather than the published one.
pub const INDEX: &str =
    "https://raw.githubusercontent.com/flipperdevices/flipctl-apps/dev/apps.toml";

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

    /// Whether it is already on the device, in any of `roots`: a file at its path of
    /// the size the catalogue publishes. A file merely being there is not enough,
    /// since an empty or cut-off one is not the app and cannot run; that case then
    /// offers Install, which replaces it. The size rather than the hash, because
    /// this is asked on every redraw of the list and a bundle is megabytes.
    pub fn present(&self, roots: &[PathBuf]) -> bool {
        roots.iter().any(|r| {
            self.dest(r).and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| {
                m.is_file() && m.len() > 0 && (self.size == 0 || m.len() == self.size)
            })
        })
    }

    /// Whether it is a bundle rather than a script, which decides whether the file
    /// has to come out executable.
    fn is_bundle(&self) -> bool {
        std::path::Path::new(self.file_name())
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(crate::bundle::EXT))
    }
}

/// Whether `path` is one a catalogue may name: a plain relative path, below the apps
/// folder, naming a file.
///
/// Split out from [`Listing::dest`] so the rules are one list that a test can walk
/// rather than a chain of conditions inside a method.
fn safe(path: &str) -> bool {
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

/// The catalogue, as the server has it.
pub fn fetch_index() -> Result<Vec<Listing>, Unavailable> {
    let url = std::env::var("FLIPCTL_APPS_URL").unwrap_or_else(|_| INDEX.to_string());
    let src = flipper_sys::fetch::get(&url).map_err(|_| unreachable_why())?;
    let mut apps = parse(&src);
    if apps.is_empty() {
        return Err(Unavailable::Failed("the app catalogue is empty".into()));
    }
    for app in &mut apps {
        app.icon_file = unpack_icon(app);
    }
    Ok(apps)
}

/// An entry's icon as a file in the cache, named after the file it installs as,
/// which `safe` has already held to a plain name.
fn unpack_icon(app: &Listing) -> Option<PathBuf> {
    let png = crate::app::embedded_png(&app.icon)?;
    let file = crate::app::xdg_home("XDG_CACHE_HOME", ".cache")
        .join("flipctl/catalogue")
        .join(format!("{}.png", app.file_name()));
    crate::app::keep_icon(&file, &png).then_some(file)
}

/// Why the catalogue did not answer: the Flipper being offline, as NetworkManager
/// sees it, or else the server. A device on nothing but the USB link to a PC is
/// `limited`, which is the case that read as a server fault.
fn unreachable_why() -> Unavailable {
    use flipper_sys::net::Connectivity;
    match flipper_sys::net::connectivity() {
        Connectivity::None | Connectivity::Limited | Connectivity::Portal => Unavailable::Offline,
        Connectivity::Full | Connectivity::Unknown => {
            Unavailable::Failed("the app catalogue did not answer".into())
        }
    }
}

/// Every app in the text of a catalogue.
///
/// An entry with no name, no url or an unusable path is dropped rather than shown:
/// there is nothing a person could do with a row that cannot be installed, and a
/// catalogue one of whose entries is malformed is still a catalogue.
pub fn parse(src: &str) -> Vec<Listing> {
    records(src)
        .into_iter()
        .map(|record| Listing {
            name: py_string(record, "name").unwrap_or_default(),
            path: py_string(record, "path").unwrap_or_default(),
            url: py_string(record, "url").unwrap_or_default(),
            size: py_u64(record, "size").unwrap_or(0),
            sha256: py_string(record, "sha256").unwrap_or_default(),
            runtime: py_string(record, "runtime").unwrap_or_default(),
            provides: py_string(record, "provides").unwrap_or_default(),
            // From the network, and handed to a browser as an image source, so it is a
            // PNG in a data URI or nothing: never a URL the page would go and fetch.
            icon: py_string(record, "icon")
                .filter(|icon| crate::app::embedded_png(icon).is_some())
                .unwrap_or_default(),
            icon_file: None,
        })
        .filter(|a| !a.name.is_empty() && !a.url.is_empty() && safe(&a.path))
        .collect()
}

/// The body of each `[[app]]` table.
///
/// A record runs from its header to the next table of any kind, so a key under some
/// other table is never read as if it belonged to the app above it. The readers want
/// column-zero assignments, which is what the lines between two headers are.
fn records(src: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut body: Option<usize> = None;
    let mut at = 0usize;
    for line in src.split_inclusive('\n') {
        let next = at + line.len();
        if line.starts_with('[') {
            if let Some(start) = body.take() {
                out.push(&src[start..at]);
            }
            if line.trim() == "[[app]]" {
                body = Some(next);
            }
        }
        at = next;
    }
    if let Some(start) = body {
        out.push(&src[start..]);
    }
    out
}

/// What else has to be installed before `app` will run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Needs<'a> {
    /// Nothing: it is a bundle, or its runtime is already here.
    Nothing,
    /// This runtime, which the catalogue can supply.
    Runtime(&'a Listing),
    /// A runtime by this name, which nothing on offer provides.
    Unavailable(String),
}

/// Whether `app` can run once it is installed, and what to fetch with it if not.
///
/// The rule matching a script to its launcher is `provides == runtime`, which is the
/// rule [`crate::app::launcher_for`] already applies to what is installed; this asks
/// the same question of what is installed and then of what is on offer.
pub fn needs<'a>(app: &Listing, installed: &[AppEntry], offered: &'a [Listing]) -> Needs<'a> {
    if app.runtime.is_empty() || installed.iter().any(|a| a.provides == app.runtime) {
        return Needs::Nothing;
    }
    match offered.iter().find(|l| l.provides == app.runtime) {
        Some(runtime) => Needs::Runtime(runtime),
        None => Needs::Unavailable(app.runtime.clone()),
    }
}

/// Fetch `app` into `root`, reporting as it goes.
///
/// A bundle is made executable and a script is not, which is the same distinction
/// staging makes: a script is started by its runtime and never by the kernel, so an
/// execute bit on it would only be a way to run it with the wrong interpreter.
pub fn install(app: &Listing, root: &Path, mut say: impl FnMut(flipper_sys::fetch::Progress)) {
    let Some(to) = app.dest(root) else {
        return say(flipper_sys::fetch::Progress::Failed(format!("{} is not a path", app.path)));
    };
    let bundle = app.is_bundle();
    flipper_sys::fetch::download(&app.url, app.size, &app.sha256, &to, |p| {
        if let flipper_sys::fetch::Progress::Ready(path) = &p {
            if bundle {
                set_executable(path);
            }
        }
        say(p)
    })
}

/// Give a freshly downloaded bundle its execute bit.
///
/// Failure is not reported: the download is on disk and correct, and a mode that
/// would not take is something the launch will say far more usefully than a progress
/// bar could.
fn set_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel shows the reason on one list row, label face, beside no icon.
    #[test]
    fn the_offline_reason_fits_a_panel_row() {
        use flipper_gfx::font::{ROW, ROW_ACTIVE};
        use flipper_gfx::theme::metric;
        let short = Unavailable::Offline.short();
        let room = metric::SELECTOR_W_SCROLL - metric::ICON_PAD - metric::STATUS_PAD_R;
        let w = ROW.text_width(&short).max(ROW_ACTIVE.text_width(&short));
        assert!(i32::from(w) <= room, "{w} > {room}");
        assert_ne!(Unavailable::Offline.long(), short);
    }

    /// The shape the index generator writes, with the three cases that matter in it:
    /// a bundle, a script that needs a runtime, and the runtime that provides it.
    const INDEX: &str = r#"# flipctl app catalogue
[[app]]
name = "Internet radio"
path = "Media/radio-aarch64.fap.AppImage"
url = "https://example/radio-aarch64.fap.AppImage"
size = 13068752
sha256 = "aaaa"

[[app]]
name = "Breathing LED"
path = "Test Tools/breathing-led.fap.py"
url = "https://example/breathing-led.fap.py"
runtime = "python"
size = 9021
sha256 = "bbbb"

[[app]]
name = "Python runtime"
path = "python-runtime-aarch64.fap.AppImage"
url = "https://example/python-runtime-aarch64.fap.AppImage"
provides = "python"
size = 31230472
sha256 = "cccc"
"#;

    fn listing(path: &str) -> Listing {
        Listing { path: path.into(), ..Default::default() }
    }

    #[test]
    fn every_field_of_every_entry() {
        let apps = parse(INDEX);
        assert_eq!(apps.len(), 3);
        assert_eq!(apps[0].name, "Internet radio");
        assert_eq!(apps[0].url, "https://example/radio-aarch64.fap.AppImage");
        assert_eq!(apps[0].size, 13068752);
        assert_eq!(apps[0].sha256, "aaaa");
        assert_eq!(apps[1].runtime, "python");
        assert_eq!(apps[2].provides, "python");
    }

    /// A key belongs to the table it is under. Without that, `provides` on the last
    /// entry would be read as the second entry's too, and a script would look like
    /// its own runtime.
    #[test]
    fn a_key_does_not_leak_into_the_entry_above() {
        let apps = parse(INDEX);
        assert_eq!(apps[0].runtime, "");
        assert_eq!(apps[1].provides, "");
    }

    /// Anything but `[[app]]` ends the record it follows and contributes nothing.
    #[test]
    fn another_table_is_not_an_app() {
        let src = "[[app]]\nname = \"A\"\nurl = \"u\"\npath = \"a\"\n\n[meta]\nname = \"B\"\nurl = \"u\"\n";
        let apps = parse(src);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "A");
    }

    #[test]
    fn an_empty_or_headerless_catalogue_has_no_apps() {
        assert!(parse("").is_empty());
        assert!(parse("name = \"A\"\nurl = \"u\"\npath = \"a\"\n").is_empty());
    }

    /// An entry that could not be installed is not offered.
    #[test]
    fn an_unusable_entry_is_dropped() {
        let src = "[[app]]\nname = \"No url\"\npath = \"a\"\n\n\
                   [[app]]\nname = \"\"\nurl = \"u\"\npath = \"a\"\n\n\
                   [[app]]\nname = \"Escapes\"\nurl = \"u\"\npath = \"../a\"\n";
        assert!(parse(src).is_empty());
    }

    /// The trust boundary. Every one of these is a string a server could send.
    #[test]
    fn a_path_may_not_leave_the_apps_folder() {
        for bad in [
            "",
            "/etc/passwd",
            "../outside",
            "Test Tools/../../outside",
            "a/../../b",
            "./a",
            "~/x",
            "a\\b",
            "Tools/",
            "a\0b",
        ] {
            assert!(listing(bad).dest(Path::new("/home/user/Apps")).is_none(), "allowed {bad:?}");
        }
    }

    #[test]
    fn a_good_path_lands_under_the_root() {
        let at = listing("Test Tools/breathing-led.fap.py").dest(Path::new("/home/user/Apps"));
        assert_eq!(at, Some(PathBuf::from("/home/user/Apps/Test Tools/breathing-led.fap.py")));
        let at = listing("radio.AppImage").dest(Path::new("/home/user/Apps"));
        assert_eq!(at, Some(PathBuf::from("/home/user/Apps/radio.AppImage")));
    }

    #[test]
    fn the_folder_and_the_file_come_out_of_the_path() {
        let app = listing("Test Tools/breathing-led.fap.py");
        assert_eq!(app.folder(), "Test Tools");
        assert_eq!(app.file_name(), "breathing-led.fap.py");
        let top = listing("radio.AppImage");
        assert_eq!(top.folder(), "");
        assert_eq!(top.file_name(), "radio.AppImage");
    }

    #[test]
    fn only_a_bundle_is_made_executable() {
        assert!(listing("radio-aarch64.fap.AppImage").is_bundle());
        assert!(listing("Media/radio.appimage").is_bundle());
        assert!(!listing("Test Tools/breathing-led.fap.py").is_bundle());
        assert!(!listing("uptime.js").is_bundle());
    }

    fn installed(provides: &str) -> AppEntry {
        AppEntry { provides: provides.into(), ..Default::default() }
    }

    #[test]
    fn a_bundle_needs_nothing() {
        let apps = parse(INDEX);
        assert_eq!(needs(&apps[0], &[], &apps), Needs::Nothing);
    }

    #[test]
    fn a_script_asks_for_the_runtime_that_provides_it() {
        let apps = parse(INDEX);
        assert_eq!(needs(&apps[1], &[], &apps), Needs::Runtime(&apps[2]));
    }

    #[test]
    fn a_runtime_already_installed_is_not_asked_for_again() {
        let apps = parse(INDEX);
        assert_eq!(needs(&apps[1], &[installed("python")], &apps), Needs::Nothing);
        assert_eq!(needs(&apps[1], &[installed("js")], &apps), Needs::Runtime(&apps[2]));
    }

    /// A directory of this test's own, named for it so two running at once cannot
    /// tread on each other.
    fn scratch(who: &str) -> PathBuf {
        let at = std::env::temp_dir()
            .join(format!("flipctl-catalogue-{}", std::process::id()))
            .join(who);
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).expect("scratch");
        at
    }

    /// An entry served over `file:`, which curl fetches without a network, so the
    /// whole path a real install takes is what runs here: the download, the checksum,
    /// the rename off `.part` and the mode.
    fn served(at: &Path, name: &str, body: &[u8]) -> Listing {
        let from = at.join(name);
        std::fs::write(&from, body).expect("write");
        let sum = std::process::Command::new("sha256sum").arg(&from).output().expect("sha256sum");
        let said = String::from_utf8_lossy(&sum.stdout);
        Listing {
            name: name.to_string(),
            path: format!("Test Tools/{name}"),
            url: format!("file://{}", from.display()),
            size: body.len() as u64,
            sha256: said.split_whitespace().next().unwrap_or("").to_string(),
            ..Default::default()
        }
    }

    fn outcome(app: &Listing, root: &Path) -> flipper_sys::fetch::Progress {
        let mut last = flipper_sys::fetch::Progress::Failed("nothing happened".into());
        install(app, root, |p| {
            if !matches!(p, flipper_sys::fetch::Progress::Fetching(..)) {
                last = p;
            }
        });
        last
    }

    /// The folder the entry names is made on the way, since a first install into it
    /// is the usual case on a device whose apps folder is empty.
    #[test]
    fn an_install_lands_at_the_path_and_is_not_executable_for_a_script() {
        let at = scratch("script");
        let root = at.join("Apps");
        let app = served(&at, "thing.py", b"print('hi')\n");
        assert!(matches!(outcome(&app, &root), flipper_sys::fetch::Progress::Ready(_)));
        let landed = root.join("Test Tools/thing.py");
        assert_eq!(std::fs::read(&landed).unwrap(), b"print('hi')\n");
        assert!(app.present(std::slice::from_ref(&root)));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&landed).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0, "a script must not come out executable");
        }
    }

    #[test]
    fn a_bundle_comes_out_executable() {
        let at = scratch("bundle");
        let root = at.join("Apps");
        let app = served(&at, "thing-aarch64.fap.AppImage", b"ELF and a squashfs\n");
        assert!(matches!(outcome(&app, &root), flipper_sys::fetch::Progress::Ready(_)));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let landed = root.join("Test Tools/thing-aarch64.fap.AppImage");
            let mode = std::fs::metadata(&landed).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "a bundle nothing can execute cannot start");
        }
    }

    /// The checksum is what decides, and a file that fails it is not left behind
    /// under the name a person would then try to run.
    #[test]
    fn a_wrong_checksum_installs_nothing() {
        let at = scratch("wrong");
        let root = at.join("Apps");
        let mut app = served(&at, "thing.py", b"print('hi')\n");
        app.sha256 = "0".repeat(64);
        assert!(matches!(outcome(&app, &root), flipper_sys::fetch::Progress::Failed(_)));
        assert!(!root.join("Test Tools/thing.py").exists());
        assert!(!root.join("Test Tools/thing.part").exists());
        assert!(!app.present(&[root]));
    }

    /// An empty or short file at the path is not the app: it does not count as
    /// installed, so the manager offers to install it again.
    #[test]
    fn an_empty_or_short_file_is_not_installed() {
        let at = scratch("empty");
        let root = at.join("Apps");
        let app = served(&at, "thing-aarch64.fap.AppImage", b"ELF and a squashfs\n");
        let landed = root.join("Test Tools/thing-aarch64.fap.AppImage");
        std::fs::create_dir_all(landed.parent().unwrap()).unwrap();
        std::fs::write(&landed, b"").unwrap();
        assert!(!app.present(std::slice::from_ref(&root)), "empty");
        std::fs::write(&landed, b"ELF and").unwrap();
        assert!(!app.present(std::slice::from_ref(&root)), "cut off");
        assert!(matches!(outcome(&app, &root), flipper_sys::fetch::Progress::Ready(_)));
        assert!(app.present(&[root]), "replaced by the real one");
    }

    /// A path the catalogue may not name is refused before curl is ever started.
    #[test]
    fn an_escaping_path_installs_nothing() {
        let at = scratch("escape");
        let root = at.join("Apps");
        let mut app = served(&at, "thing.py", b"print('hi')\n");
        app.path = "../escaped.py".into();
        assert!(matches!(outcome(&app, &root), flipper_sys::fetch::Progress::Failed(_)));
        assert!(!at.join("escaped.py").exists());
    }

    #[test]
    fn a_runtime_nothing_offers_is_named_rather_than_guessed_at() {
        let apps = parse(INDEX);
        let orphan = Listing { runtime: "lua".into(), ..apps[1].clone() };
        assert_eq!(needs(&orphan, &[], &apps), Needs::Unavailable("lua".into()));
    }

    const PNG_ICON: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAA4AAAAOCAYAAAAfSC3RAAAALUlEQVR42mNgoCX4////f6ppZiTVREZGRkbaO5ciPw68kxjJ0oQeslSN6MEDAD/LJ+MGFZ+HAAAAAElFTkSuQmCC";

    fn with_icon(icon: &str) -> Listing {
        let src = format!("[[app]]\nname = \"Ping\"\npath = \"ping.fap.py\"\nurl = \"https://example/ping.fap.py\"\nicon = \"{icon}\"\n");
        parse(&src).remove(0)
    }

    /// An entry from before icons were published still parses, with no icon.
    #[test]
    fn an_entry_without_an_icon_has_none() {
        assert!(parse(INDEX).iter().all(|app| app.icon.is_empty()));
    }

    #[test]
    fn an_inline_png_icon_is_kept() {
        assert_eq!(with_icon(PNG_ICON).icon, PNG_ICON);
    }

    /// The icon goes to a browser as an image source, so anything but an inline PNG
    /// is dropped, the entry itself still offered.
    #[test]
    fn an_icon_that_is_not_an_inline_png_is_dropped() {
        for icon in [
            "https://example/icon.png",
            "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=",
            "data:image/png;base64,bm90IGEgcG5n",
            "data:image/png;base64,***",
        ] {
            let app = with_icon(icon);
            assert_eq!(app.name, "Ping", "{icon}");
            assert!(app.icon.is_empty(), "{icon}");
        }
    }
}

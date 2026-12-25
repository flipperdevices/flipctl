//! Running user applications.
//!
//! An app is an AppImage in the user's `Apps` folder with an `app.toml` at its root
//! (`bundle` reads them). It draws its own screen: flipctl runs a compositor, gives
//! the app an output of its own and reads its frames, and nothing describes a screen
//! to flipctl or asks it to lay one out. What an app takes from us is the look,
//! through the widget library in crates/flipctl-app, and that is a dependency of the
//! app rather than a protocol between us.
//!
//! The manifest names what the app needs installed and how it wants to be shown. It
//! is read by scanning the file, never by running anything: a bundle is whatever a
//! person dropped into the folder, and the list has to open before its packages
//! exist. Scanning also means the list is available without starting anything.
//!
//! What used to be here was a protocol: an app wrote scenes as JSON lines and
//! flipctl laid them out as rows, cards, logs or a blitted canvas. It is gone, with
//! the screens that drew it. An app that wants those widgets links them.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use flipper_data::app::*;
use flipper_gfx::key::FlipperKey;
use flipper_sys::cmd::run_logged;

/// The manifest, at the root of a bundle.
pub const MANIFEST: &str = "app.toml";

/// A key as the app sees it, given the way the panel is turned.
///
/// The compositor turns the app's frame onto the glass, so the app's `up` is not the
/// panel's up: with the panel's left edge held upward, the app's top edge is the
/// panel's left edge, and the four directions are a quarter turn around. Forwarding
/// them unturned is a page whose d-pad works in panel coordinates - pressing Right
/// walks down the list, which looks like a broken app rather than a turned one.
///
/// Only the four directions turn. Everything else is a named button and keeps its
/// meaning: Ok is Ok wherever it is, and the soft row's order is the silkscreen's,
/// which is a property of the hardware and not of the app's frame.
pub fn turn_key(rotate: Rotate, key: FlipperKey) -> FlipperKey {
    match (rotate, key) {
        // Read with the panel's left edge up: the page's right is the panel's up, so
        // the app's directions come back one quarter counter-clockwise.
        (Rotate::Left, FlipperKey::Up) => FlipperKey::Right,
        (Rotate::Left, FlipperKey::Right) => FlipperKey::Down,
        (Rotate::Left, FlipperKey::Down) => FlipperKey::Left,
        (Rotate::Left, FlipperKey::Left) => FlipperKey::Up,
        // The other way round, so the quarter turn goes the other way.
        (Rotate::Right, FlipperKey::Up) => FlipperKey::Left,
        (Rotate::Right, FlipperKey::Left) => FlipperKey::Down,
        (Rotate::Right, FlipperKey::Down) => FlipperKey::Right,
        (Rotate::Right, FlipperKey::Right) => FlipperKey::Up,
        _ => key,
    }
}

/// A writable directory of the app's own, which is where it runs.
///
/// A bundle is a read-only image and a script's folder is the user's, so a
/// program that writes beside itself needs somewhere else, and this is the same
/// place every launch.
pub fn work_dir(app: &AppEntry) -> PathBuf {
    xdg_home("XDG_DATA_HOME", ".local/share").join("flipctl/apps").join(&app.key)
}

/// What this app occupies: the file itself, what it has written while running,
/// and what flipctl keeps about it.
pub fn footprint(app: &AppEntry) -> Footprint {
    Footprint {
        file: tree_size(&app.bundle),
        data: tree_size(&work_dir(app)),
        cache: tree_size(&cache_dir(&app.key)),
    }
}

/// Remove the app: its file, its working directory and its cache.
///
/// Only the user's own. A shipped app is refused rather than attempted, because
/// the failure would otherwise be a permissions error on a path the person did
/// not choose, and the fact worth telling them is that the image owns it.
///
/// A script's folder is left alone: it is the user's Apps tree, and may hold
/// other apps.
pub fn uninstall(app: &AppEntry) -> std::io::Result<()> {
    if app.shipped() {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "part of the image"));
    }
    std::fs::remove_file(&app.bundle)?;
    for dir in [work_dir(app), cache_dir(&app.key)] {
        if dir.is_dir() {
            std::fs::remove_dir_all(&dir)?;
        }
    }
    Ok(())
}

/// Bytes under `path`: the file's own size, or the sum of everything below a
/// directory. Symlinks are counted as themselves and not followed, so a link out of
/// the tree cannot make an app look like the disk. A path that is not there is 0,
/// which is the right answer for a work directory the app never created.
pub fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    let Ok(entries) = std::fs::read_dir(path) else { return 0 };
    entries.flatten().map(|e| tree_size(&e.path())).sum()
}

/// The user's home, or the device's user when the environment does not say.
pub(crate) fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/home/user"))
}

/// An XDG base directory: the variable, else its documented default under home.
pub(crate) fn xdg_home(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(fallback))
}

/// The user's own folder, which is where anything dropped on the device lands.
pub fn root() -> PathBuf {
    home().join("Apps")
}

/// Both places an app can be, in the order a duplicate is resolved: the shipped one
/// first, the user's second, so a copy of theirs shadows a copy of ours.
///
/// A missing folder is not an error and not worth checking for: the walk of one that
/// is not there finds nothing, which is the same answer.
pub fn roots() -> Vec<PathBuf> {
    vec![PathBuf::from(SYSTEM), root()]
}

/// Where a bundle's manifest and icon are kept once read, by key. Under the user's
/// cache, whichever root the bundle itself is in, so a shipped bundle costs the
/// profile nothing and the cache goes with the home.
pub fn cache_dir(key: &str) -> PathBuf {
    xdg_home("XDG_CACHE_HOME", ".cache").join("flipctl/bundles").join(key)
}

/// Why a file in the folder is not an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// Not an AppImage at all, whatever it is called.
    NotAppImage,
    /// A file with no manifest of ours: a stock AppImage, or somebody's script.
    NotOurs,
    /// Could not be read; the text says why.
    Unreadable(String),
}

/// How an icon carried inline starts: in a script's block, or in a catalogue entry.
pub const EMBEDDED_PNG: &str = "data:image/png;base64,";

/// The PNG inside an inline icon, or None for one that is not a base64 PNG.
pub fn embedded_png(icon: &str) -> Option<Vec<u8>> {
    use base64::Engine;

    let data = icon.strip_prefix(EMBEDDED_PNG)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
    bytes.starts_with(b"\x89PNG\r\n\x1a\n").then_some(bytes)
}

/// Put an icon at `file`, so the rest of flipctl sees a file like any other. Written
/// only when it changed, since the list's icon cache goes by the file's mtime.
pub(crate) fn keep_icon(file: &Path, png: &[u8]) -> bool {
    if std::fs::read(file).ok().as_deref() == Some(png) {
        return true;
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).and_then(|_| std::fs::write(file, png)).is_ok()
}

/// The launcher `entry` runs through, if it asks for one.
///
/// `Ok(None)` for a program of its own, the first bundle providing the runtime
/// otherwise, and an error naming the runtime when nothing does: said up front in
/// the install dialog, the way a missing package is.
pub fn launcher_for<'a>(
    apps: &'a [AppEntry],
    entry: &AppEntry,
) -> Result<Option<&'a AppEntry>, String> {
    if entry.runtime.is_empty() {
        return Ok(None);
    }
    apps.iter()
        .find(|a| a.provides == entry.runtime)
        .map(Some)
        .ok_or_else(|| format!("needs the {} runtime, which is not installed", entry.runtime))
}

/// A module-level string assignment, e.g. `name = "Ping"`.
///
/// Only column zero counts, so an assignment inside a table is not mistaken for the
/// manifest. Both quote styles are accepted, and a trailing comment is ignored.
pub(crate) fn py_string(src: &str, key: &str) -> Option<String> {
    src.lines().filter(|l| !l.starts_with(char::is_whitespace)).find_map(|line| {
        let (k, v) = line.split_once('=')?;
        if k.trim() != key {
            return None;
        }
        let v = v.trim();
        let quote = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let rest = &v[1..];
        let end = rest.find(quote)?;
        Some(rest[..end].to_string())
    })
}

/// A module-level whole number, e.g. `size = 31230472`. Unquoted, unlike
/// [`py_string`], and so read separately rather than parsed out of one.
pub(crate) fn py_u64(src: &str, key: &str) -> Option<u64> {
    src.lines().filter(|l| !l.starts_with(char::is_whitespace)).find_map(|line| {
        let (k, v) = line.split_once('=')?;
        if k.trim() != key {
            return None;
        }
        let digits: String = v.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    })
}

/// A boolean field, e.g. `audio = true`. None when the key is absent, so a
/// caller can tell "said no" from "said nothing".
fn py_bool(src: &str, key: &str) -> Option<bool> {
    src.lines().filter(|l| !l.starts_with(char::is_whitespace)).find_map(|line| {
        let (k, v) = line.split_once('=')?;
        if k.trim() != key {
            return None;
        }
        match v.trim().trim_end_matches(',').to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => Some(true),
            "false" | "no" | "0" => Some(false),
            _ => None,
        }
    })
}

/// A module-level list of strings, e.g. `apt = ["a", "b"]`.
///
/// Written across as many lines as the author likes, with or without a trailing
/// comma, because that is how a list of packages tends to grow.
fn py_list(src: &str, key: &str) -> Vec<String> {
    let Some(at) =
        src.find(&format!("\n{key}")).map(|i| i + 1).or_else(|| src.starts_with(key).then_some(0))
    else {
        return Vec::new();
    };
    let rest = &src[at..];
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    // A list of string literals cannot contain a bracket, so the first one closes
    // it.
    let Some(close) = rest[open..].find(']') else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let body = &rest[open + 1..open + close];
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        if c != '"' && c != '\'' {
            continue;
        }
        if let Some(end) = body[i + 1..].find(c) {
            let item = &body[i + 1..i + 1 + end];
            if !item.is_empty() {
                out.push(item.to_string());
            }
            // Skip past the closing quote.
            for _ in 0..=end {
                chars.next();
            }
        }
    }
    out
}

/// A `size = "320x200"` field, as a pair.
fn py_size(src: &str, key: &str) -> Option<(u32, u32)> {
    let raw = py_string(src, key)?;
    let (w, h) = raw.split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// One app from the text of its manifest, or `None` when the text does not
/// describe one: a manifest with no command is not an app.
///
/// `dir` is where the manifest and the icon can be found again, `bundle` the file
/// they were read from, and `fallback` the name to show when the manifest gives
/// none.
pub fn parse_manifest(
    src: &str,
    fallback: String,
    group: &[String],
    dir: PathBuf,
    bundle: PathBuf,
    key: String,
) -> Option<AppEntry> {
    let wayland = py_string(src, "wayland").unwrap_or_default();
    if wayland.is_empty() {
        return None;
    }
    Some(AppEntry {
        name: py_string(src, "name").unwrap_or(fallback),
        icon: py_string(src, "icon").unwrap_or_default(),
        apt: py_list(src, "apt"),
        wayland,
        size: py_size(src, "size"),
        audio: py_bool(src, "audio").unwrap_or(false),
        status: py_bool(src, "status").unwrap_or(false),
        back_leaves: py_bool(src, "back_leaves").unwrap_or(false),
        rotate: match py_string(src, "rotate").unwrap_or_default().as_str() {
            "left" => Rotate::Left,
            "right" => Rotate::Right,
            _ => Rotate::None,
        },
        env: py_list(src, "env"),
        runtime: py_string(src, "runtime").unwrap_or_default(),
        provides: py_string(src, "provides").unwrap_or_default(),
        comment: py_string(src, "comment").unwrap_or_default(),
        version: py_string(src, "version").unwrap_or_default(),
        group: group.to_vec(),
        dir,
        bundle,
        key,
    })
}

/// What an app still needs before it can run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// Debian packages that are not installed.
    pub apt: Vec<String>,
}

impl Missing {
    pub fn is_empty(&self) -> bool {
        self.apt.is_empty()
    }

    /// One line for a log, e.g. "2 packages: curl, mpv".
    pub fn summary(&self) -> String {
        let n = self.apt.len();
        if n == 0 {
            return String::new();
        }
        format!("{n} package{}: {}", if n == 1 { "" } else { "s" }, self.apt.join(", "))
    }
}

/// Which of `packages` dpkg does not have installed.
///
/// One query for the lot: dpkg-query takes several names and reports a line each,
/// and an unknown package makes it exit non-zero while still printing the ones it
/// does know, so the output is parsed either way.
fn missing_apt(packages: &[String]) -> Vec<String> {
    if packages.is_empty() {
        return Vec::new();
    }
    let out = Command::new("dpkg-query")
        .arg("-W")
        .arg("-f=${binary:Package} ${db:Status-Status}\n")
        .args(packages)
        .stderr(Stdio::null())
        .output();
    let Ok(out) = out else {
        // No dpkg at all: nothing can be checked, so claim nothing is missing
        // rather than blocking every app behind an install that cannot work.
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let installed: Vec<&str> = text
        .lines()
        .filter_map(|l| {
            let (name, status) = l.split_once(' ')?;
            // Without the architecture: dpkg prints `qt6-wayland:arm64` for anything
            // marked Multi-Arch: same, and a manifest names the package, not the
            // build of it. Comparing the two verbatim reported every multi-arch
            // dependency as missing however many times it was installed.
            let name = name.split(':').next()?;
            (status.trim() == "installed").then_some(name)
        })
        .collect();
    packages.iter().filter(|p| !installed.contains(&p.as_str())).cloned().collect()
}

/// Stop a program and everything it started.
///
/// The direct child of a launch is `/bin/sh`, and the program is its child, so
/// killing the child leaves the program running: with a window still on a workspace
/// flipctl then believes is free, which is how a game ended up tiled beside a file
/// manager. Launches put the app in its own process group so the whole group can be
/// signalled here.
///
/// TERM first, because a program that has a chance to exit tidily takes its
/// temporary files with it, then KILL for whatever ignored it.
pub fn stop_group(pid: u32) {
    let group = -(pid as i32);
    unsafe {
        libc::kill(group, libc::SIGTERM);
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    unsafe {
        libc::kill(group, libc::SIGKILL);
    }
}

/// The parents of `pid`, nearest first, up to init.
///
/// Read from `/proc/<pid>/stat`, field four. A bundle's window belongs to a
/// grandchild of the process flipctl started: the AppImage runtime forks AppRun,
/// which execs the program. Walking up from the window's owner is how the two are
/// matched, since the kernel here was built without `/proc/<pid>/task/*/children`.
pub fn ancestors(pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut at = pid;
    while at > 1 && out.len() < 64 {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{at}/stat")) else {
            break;
        };
        // The command name is in parentheses and may hold spaces, so the fields are
        // counted from the closing one.
        let Some(after) = stat.rfind(')') else { break };
        let Some(parent) =
            stat[after + 1..].split_whitespace().nth(1).and_then(|p| p.parse::<u32>().ok())
        else {
            break;
        };
        out.push(parent);
        at = parent;
    }
    out
}

/// What `entry` still needs.
///
/// Blocking: it runs dpkg-query, so callers put it on a thread rather than in a
/// render loop.
pub fn missing(entry: &AppEntry) -> Missing {
    Missing { apt: missing_apt(&entry.apt) }
}

/// Install what an app needs, reporting progress as lines.
///
/// Blocking and slow: apt reaches the network. `log` is called per output line so
/// a caller can show it while it runs, which matters because this can take a
/// minute and a frozen screen looks broken.
pub fn install(missing: &Missing, mut log: impl FnMut(String)) -> Result<(), String> {
    if !missing.apt.is_empty() {
        // Always update first. A device flashed from a stock image has no package
        // lists at all, and one that has sat for a while has stale ones, so the
        // install fails with "unable to locate package" for a package that is in
        // the archive. The cost is one round trip against a minute of installing.
        log("apt-get update".into());
        run_logged(
            Command::new("sudo")
                .args(["apt-get", "update"])
                .env("DEBIAN_FRONTEND", "noninteractive"),
            &mut log,
        )?;
        log(format!("apt: {}", missing.apt.join(" ")));
        run_logged(
            Command::new("sudo")
                .args(["apt-get", "install", "-y", "--no-install-recommends"])
                .args(&missing.apt)
                // Non-interactive: a package that stops to ask a question would
                // hang here with nobody able to answer it.
                .env("DEBIAN_FRONTEND", "noninteractive"),
            &mut log,
        )?;
    }
    log("done".into());
    Ok(())
}

/// A folder's own icon, which is a PNG called `icon.png` inside it.
///
/// The same shape a bundle's icon has, animated strip and all, so a folder says what
/// it is the way an app does rather than by a rule written in here about its name.
pub fn folder_icon(path: &[String], name: &str) -> Option<std::path::PathBuf> {
    // A folder can be in either root, and so can its icon: the shipped Test Tools
    // carries one, and a folder of the user's own beside it carries its own. Asked
    // in the same order a duplicate app is resolved, so the later root answers first.
    roots().iter().rev().find_map(|root| {
        let mut dir = root.clone();
        for step in path {
            dir.push(step);
        }
        let icon = dir.join(name).join("icon.png");
        icon.is_file().then_some(icon)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One scratch tree per process, with the data and cache homes pointed into it
    /// once. Tests run on threads of one process and the environment is shared, so a
    /// home set per test is a home another test reads half way through; each test
    /// takes a subdirectory and a key of its own instead.
    fn scratch(name: &str) -> PathBuf {
        static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let root = ROOT.get_or_init(|| {
            let root = std::env::temp_dir().join(format!("flipper-ui-app-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            std::env::set_var("XDG_DATA_HOME", root.join("data"));
            std::env::set_var("XDG_CACHE_HOME", root.join("cache"));
            root
        });
        let mine = root.join(name);
        std::fs::create_dir_all(&mine).unwrap();
        mine
    }

    fn entry_at(bundle: PathBuf, key: &str) -> AppEntry {
        AppEntry {
            name: "Thing".into(),
            dir: bundle.parent().unwrap().to_path_buf(),
            key: key.into(),
            bundle,
            ..Default::default()
        }
    }

    #[test]
    fn a_footprint_counts_the_file_and_what_the_app_left_behind() {
        let root = scratch("footprint");
        let file = root.join("Apps/thing.py");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, vec![0u8; 300]).unwrap();
        let app = entry_at(file, "footprint");
        assert_eq!(footprint(&app), Footprint { file: 300, data: 0, cache: 0 }, "nothing run yet");

        let work = work_dir(&app);
        std::fs::create_dir_all(work.join("deep")).unwrap();
        std::fs::write(work.join("save"), vec![0u8; 1000]).unwrap();
        std::fs::write(work.join("deep/more"), vec![0u8; 24]).unwrap();
        let cache = cache_dir(&app.key);
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("app.toml"), vec![0u8; 50]).unwrap();
        let fp = footprint(&app);
        assert_eq!((fp.file, fp.data, fp.cache), (300, 1024, 50));
        assert_eq!(fp.total(), 1374);
    }

    #[test]
    fn a_symlink_out_of_the_tree_is_not_followed() {
        let root = scratch("symlink");
        let dir = root.join("d");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(root.join("big"), vec![0u8; 4096]).unwrap();
        std::os::unix::fs::symlink(root.join("big"), dir.join("link")).unwrap();
        assert!(tree_size(&dir) < 4096, "the link's own size, not its target's");
        assert_eq!(tree_size(&root.join("absent")), 0);
    }

    #[test]
    fn uninstall_removes_the_file_and_the_directories_and_nothing_else() {
        let root = scratch("uninstall");
        let apps = root.join("Apps");
        std::fs::create_dir_all(&apps).unwrap();
        let file = apps.join("thing.py");
        std::fs::write(&file, b"x").unwrap();
        std::fs::write(apps.join("other.py"), b"y").unwrap();
        let app = entry_at(file.clone(), "uninstall");
        std::fs::create_dir_all(work_dir(&app)).unwrap();
        std::fs::create_dir_all(cache_dir(&app.key)).unwrap();

        uninstall(&app).unwrap();
        assert!(!file.exists());
        assert!(!work_dir(&app).exists());
        assert!(!cache_dir(&app.key).exists());
        assert!(apps.join("other.py").exists(), "the folder and its other apps stay");
    }

    #[test]
    fn a_shipped_app_is_refused_not_attempted() {
        let app =
            entry_at(PathBuf::from(super::SYSTEM).join("radio-aarch64.fap.AppImage"), "shipped");
        assert!(app.shipped());
        let err = uninstall(&app).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(err.to_string(), "part of the image");
        assert!(!entry_at(PathBuf::from("/home/user/Apps/x.py"), "mine").shipped());
    }

    #[test]
    fn the_summary_counts_packages() {
        let mut m = Missing::default();
        assert!(m.is_empty());
        assert_eq!(m.summary(), "");
        m.apt = vec!["libfoo".into()];
        assert_eq!(m.summary(), "1 package: libfoo");
        m.apt.push("libbar".into());
        assert_eq!(m.summary(), "2 packages: libfoo, libbar");
    }

    /// The window's owner is a grandchild of what flipctl started, so the chain
    /// upward has to be readable. This process's parent is the first link.
    #[test]
    fn ancestors_walk_up_to_init() {
        let mine = std::process::id();
        let up = ancestors(mine);
        let parent = unsafe { libc::getppid() } as u32;
        assert_eq!(up.first(), Some(&parent), "{up:?}");
        assert!(up.last().is_some_and(|p| *p <= 1 || up.len() == 64), "{up:?}");
        assert!(ancestors(1).is_empty());
    }

    /// The row says what runs a script, and says nothing for a bundle: that is the
    /// panel's own format and needs no label.
    #[test]
    fn only_an_app_run_through_something_is_tagged() {
        let script = AppEntry { runtime: "py".into(), ..Default::default() };
        assert_eq!(script.tag(), "py");
        let native = AppEntry {
            bundle: PathBuf::from("/home/user/Apps/radio-aarch64.fap.AppImage"),
            ..Default::default()
        };
        assert_eq!(native.tag(), "");
    }

    /// A launcher is found by what it provides, and its absence is a sentence.
    #[test]
    fn a_runtime_names_its_launcher_or_its_absence() {
        let python =
            AppEntry { name: "Python".into(), provides: "python".into(), ..Default::default() };
        let script =
            AppEntry { name: "Script".into(), runtime: "python".into(), ..Default::default() };
        let plain = AppEntry::default();
        let apps = vec![python.clone(), script.clone()];
        assert_eq!(launcher_for(&apps, &plain), Ok(None));
        assert_eq!(launcher_for(&apps, &script).unwrap().map(|l| &l.name), Some(&python.name));
        assert_eq!(
            launcher_for(std::slice::from_ref(&script), &script),
            Err("needs the python runtime, which is not installed".into())
        );
    }

    /// Back goes to a script when its launcher takes it, whatever the script says.
    #[test]
    fn a_script_takes_back_as_its_launcher_does() {
        let python = AppEntry { provides: "python".into(), ..Default::default() };
        let old = AppEntry { back_leaves: true, ..Default::default() };
        let script = AppEntry { runtime: "python".into(), back_leaves: true, ..Default::default() };
        assert!(script.takes_back(Some(&python)));
        assert!(!AppEntry::default().takes_back(Some(&old)));
        assert!(AppEntry::default().takes_back(None));
        assert!(!old.takes_back(None));
    }

    /// A space in a file name stays inside one shell word, with or without a launcher.
    #[test]
    fn the_launch_line_quotes_the_bundle() {
        let app = AppEntry {
            bundle: PathBuf::from("/home/user/Apps/My Radio.AppImage"),
            key: "My Radio".into(),
            ..Default::default()
        };
        assert_eq!(app.launch_line(None, &[]), "'/home/user/Apps/My Radio.AppImage'");
        let via = AppEntry {
            bundle: PathBuf::from("/home/user/Apps/python.AppImage"),
            ..Default::default()
        };
        assert_eq!(
            app.launch_line(Some(&via), &[]),
            "'/home/user/Apps/python.AppImage' '/home/user/Apps/My Radio.AppImage'"
        );
        // An argument for the app goes after it, quoted like the rest, so a URL's own
        // `&` and a quote inside it reach the app as they are.
        assert_eq!(
            app.launch_line(None, &["http://a.test/?x=1&y='2'".into()]),
            "'/home/user/Apps/My Radio.AppImage' 'http://a.test/?x=1&y='\\''2'\\'''"
        );
        let (program, args) = app.command();
        assert_eq!(program, Path::new("/bin/sh"));
        assert_eq!(args[0], Path::new("-c"));
        assert_eq!(args[1], Path::new("'/home/user/Apps/My Radio.AppImage'"));
        assert!(work_dir(&app).ends_with("flipctl/apps/My Radio"));
    }

    /// A portrait app's d-pad is a quarter turn from the panel's.
    ///
    /// The compositor turns the app's frame onto the glass, so the panel's Up is the page's
    /// Right. Forwarding the four directions unturned is a page whose up and down do
    /// nothing and whose left and right walk the list, which reads as a broken app.
    #[test]
    fn a_turned_app_gets_its_directions_turned() {
        use FlipperKey::{Down, Left, Right, Up};
        const DIRS: [FlipperKey; 4] = [Up, Right, Down, Left];
        const TURNED_LEFT: [FlipperKey; 4] = [Right, Down, Left, Up];
        for (panel, page) in DIRS.iter().zip(TURNED_LEFT) {
            assert_eq!(turn_key(Rotate::Left, *panel), page, "left: {panel:?}");
        }
        // The other turn is the opposite rotation, so its four run the other way:
        // Up -> Left, Right -> Up, Down -> Right, Left -> Down.
        const TURNED_RIGHT: [FlipperKey; 4] = [Left, Up, Right, Down];
        for (panel, page) in DIRS.iter().zip(TURNED_RIGHT) {
            assert_eq!(turn_key(Rotate::Right, *panel), page, "right: {panel:?}");
        }
        // A quarter turn is its own inverse after four presses, which is what makes the two
        // directions a rotation rather than an arbitrary table.
        let mut k = Up;
        for _ in 0..4 {
            k = turn_key(Rotate::Left, k);
        }
        assert_eq!(k, Up, "four turns of a key are the key again");
        // And the two directions undo each other, which is what a device held the other way
        // up needs them to do.
        for k in DIRS {
            assert_eq!(turn_key(Rotate::Left, turn_key(Rotate::Right, k)), k);
        }
    }

    /// Everything that is not a direction keeps its meaning through the turn.
    #[test]
    fn a_turned_app_keeps_its_named_buttons() {
        use FlipperKey::{AppSwitch, Back, Edit, Escape, Ok, Power, Ptt, Run, View};
        let named = [Ok, Back, Escape, View, Power, Edit, Run, Ptt, AppSwitch];
        for turn in [Rotate::None, Rotate::Left, Rotate::Right] {
            for key in named {
                assert_eq!(turn_key(turn, key), key, "{turn:?} moved {key:?}");
            }
        }
        // Landscape is the identity on every key.
        for key in FlipperKey::ALL {
            assert_eq!(turn_key(Rotate::None, key), key);
        }
    }
}

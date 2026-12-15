//! Reinstalling the system: an installer image fetched to `/tmp`, and a kexec into it.
//!
//! What is downloaded is a FIT (`.itb`) carrying a kernel, a ramdisk and a device
//! tree for every board the build covers. `boot-profile --image` picks the
//! configuration for this one by `compatible`, reads the three out of it, grafts
//! this machine's memory node onto the tree and hands over with `systemctl kexec`.
//! None of that is here, because none of it should be twice: [`crate::boot`] already
//! wraps that tool for the boot menu.
//!
//! It lands in `/tmp`, which is a tmpfs, and stays there under one name per channel.
//! Nothing deletes it: a reboot is the deletion, and a second fetch of the same
//! channel writes over the first.
//!
//! The images are the update directory's, the CDN the installer itself reads: every
//! version of every channel lists an `installer` file per board, with its sha256
//! ([`installers`]). Unlocked by PTT, the build server's own `dev`
//! builds are offered beside them, as [`BUILDS`], for a developer who wants one that
//! has not been published:
//!
//!   * `<server>/falcon-installer/manifest.json` lists the builds as `{name, mtime}`.
//!   * `<server>/falcon-installer/<name>manifest.json` is that build: its number and
//!     timestamp, a `sourcestamps` entry per codebase carrying the branch and
//!     revision it was built from, and a `files` list of `{path, size, sha256}`.

use std::path::{Path, PathBuf};

pub use crate::fetch::{megabytes, Progress};

use crate::component::SERVER;
use crate::json;

/// The builder whose output carries the installer.
pub const BUILDER: &str = "falcon-installer";
/// The one file out of a build that this boots.
pub const IMAGE: &str = "flipper-one/installer-falcon.itb";
/// The codebase whose branch decides whether a build server build is offered: the
/// installer's own. Builds off a working branch of it are passed over.
const CHANNEL_CODEBASE: &str = "installer";
/// The installer branch whose builds the unlock offers.
const DEV_BRANCH: &str = "dev";
/// The channel the build server's builds are listed under, beside the directory's.
pub const BUILDS: &str = "build-server";

/// The file a channel's image is fetched to, one per channel so switching channels
/// does not mean re-downloading the one already there. Anything in the id that is
/// not a letter, a digit or a hyphen is dropped, since it comes from a server.
pub fn image_path(channel: &str) -> PathBuf {
    let id: String = channel.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    PathBuf::from(format!("/tmp/flipctl-update-{id}.itb"))
}

/// An image a channel is offering: what to say about it, and where to get it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Image {
    /// What the row shows: the directory's version, or for a build server build its
    /// number and the day it was built.
    pub version: String,
    pub url: String,
    /// Bytes, or 0 when the source did not say. The directory does not.
    pub bytes: u64,
    /// The source's sha256 of the file, so what arrives can be checked. Empty only
    /// when it was not published, the one case where a download is taken on trust.
    pub sha256: String,
    /// The installer revision a build server build was made from; empty for the
    /// directory's, whose version already names it.
    pub revision: String,
    /// The directory's channel id it is on, or [`BUILDS`].
    pub channel: String,
}

impl Image {
    /// The revision as git abbreviates one, which is what a person compares against
    /// a commit they are looking at.
    pub fn short(&self) -> &str {
        self.revision.get(..7).unwrap_or(&self.revision)
    }
}

/// A channel's label: the directory's as the installer makes it, and Build server.
pub fn channel_label(id: &str) -> String {
    crate::component::channel_label(id)
}

/// The channels `images` are on, in their order.
pub fn channels(images: &[Image]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in images {
        if !out.contains(&i.channel) {
            out.push(i.channel.clone());
        }
    }
    out
}

/// Every installer the update directory offers this board, channel by channel in the
/// installer's order, each newest first. One request.
pub fn catalogue() -> Result<Vec<Image>, String> {
    let directory = crate::component::directory();
    if directory.is_empty() {
        return Err("the update server did not answer".into());
    }
    let images = installers(&directory);
    if images.is_empty() {
        return Err("the update server offers no installer".into());
    }
    Ok(images)
}

/// Every installer image the directory offers this board: channel by channel in the
/// installer's order, each channel's versions newest first. The directory gives no
/// size, so `bytes` is 0 and a download's progress has no denominator.
pub fn installers(directory: &str) -> Vec<Image> {
    let mut channels: Vec<(String, &str)> = json::records(directory, "channels")
        .into_iter()
        .filter_map(|c| Some((json::string(c, "id")?, c)))
        .collect();
    channels.sort_by(|a, b| crate::component::channel_order(&a.0, &b.0));
    let mut out = Vec::new();
    for (id, channel) in channels {
        let mut versions = json::records(channel, "versions");
        versions.sort_by_key(|v| std::cmp::Reverse(json::number(v, "timestamp").unwrap_or(0)));
        for version in versions {
            let Some(file) = json::records(version, "files").into_iter().find(|f| {
                json::string(f, "type").as_deref() == Some("installer")
                    && json::string(f, "target").as_deref() == Some(crate::component::BOARD)
            }) else {
                continue;
            };
            let (Some(name), Some(url)) =
                (json::string(version, "version"), json::string(file, "url"))
            else {
                continue;
            };
            out.push(Image {
                version: name,
                url,
                bytes: 0,
                sha256: json::string(file, "sha256").unwrap_or_default(),
                revision: String::new(),
                channel: id.clone(),
            });
        }
    }
    out
}

/// How many build server builds to read. Each needs a GET of its own to learn its
/// branch, and nobody installs the hundredth most recent thing.
pub const DEPTH: usize = 20;

/// The build server's recent `dev` builds of the installer, newest first, on the
/// [`BUILDS`] channel. Slow, a request a build: call it from a thread.
///
/// Builds that published no image for this board are left out rather than listed and
/// then refused: a build that failed after making its directory is not a version.
pub fn builds(depth: usize) -> Result<Vec<Image>, String> {
    let listing = get(&format!("{SERVER}/{BUILDER}/manifest.json"))?;
    let mut builds: Vec<(String, String)> = json::records(&listing, "directories")
        .iter()
        .filter_map(|r| Some((json::string(r, "mtime")?, json::string(r, "name")?)))
        .collect();
    if builds.is_empty() {
        return Err("the build server listed nothing".into());
    }
    // The times are ISO 8601 to the microsecond and all in UTC, so they sort as text.
    builds.sort();
    builds.reverse();

    let mut out = Vec::new();
    for (_, name) in builds.iter().take(depth) {
        let Ok(build) = get(&format!("{SERVER}/{BUILDER}/{name}manifest.json")) else {
            continue;
        };
        if let Some(image) = read_build(&build, name) {
            out.push(image);
        }
    }
    if out.is_empty() {
        return Err("the build server has no dev installer".into());
    }
    Ok(out)
}

/// One build's manifest, as an image, or nothing when it is off another installer
/// branch or has no installer for this board.
fn read_build(build: &str, name: &str) -> Option<Image> {
    let stamps = json::records(build, "sourcestamps");
    let stamp = stamps
        .iter()
        .find(|r| json::string(r, "codebase").as_deref() == Some(CHANNEL_CODEBASE))
        .filter(|r| json::string(r, "branch").as_deref() == Some(DEV_BRANCH))?;
    let file = json::records(build, "files")
        .into_iter()
        .find(|r| json::string(r, "path").as_deref() == Some(IMAGE))?;
    let number = json::number(build, "number").unwrap_or(0);
    let day = json::string(build, "timestamp").unwrap_or_default();
    Some(Image {
        version: format!("{number} {}", day.get(..10).unwrap_or("")).trim().to_string(),
        url: format!("{SERVER}/{BUILDER}/{name}{IMAGE}"),
        bytes: json::number(file, "size").unwrap_or(0),
        sha256: json::string(file, "sha256").unwrap_or_default(),
        revision: json::string(stamp, "revision").unwrap_or_default(),
        channel: BUILDS.into(),
    })
}

/// One GET, as text.
fn get(url: &str) -> Result<String, String> {
    crate::fetch::get(url).map_err(|_| "the build server did not answer".to_string())
}

/// Fetch `image` to `to`, reporting as it goes.
pub fn fetch(image: &Image, to: &Path, say: impl FnMut(Progress)) {
    crate::fetch::download(&image.url, image.bytes, &image.sha256, to, say)
}

/// Fetch `image` to its channel's file and boot it, reporting as it goes. Returns only
/// when it failed to leave, or on a dry run, so the last report is a failure or none.
/// Blocks for the whole download: call it from a thread.
///
/// The boot is the same call the boot menu makes, so the device tree is assembled
/// and this machine's memory node grafted onto it by the one piece of code that knows
/// to.
pub fn install(image: &Image, mut say: impl FnMut(Progress)) {
    let _claim = match claim() {
        Ok(claim) => claim,
        Err(e) => return say(Progress::Failed(e)),
    };
    let mut placed = None;
    fetch(image, &image_path(&image.channel), |p| {
        if let Progress::Ready(path) = &p {
            placed = Some(path.clone());
        }
        say(p);
    });
    let Some(path) = placed else { return };
    if let Err(e) = crate::boot::boot_image(&path) {
        say(Progress::Failed(e));
    }
}

/// What a second update is told while one is running.
pub const BUSY: &str = "another update is running";

static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The one update this process runs at a time, held for as long as it runs. The
/// panel and the browser page can each start one, and two would write the same
/// profiles and partitions at once.
pub struct Claim(());

impl Drop for Claim {
    fn drop(&mut self) {
        RUNNING.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Take the claim, or say another update has it.
pub fn claim() -> Result<Claim, String> {
    use std::sync::atomic::Ordering;
    RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map(|_| Claim(()))
        .map_err(|_| BUSY.to_string())
}

/// Whether an update is running, from either side.
pub fn running() -> bool {
    RUNNING.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verbatim from the server, trimmed to three entries. The outer manifest is what
    /// the listing pages are generated from.
    const LISTING: &str = r#"{
 "build": { "builder": "falcon-installer" },
 "directories": [
  { "name": "scripts=ed023961__installer=97d90960/", "mtime": "2026-09-16T18:25:35.373000+00:00" },
  { "name": "scripts=95f6cb10__installer=6f7cc4e7/", "mtime": "2026-09-17T09:45:37.638000+00:00" },
  { "name": "scripts=ed023961__installer=6f7cc4e7/", "mtime": "2026-09-17T08:10:01.334000+00:00" }
 ]
}"#;

    /// One build's own manifest, cut down but otherwise as served: the punctuation in
    /// the URLs and paths is the part that breaks a scan which does not respect
    /// strings.
    const BUILD: &str = r#"{
 "build": {
  "builder": "falcon-installer",
  "number": 3,
  "url": "https://linux-images.flipp.dev/#/builders/19/builds/3",
  "timestamp": "2026-09-17T09:45:27Z"
 },
 "sourcestamps": [
  { "codebase": "buildscripts", "branch": "dev", "revision": "95f6cb1021d45ac4" },
  { "codebase": "installer", "branch": "dev", "revision": "6f7cc4e7eb16264f" },
  { "codebase": "linux-mainline", "branch": "flipper-devel", "revision": "4f4c1e72eb" }
 ],
 "files": [
  { "path": "evb/installer-falcon.itb", "size": 17492992, "sha256": "aaaa" },
  { "path": "flipper-one/installer-falcon.itb", "size": 17721344, "sha256": "0b89ad46d461e757" },
  { "path": "flipper-one/installer-falcon-loader.bin", "size": 18002140, "sha256": "e93d32fa" }
 ]
}"#;

    #[test]
    fn the_builds_are_read_out_of_the_listing() {
        let records = json::records(LISTING, "directories");
        assert_eq!(records.len(), 3);
        let second = json::string(records[1], "name").unwrap();
        assert_eq!(second, "scripts=95f6cb10__installer=6f7cc4e7/");
        // The times sort as text, which is what picking the newest relies on.
        let mut times: Vec<_> = records.iter().map(|r| json::string(r, "mtime").unwrap()).collect();
        times.sort();
        assert!(times.last().unwrap().starts_with("2026-09-17"));
    }

    #[test]
    fn the_wanted_file_is_picked_out_of_the_build() {
        let files = json::records(BUILD, "files");
        assert_eq!(files.len(), 3, "three files, and the evb one is not ours");
        let ours = files
            .iter()
            .find(|r| json::string(r, "path").as_deref() == Some(IMAGE))
            .expect("the board's installer");
        assert_eq!(json::number(ours, "size"), Some(17_721_344));
        assert_eq!(json::string(ours, "sha256").unwrap(), "0b89ad46d461e757");
    }

    /// Only the installer's own `dev` builds are offered, and a build made from a
    /// working branch of it is passed over even though every other codebase in it is
    /// on `dev`.
    #[test]
    fn only_dev_builds_of_the_installer_are_offered() {
        let image = read_build(BUILD, "x/").expect("a dev build");
        assert_eq!(image.channel, BUILDS);
        assert_eq!(image.version, "3 2026-09-17");
        assert_eq!(image.short(), "6f7cc4e");
        assert_eq!(image.bytes, 17_721_344);
        let off = BUILD.replace(
            r#""codebase": "installer", "branch": "dev""#,
            r#""codebase": "installer", "branch": "test-recovery""#,
        );
        assert_eq!(read_build(&off, "x/"), None);
    }

    /// The build's own number and day, which are outside the arrays.
    #[test]
    fn the_build_number_and_day_are_read() {
        assert_eq!(json::number(BUILD, "number"), Some(3));
        let day = json::string(BUILD, "timestamp").unwrap();
        assert_eq!(&day[..10], "2026-09-17");
    }

    /// A `}` or a `"` inside a value ends nothing. The build URL carries a `#` and
    /// slashes, and a scan that counted brackets without knowing about strings would
    /// cut the record short.
    #[test]
    fn punctuation_inside_values_does_not_end_a_record() {
        let awkward =
            r#"{ "files": [ { "path": "a/b}c\"d", "size": 7 }, { "path": "e", "size": 8 } ] }"#;
        let files = json::records(awkward, "files");
        assert_eq!(files.len(), 2, "{files:?}");
        assert_eq!(json::string(files[0], "path").unwrap(), "a/b}c\"d");
        assert_eq!(json::number(files[1], "size"), Some(8));
    }

    /// A key is a name followed by a colon. A revision that happens to contain the
    /// word "branch" is not one.
    #[test]
    fn a_value_that_looks_like_a_key_is_not_one() {
        let r = r#"{ "revision": "\"branch\": \"release\"", "branch": "dev" }"#;
        assert_eq!(json::string(r, "branch").unwrap(), "dev");
    }

    #[test]
    fn nothing_is_found_in_nothing() {
        assert!(json::records("", "files").is_empty());
        assert!(json::records("{}", "files").is_empty());
        assert_eq!(json::string("{}", "path"), None);
        assert_eq!(json::number("{}", "size"), None);
    }

    /// One file per channel, in the tmpfs, so switching back does not re-download
    /// and nothing has to be cleaned up; a channel id cannot climb out of /tmp.
    #[test]
    fn each_channel_has_its_own_file_in_tmp() {
        let nightly = image_path("nightly");
        assert_eq!(nightly, PathBuf::from("/tmp/flipctl-update-nightly.itb"));
        assert_ne!(nightly, image_path(BUILDS));
        assert_eq!(image_path("../../etc/x"), PathBuf::from("/tmp/flipctl-update-etcx.itb"));
    }

    #[test]
    fn the_channels_keep_the_order_of_the_images() {
        let on = |c: &str| Image { channel: c.into(), ..Image::default() };
        let images = [on("release"), on("nightly"), on("nightly"), on(BUILDS)];
        assert_eq!(channels(&images), ["release", "nightly", BUILDS]);
        assert_eq!(channel_label(BUILDS), "Build server");
    }

    /// Against the real servers, so `#[ignore]`: it needs the network. Run it with
    ///
    ///     cargo test -p flipper-ui --lib update:: -- --ignored --nocapture
    ///
    /// The only check that the directory and the manifests still have the shape the
    /// parsers assume, which is the thing that breaks without warning.
    #[test]
    #[ignore = "needs the update server and the build server"]
    fn the_servers_offer_installers() {
        let cdn = catalogue().expect("the directory's installers");
        assert!(channels(&cdn).iter().any(|c| c == "nightly"), "{cdn:#?}");
        assert!(cdn.iter().all(|i| i.url.ends_with("installer-falcon.itb")), "{cdn:#?}");
        assert!(cdn.iter().all(|i| i.sha256.len() == 64), "{cdn:#?}");
        let dev = builds(3).expect("dev builds");
        assert!(dev[0].url.starts_with(SERVER) && dev[0].bytes > 10_000_000, "{dev:#?}");
    }

    #[test]
    fn sizes_read_in_megabytes() {
        assert_eq!(megabytes(41_772_544), "40MB");
        assert_eq!(megabytes(0), "0MB");
    }

    /// Each channel's installer for this board, in the installer's channel order and
    /// newest first; another board's, and a version without one, are not offered.
    #[test]
    fn the_installers_are_the_boards_own() {
        let file = |kind: &str, target: &str, n: &str| {
            format!(
                r#"{{"url":"https://cdn/{n}/{target}/installer-falcon.itb","sha256":"s{n}","type":"{kind}","target":"{target}"}}"#
            )
        };
        let directory = format!(
            r#"{{"channels":[
 {{"id":"nightly","versions":[{{"version":"20261209","timestamp":20,"files":[{}]}},{{"version":"20261210","timestamp":30,"files":[{},{}]}}]}},
 {{"id":"release","versions":[{{"version":"0.1.0","timestamp":10,"files":[{}]}},{{"version":"bare","timestamp":40,"files":[{}]}}]}}]}}"#,
            file("installer", "flipper-one", "a"),
            file("installer", "evb", "b"),
            file("installer", "flipper-one", "c"),
            file("installer", "flipper-one", "d"),
            file("recovery", "flipper-one", "e"),
        );
        let got: Vec<(String, String, String)> =
            installers(&directory).into_iter().map(|i| (i.channel, i.version, i.sha256)).collect();
        let want = [
            ("release", "0.1.0", "sd"),
            ("nightly", "20261210", "sc"),
            ("nightly", "20261209", "sa"),
        ];
        let want: Vec<(String, String, String)> =
            want.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())).collect();
        assert_eq!(got, want);
        assert!(installers("").is_empty());
    }
}

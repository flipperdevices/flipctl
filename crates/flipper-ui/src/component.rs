//! The parts of the system outside the profiles: the boot menu, the recovery system
//! and the MCU's firmware. The Update Flipper OS screen brings them up to date after
//! the profiles, writing each where the installer does:
//!
//!   * the boot menu, `bootmenu-falcon.itb`, goes to the loader partition of the UFS,
//!     from its start. On UFS the boot ROM reads the bootloader from a boot LU, which
//!     leaves that partition to the menu.
//!   * the recovery system, `recovery-falcon.itb`, goes to the UFS logical unit
//!     provisioned for it, LU 3, from its start.
//!   * the MCU firmware, `<target>/flipperone-mcu-firmware.uf2`, is uploaded through
//!     the firmware upload class the `flipper-one-mcu-update` driver registers. The
//!     driver stages it in the MCU's spare slot and arms the switch to it, and the MCU
//!     boots it the next time the host restarts or powers off.
//!
//! Where they come from depends on the screen. Normally it is the update directory,
//! [`DIRECTORY`]: the screen's channel, its newest version, and in it the
//! file of each part's `type` for this board's `target`, with its sha256. Unlocked by
//! PTT, it is the newest `dev` build of each part's own builder on the build server,
//! as the installer reads them.
//!
//! What is on the machine is read from the machine: the bytes at the start of the
//! partition are hashed against the offered file's sha256, and the MCU's console says
//! which commit and branch it runs, which the offered image either carries or not.
//! The installer's `install` record in the metadata partition stays as it wrote it,
//! and each update is recorded beside it under `updates.<part>`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::update::{json, SERVER};

/// The update directory: channels, each with its versions, each with its files.
pub const DIRECTORY: &str = "https://cdn-update.flipper.net.flipp.dev/flipper-one/directory.json";

/// The board's `target` in the directory for the boot menu and recovery images.
const BOARD: &str = "flipper-one";

/// How far back to look for a build on the channel. The MCU builder publishes every
/// pull request too, so `dev` can be a few builds down.
const LOOK_BACK: usize = 25;

/// The firmware upload class device of the MCU update driver.
const MCU_CLASS: &str = "/sys/class/firmware/flipper-one-mcu";

/// The UART the MCU's command line is wired to, uart1, by its address: the tty
/// number depends on which other UARTs the device tree enables.
const MCU_CONSOLE_UART: &str = "27310000.serial";

/// The MCU console's speed, `UART_BAUD_RATE` in the firmware's `cli_uart.c`.
const MCU_CONSOLE_BAUD: &str = "1500000";

/// How long the driver gets to finish an upload. A backstop: it times out each phase
/// on its own, and an update takes about 25 s. Never cancelled, since an abort that
/// reaches the MCU during the erase has been seen to wedge its I2C link.
const MCU_DEADLINE: Duration = Duration::from_secs(180);

/// The recovery LU, `id = 3` in the installer's UFS provisioning.
const RECOVERY_LUN: u32 = 3;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Part {
    BootMenu,
    Recovery,
    Mcu,
}

impl Part {
    /// In the order they are written: the MCU last, as the installer does, so a run
    /// that fails earlier leaves its firmware alone.
    pub const ALL: [Part; 3] = [Part::BootMenu, Part::Recovery, Part::Mcu];

    pub fn label(self) -> &'static str {
        match self {
            Part::BootMenu => "Boot Menu",
            Part::Recovery => "Recovery",
            Part::Mcu => "MCU Firmware",
        }
    }

    /// What a run is doing while it is on this part.
    pub fn doing(self) -> &'static str {
        match self {
            Part::BootMenu => "Writing Boot Menu",
            Part::Recovery => "Writing Recovery",
            Part::Mcu => "Updating MCU Firmware",
        }
    }

    /// The installer's name for it in `components`, and so this one's in `updates`.
    pub fn key(self) -> &'static str {
        match self {
            Part::BootMenu => "boot-menu",
            Part::Recovery => "recovery",
            Part::Mcu => "mcu-firmware",
        }
    }

    fn builder(self) -> &'static str {
        match self {
            Part::BootMenu => "falcon-bootmenu",
            Part::Recovery => "falcon-recovery",
            Part::Mcu => "mcu-firmware",
        }
    }

    /// The file's `type` in the update directory.
    fn kind(self) -> &'static str {
        match self {
            Part::BootMenu => "boot-menu",
            Part::Recovery => "recovery",
            Part::Mcu => "mcu-firmware-uf2",
        }
    }

    /// The codebase whose branch is the channel and whose revision is the version.
    fn codebase(self) -> &'static str {
        match self {
            Part::BootMenu => "boot-menu",
            Part::Recovery => "recovery",
            Part::Mcu => "mcu-firmware",
        }
    }

    /// The file out of a build, for the MCU target `target`.
    fn file(self, target: &str) -> String {
        match self {
            Part::BootMenu => "flipper-one/bootmenu-falcon.itb".into(),
            Part::Recovery => "flipper-one/recovery-falcon.itb".into(),
            Part::Mcu => format!("{target}/flipperone-mcu-firmware.uf2"),
        }
    }

    fn download_path(self) -> PathBuf {
        let ext = if self == Part::Mcu { "uf2" } else { "itb" };
        PathBuf::from(format!("/tmp/flipctl-{}.{ext}", self.key()))
    }
}

/// Where a part goes on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    /// A block device written from its start, and how many bytes it holds.
    Block(String, u64),
    /// The MCU, and the firmware build target the driver names for this board.
    Mcu(String),
}

/// Where `part` goes, or None when this machine has nowhere for it: not UFS, no
/// recovery LU, or no MCU update driver.
fn target(part: Part) -> Option<Target> {
    match part {
        Part::BootMenu => {
            let (disk, kind) = crate::sysinfo::internal_disk()?;
            if kind != "UFS" {
                return None;
            }
            let (node, bytes) = partition(&disk, 1)?;
            Some(Target::Block(node, bytes))
        }
        Part::Recovery => {
            let disk = crate::sysinfo::ufs_lun_disk(RECOVERY_LUN)?;
            let name = disk.strip_prefix("/dev/")?;
            let bytes = sectors(&format!("/sys/class/block/{name}/size"))? * 512;
            Some(Target::Block(disk, bytes))
        }
        Part::Mcu => {
            let class = Path::new(MCU_CLASS);
            if !class.join("loading").exists() {
                return None;
            }
            let target = std::fs::read_to_string(class.join("device/target")).ok()?;
            let target = target.trim();
            (!target.is_empty()).then(|| Target::Mcu(target.to_string()))
        }
    }
}

/// Partition `index` of `disk`, as its node and size in bytes.
fn partition(disk: &str, index: u32) -> Option<(String, u64)> {
    let name = disk.strip_prefix("/dev/")?;
    std::fs::read_dir(format!("/sys/class/block/{name}")).ok()?.flatten().find_map(|e| {
        let n: u32 =
            std::fs::read_to_string(e.path().join("partition")).ok()?.trim().parse().ok()?;
        (n == index).then(|| {
            let bytes = sectors(&e.path().join("size").to_string_lossy()).unwrap_or(0) * 512;
            (format!("/dev/{}", e.file_name().to_string_lossy()), bytes)
        })
    })
}

fn sectors(path: &str) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Where the parts are offered from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The update directory's channel of this name.
    Directory(String),
    /// The build server, the newest build of each builder on this branch.
    Builders(String),
}

/// A channel of the update directory, as the installer lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirChannel {
    pub id: String,
    /// Newest first: each version, and the rootfs build its profiles are from.
    pub versions: Vec<(String, u32)>,
}

impl DirChannel {
    pub fn label(&self) -> String {
        channel_label(&self.id)
    }

    /// Whether a version of this channel has its profiles from rootfs build `build`.
    pub fn has(&self, build: u32) -> bool {
        self.versions.iter().any(|(_, b)| *b == build)
    }
}

/// The channels listed first, in the installer's order; the rest follow by name.
const CHANNEL_ORDER: [&str; 4] = ["release", "release-candidate", "nightly", "dev"];

/// A channel's label, as the installer makes it: `release-candidate` is
/// `Release candidate`.
pub fn channel_label(id: &str) -> String {
    let name = id.replace('-', " ");
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().collect::<String>() + chars.as_str())
}

/// An offer's channel as the panel shows it: a directory channel by its label, a
/// build server branch as it is.
pub fn branch_label(branch: &str) -> String {
    if CHANNEL_ORDER.contains(&branch) {
        channel_label(branch)
    } else {
        branch.to_string()
    }
}

/// Every channel of the directory, in the installer's order.
pub fn channels(directory: &str) -> Vec<DirChannel> {
    let mut out: Vec<DirChannel> = json::records(directory, "channels")
        .into_iter()
        .filter_map(|c| {
            let mut versions: Vec<(u64, String, u32)> = json::records(c, "versions")
                .into_iter()
                .filter_map(|v| {
                    let build = json::string(v, "profile_build")?.parse().ok()?;
                    Some((
                        json::number(v, "timestamp").unwrap_or(0),
                        json::string(v, "version")?,
                        build,
                    ))
                })
                .collect();
            versions.sort_by(|a, b| b.0.cmp(&a.0));
            let versions = versions.into_iter().map(|(_, v, b)| (v, b)).collect();
            Some(DirChannel { id: json::string(c, "id")?, versions })
        })
        .collect();
    out.sort_by(|a, b| channel_order(&a.id, &b.id));
    out
}

/// The installer's order of two channel ids: [`CHANNEL_ORDER`], then by name.
fn channel_order(a: &str, b: &str) -> std::cmp::Ordering {
    let rank =
        |id: &str| CHANNEL_ORDER.iter().position(|o| *o == id).unwrap_or(CHANNEL_ORDER.len());
    rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
}

/// Every installer image the directory offers this board: channel by channel in the
/// installer's order, each channel's versions newest first. The directory gives no
/// size, so `bytes` is 0 and a download's progress has no denominator.
pub fn installers(directory: &str) -> Vec<crate::update::Image> {
    let mut channels: Vec<(String, &str)> = json::records(directory, "channels")
        .into_iter()
        .filter_map(|c| Some((json::string(c, "id")?, c)))
        .collect();
    channels.sort_by(|a, b| channel_order(&a.0, &b.0));
    let mut out = Vec::new();
    for (id, channel) in channels {
        let mut versions = json::records(channel, "versions");
        versions.sort_by_key(|v| std::cmp::Reverse(json::number(v, "timestamp").unwrap_or(0)));
        for version in versions {
            let Some(file) = json::records(version, "files").into_iter().find(|f| {
                json::string(f, "type").as_deref() == Some("installer")
                    && json::string(f, "target").as_deref() == Some(BOARD)
            }) else {
                continue;
            };
            let (Some(name), Some(url)) =
                (json::string(version, "version"), json::string(file, "url"))
            else {
                continue;
            };
            out.push(crate::update::Image {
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

/// A file offered for a part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Build {
    /// What the row shows: the directory's version, or the builder's build number.
    pub version: String,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    /// The part's codebase's revision, when the source says it.
    pub revision: Option<String>,
    /// What the metadata partition records of it.
    record: String,
}

/// The newest version of `channel` in the directory, as its text. Newest by its
/// timestamp rather than by its place in the list.
fn newest_version<'a>(directory: &'a str, channel: &str) -> Option<&'a str> {
    let channels = json::records(directory, "channels");
    let ours = channels.into_iter().find(|c| json::string(c, "id").as_deref() == Some(channel))?;
    json::records(ours, "versions")
        .into_iter()
        .max_by_key(|v| json::number(v, "timestamp").unwrap_or(0))
}

/// `part`'s file in a directory version, for MCU target `target`.
fn from_directory(part: Part, version: &str, channel: &str, target: &str) -> Option<Build> {
    let board = if part == Part::Mcu { target } else { BOARD };
    let file = json::records(version, "files").into_iter().find(|f| {
        json::string(f, "type").as_deref() == Some(part.kind())
            && json::string(f, "target").as_deref() == Some(board)
    })?;
    let name = json::string(version, "version")?;
    let url = json::string(file, "url")?;
    let sha256 = json::string(file, "sha256").unwrap_or_default();
    let record = format!(
        r#"{{"channel":"{channel}","version":"{name}","url":"{url}","sha256":"{sha256}"}}"#
    );
    Some(Build { version: name, url, bytes: 0, sha256, revision: None, record })
}

/// One build's manifest, as a build of `part` on `branch`, or nothing when it is on
/// another branch or did not publish the file.
fn read_build(part: Part, manifest: &str, dir: &str, branch: &str, target: &str) -> Option<Build> {
    let stamps = json::records(manifest, "sourcestamps");
    let stamp = stamps
        .iter()
        .find(|r| json::string(r, "codebase").as_deref() == Some(part.codebase()))
        .filter(|r| json::string(r, "branch").as_deref() == Some(branch))?;
    let path = part.file(target);
    let file = json::records(manifest, "files")
        .into_iter()
        .find(|r| json::string(r, "path").as_deref() == Some(path.as_str()))?;
    let build = json::object(manifest, "build")?;
    Some(Build {
        version: json::number(build, "number")?.to_string(),
        url: format!("{SERVER}/{}/{dir}{path}", part.builder()),
        bytes: json::number(file, "size").unwrap_or(0),
        sha256: json::string(file, "sha256").unwrap_or_default(),
        revision: json::string(stamp, "revision"),
        record: format!(r#"{{"build":{build},"sourcestamps":[{}]}}"#, stamps.join(",")),
    })
}

/// The newest build of `part` on `branch`.
fn newest(part: Part, branch: &str, target: &str) -> Result<Option<Build>, String> {
    let server = |_| "the build server did not answer".to_string();
    let listing =
        crate::fetch::get(&format!("{SERVER}/{}/manifest.json", part.builder())).map_err(server)?;
    let mut dirs: Vec<(String, String)> = json::records(&listing, "directories")
        .iter()
        .filter_map(|r| Some((json::string(r, "mtime")?, json::string(r, "name")?)))
        .collect();
    // ISO 8601 in UTC, so they sort as text.
    dirs.sort();
    dirs.reverse();
    for (_, dir) in dirs.iter().take(LOOK_BACK) {
        let url = format!("{SERVER}/{}/{dir}manifest.json", part.builder());
        let Ok(manifest) = crate::fetch::get(&url) else { continue };
        if let Some(build) = read_build(part, &manifest, dir, branch, target) {
            return Ok(Some(build));
        }
    }
    Ok(None)
}

/// Where a part stands against its channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Not read yet.
    Checking,
    /// This machine has nowhere to put it.
    Absent,
    /// Nothing to offer: no build on the channel, or the server did not answer.
    Unknown(String),
    Current,
    /// Newer than what is there, or what is there could not be read.
    Offer(Build),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub part: Part,
    pub state: State,
}

impl Status {
    pub fn checking(part: Part) -> Self {
        Self { part, state: State::Checking }
    }

    /// The row's right-hand side.
    pub fn value(&self) -> String {
        match &self.state {
            State::Checking => "..".into(),
            State::Absent | State::Unknown(_) => "-".into(),
            State::Current => "Up to date".into(),
            State::Offer(b) => b.version.clone(),
        }
    }

    pub fn offer(&self) -> Option<&Build> {
        match &self.state {
            State::Offer(b) => Some(b),
            _ => None,
        }
    }
}

/// The parts `statuses` offers something newer for, each with what it offers.
pub fn pending(statuses: &[Status]) -> Vec<(Part, Build)> {
    statuses.iter().filter_map(|s| Some((s.part, s.offer()?.clone()))).collect()
}

/// Read where every part stands against `source`, a thread per part once the update
/// directory is read. Each status arrives on the receiver as its part is read.
pub fn spawn_checks(source: Source) -> std::sync::mpsc::Receiver<Status> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("part-check".into()).spawn(move || {
        let directory = match source {
            Source::Directory(_) => directory(),
            Source::Builders(_) => String::new(),
        };
        let directory = std::sync::Arc::new(directory);
        for part in Part::ALL {
            let (tx, source, directory) = (tx.clone(), source.clone(), directory.clone());
            let _ = std::thread::Builder::new().name("part-check".into()).spawn(move || {
                let _ = tx.send(check(part, &source, &directory));
            });
        }
    });
    rx
}

/// The update directory, read once for every part. Empty when it did not answer,
/// which every part then says.
pub fn directory() -> String {
    crate::fetch::get(DIRECTORY).unwrap_or_default()
}

/// What `source` offers for `part`, for MCU target `target`. `directory` is the
/// update directory's text, read once by the caller.
fn offered(part: Part, source: &Source, directory: &str, target: &str) -> Result<Build, String> {
    match source {
        Source::Directory(channel) => {
            if directory.is_empty() {
                return Err("the update server did not answer".into());
            }
            let version = newest_version(directory, channel)
                .ok_or_else(|| format!("nothing on {channel}"))?;
            let mut build = from_directory(part, version, channel, target)
                .ok_or_else(|| format!("not on {channel}"))?;
            build.bytes = content_length(&build.url).unwrap_or(0);
            Ok(build)
        }
        Source::Builders(branch) => {
            newest(part, branch, target)?.ok_or_else(|| format!("no {branch} build"))
        }
    }
}

/// Read where `part` stands against `source`. Blocks on the network and on reading
/// the part back: call it from a thread.
pub fn check(part: Part, source: &Source, directory: &str) -> Status {
    let state = match target(part) {
        None => State::Absent,
        Some(target) if !updatable(&target) => State::Unknown("no I2C updater".into()),
        Some(target) => {
            let board = match &target {
                Target::Mcu(t) => t.as_str(),
                Target::Block(..) => "",
            };
            match offered(part, source, directory, board) {
                Err(e) => State::Unknown(e),
                Ok(build) if is_current(part, &target, &build) => State::Current,
                Ok(build) => State::Offer(build),
            }
        }
    };
    Status { part, state }
}

/// Whether the MCU's running firmware takes an image over I2C. One that does not,
/// such as the first release, makes the driver answer EOPNOTSUPP and refuse the
/// upload, so it is updated over USB instead.
fn updatable(target: &Target) -> bool {
    match target {
        Target::Block(..) => true,
        Target::Mcu(_) => std::fs::read_to_string(Path::new(MCU_CLASS).join("device/boot_slot"))
            .map_or_else(|e| e.kind() != std::io::ErrorKind::Unsupported, |_| true),
    }
}

/// A file's size as the server states it, for what a check reads back.
fn content_length(url: &str) -> Option<u64> {
    let out = std::process::Command::new("curl")
        .args(["-fsSIL", "--max-time", "20", url])
        .output()
        .ok()?;
    // After redirects the last header block is the file's.
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .filter_map(|(_, v)| v.trim().parse().ok())
        .last()
}

fn is_current(part: Part, target: &Target, build: &Build) -> bool {
    match target {
        Target::Block(node, _) => {
            !build.sha256.is_empty()
                && build.bytes > 0
                && digest(node, build.bytes).is_some_and(|d| d.eq_ignore_ascii_case(&build.sha256))
        }
        Target::Mcu(_) => {
            let Some(running) = mcu_build() else { return false };
            match &build.revision {
                Some(revision) => same_commit(&running.0, revision),
                // The image carries the build info `device_info` reports, the commit
                // and branch together, so the one running either is in it or is not.
                None => image_carries(part, build, &running),
            }
        }
    }
}

/// Whether the offered MCU image is the build `running`, its commit and branch.
fn image_carries(part: Part, build: &Build, running: &(String, String)) -> bool {
    let to = part.download_path();
    let mut ok = false;
    crate::fetch::download(&build.url, build.bytes, &build.sha256, &to, |p| {
        ok = matches!(p, crate::fetch::Progress::Ready(_))
    });
    let image = if ok { std::fs::read(&to).unwrap_or_default() } else { Vec::new() };
    let _ = std::fs::remove_file(&to);
    carries(&uf2_payload(&image), &running.0, &running.1)
}

/// Whether `image` holds `commit` and then `branch`, each a C string. The strings are
/// 4-byte aligned, so up to three more NULs may pad the commit before the branch.
fn carries(image: &[u8], commit: &str, branch: &str) -> bool {
    let head = format!("{commit}\0").into_bytes();
    let tail = format!("{branch}\0").into_bytes();
    !commit.is_empty()
        && (0..image.len()).filter(|&i| image[i..].starts_with(&head)).any(|i| {
            let rest = &image[i + head.len()..];
            let pad = rest.iter().take(3).take_while(|&&b| b == 0).count();
            rest[pad..].starts_with(&tail)
        })
}

/// The bytes a UF2 container carries, its 512-byte blocks' payloads in order.
fn uf2_payload(uf2: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(uf2.len() / 2);
    for block in uf2.chunks_exact(512) {
        let len = u32::from_le_bytes([block[16], block[17], block[18], block[19]]) as usize;
        out.extend_from_slice(&block[32..32 + len.min(476)]);
    }
    out
}

/// A short commit from the MCU against a build's full revision.
fn same_commit(short: &str, full: &str) -> bool {
    short.len() >= 7 && full.starts_with(short)
}

/// The sha256 of the first `bytes` of `node`, read past the page cache so a check
/// after a write sees the device and not what was just handed to it.
fn digest(node: &str, bytes: u64) -> Option<String> {
    let out = crate::boot::sudo(&["sh", "-c", &digest_script(node, bytes)])?;
    out.split_whitespace().next().map(str::to_string)
}

/// A direct read fails with EINVAL on a last read shorter than `bs`, even one on a
/// whole 4 KiB block, so it reads whole MiBs and cuts back to the image's length.
fn digest_script(node: &str, bytes: u64) -> String {
    let blocks = bytes.div_ceil(1 << 20);
    format!(
        "dd if={node} bs=1M iflag=direct count={blocks} status=none \
         | head -c {bytes} | sha256sum"
    )
}

/// The tty of the MCU's console, when the device tree enables its UART.
fn mcu_console() -> Option<String> {
    std::fs::read_dir("/sys/class/tty").ok()?.flatten().find_map(|e| {
        let dev = std::fs::canonicalize(e.path().join("device")).ok()?;
        dev.to_string_lossy()
            .contains(MCU_CONSOLE_UART)
            .then(|| format!("/dev/{}", e.file_name().to_string_lossy()))
    })
}

/// The commit and branch the MCU runs, as its console's `device_info` reports them.
pub fn mcu_build() -> Option<(String, String)> {
    let tty = mcu_console()?;
    // The reply is read on the descriptor the command went out on, opened first, so
    // nothing it says arrives before somebody is reading.
    let script = format!(
        "stty -F {tty} {MCU_CONSOLE_BAUD} raw -echo cs8 -cstopb -parenb clocal -crtscts \
         && exec 3<>{tty} && printf '\\rdevice_info\\r' >&3 && timeout 1 cat <&3; true"
    );
    parse_build(&crate::boot::sudo(&["sh", "-c", &script])?)
}

/// `rp2350_firmware_commit` and `rp2350_firmware_branch` out of `device_info`.
fn parse_build(text: &str) -> Option<(String, String)> {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == name).then(|| value.trim().to_string())
        })
    };
    Some((field("rp2350_firmware_commit")?, field("rp2350_firmware_branch").unwrap_or_default()))
}

/// Download `build` of `part` and write it, reporting percent and step as it goes.
/// Returns what the screen says of it once done.
pub fn apply(part: Part, build: &Build, say: &mut dyn FnMut(u8, String)) -> Result<String, String> {
    let target = target(part).ok_or("nowhere to write it")?;
    let to = part.download_path();
    let mut failed = None;
    crate::fetch::download(&build.url, build.bytes, &build.sha256, &to, |p| match p {
        crate::fetch::Progress::Fetching(got, total) if total > 0 => {
            say((got.min(total) * 50 / total) as u8, part.doing().into())
        }
        crate::fetch::Progress::Failed(e) => failed = Some(e),
        _ => {}
    });
    if let Some(e) = failed {
        return Err(e);
    }
    say(50, part.doing().into());
    let written = match &target {
        Target::Block(node, capacity) => write_block(&to, node, *capacity, build),
        Target::Mcu(_) => upload_mcu(&to, &mut |pct| say(50 + pct / 2, part.doing().into())),
    };
    let _ = std::fs::remove_file(&to);
    written?;
    record(part, build);
    Ok(format!("{} at {}", part.label(), build.version))
}

fn write_block(file: &Path, node: &str, capacity: u64, build: &Build) -> Result<(), String> {
    let bytes = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    if bytes > capacity {
        return Err(format!("{} does not fit", crate::fetch::megabytes(bytes)));
    }
    let file = file.to_string_lossy();
    let ok = crate::boot::tool(&[
        "dd",
        &format!("if={file}"),
        &format!("of={node}"),
        "bs=1M",
        "conv=fsync",
        "status=none",
    ])
    .status()
    .is_ok_and(|s| s.success());
    if !ok {
        return Err(format!("cannot write {node}"));
    }
    if !build.sha256.is_empty()
        && !digest(node, bytes).is_some_and(|d| d.eq_ignore_ascii_case(&build.sha256))
    {
        return Err("what was written does not read back".into());
    }
    Ok(())
}

/// Hand the image to the driver and wait for it, reporting percent done.
fn upload_mcu(file: &Path, say: &mut dyn FnMut(u8)) -> Result<(), String> {
    let class = Path::new(MCU_CLASS);
    let read = |name: &str| {
        std::fs::read_to_string(class.join(name)).map(|s| s.trim().to_string()).unwrap_or_default()
    };
    if read("status") != "idle" {
        return Err(format!("the MCU is {}", read("status")));
    }
    let bytes = std::fs::metadata(file).map_err(|e| e.to_string())?.len().max(1);
    // An image that never reached the driver whole is dropped with -1 rather than
    // handed over with 0.
    let script = format!(
        "echo 1 > {c}/loading && cat {f} > {c}/data && echo 0 > {c}/loading \
         || {{ echo -1 > {c}/loading; exit 1; }}",
        c = MCU_CLASS,
        f = file.to_string_lossy()
    );
    if crate::boot::sudo(&["sh", "-c", &script]).is_none() {
        return Err("the driver did not take the image".into());
    }
    let start = Instant::now();
    loop {
        let status = read("status");
        if status == "idle" {
            break;
        }
        if start.elapsed() > MCU_DEADLINE {
            return Err(format!("still {status}"));
        }
        // Only the transfer has a size left: the erase before it and the check
        // after it say nothing of how far they are.
        if status == "transferring" {
            if let Ok(left) = read("remaining_size").parse::<u64>() {
                say(((bytes - left.min(bytes)) * 100 / bytes) as u8);
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    // `<status the update had reached>:<what went wrong>`.
    match read("error") {
        e if e.is_empty() => Ok(()),
        e => Err(e.split_once(':').map_or(e.clone(), |(at, why)| format!("{why} while {at}"))),
    }
}

/// Add the build to the metadata partition's `updates`, beside the install record.
/// The part is written by now, so a record that fails is logged and not a failure.
fn record(part: Part, build: &Build) {
    let key = format!("updates.{}", part.key());
    if crate::boot::sudo(&["flipmeta", "set", "--json", &key, &build.record]).is_none() {
        eprintln!("component: cannot record {key} in the metadata partition");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A falcon-bootmenu build's manifest, cut down from the server's.
    const BOOTMENU: &str = r#"{
 "build": { "builder": "falcon-bootmenu", "number": 84, "timestamp": "2026-12-06T03:18:53Z" },
 "sourcestamps": [
  { "codebase": "boot-menu", "branch": "dev", "revision": "a08eb00633444c10" },
  { "codebase": "flipctl", "branch": "dev", "revision": "87e062a0493257e1" }
 ],
 "files": [
  { "path": "evb/bootmenu-falcon.itb", "size": 1, "sha256": "aa" },
  { "path": "flipper-one/bootmenu-falcon.itb", "size": 19785216, "sha256": "bb" }
 ]
}"#;

    const MCU: &str = r#"{
 "build": { "builder": "mcu-firmware", "number": 786 },
 "sourcestamps": [ { "codebase": "mcu-firmware", "branch": "dev", "revision": "61fa612c0ffee" } ],
 "files": [
  { "path": "f1/flipperone-mcu-firmware.uf2", "size": 1249280, "sha256": "f1" },
  { "path": "f2/flipperone-mcu-firmware.uf2", "size": 1249280, "sha256": "f2" }
 ]
}"#;

    /// The update directory, cut down: two channels, the newer nightly listed second,
    /// and files whose `details` nest an object.
    const DIRECTORY: &str = r#"{"channels":[
 {"id":"release","title":"Stable","versions":[{"version":"0.1.0","timestamp":10,"files":[
  {"url":"https://cdn/release/0.1.0-9/boot-menu/flipper-one/bootmenu-falcon.itb","sha256":"r1","type":"boot-menu","target":"flipper-one"}]}]},
 {"id":"nightly","title":"Nightly","versions":[
  {"version":"20261206-71d7136","timestamp":20,"files":[
   {"url":"https://cdn/n/6/boot-menu/flipper-one/bootmenu-falcon.itb","sha256":"n6","type":"boot-menu","target":"flipper-one"}]},
  {"version":"20261207-71d7136","timestamp":30,"files":[
   {"url":"https://cdn/n/7/boot-menu/evb/bootmenu-falcon.itb","sha256":"e7","type":"boot-menu","target":"evb"},
   {"url":"https://cdn/n/7/boot-menu/flipper-one/bootmenu-falcon.itb","sha256":"n7","type":"boot-menu","target":"flipper-one"},
   {"url":"https://cdn/n/7/mcu/f2/flipperone-mcu-firmware.uf2","sha256":"m7","type":"mcu-firmware-uf2","target":"f2","details":{"build_type":"release"}},
   {"url":"https://cdn/n/7/recovery/flipper-one/recovery-falcon.itb","sha256":"v7","type":"recovery","target":"flipper-one"}]}]}
]}"#;

    #[test]
    fn the_newest_version_of_the_channel_is_offered() {
        let version = newest_version(DIRECTORY, "nightly").unwrap();
        let b = from_directory(Part::BootMenu, version, "nightly", "f2").unwrap();
        assert_eq!(b.version, "20261207-71d7136");
        assert_eq!(b.sha256, "n7");
        assert!(b.url.ends_with("/n/7/boot-menu/flipper-one/bootmenu-falcon.itb"), "{}", b.url);
        assert_eq!(b.revision, None);
        let r = from_directory(Part::Recovery, version, "nightly", "f2").unwrap();
        assert_eq!(r.sha256, "v7");
    }

    #[test]
    fn the_mcu_file_is_the_boards_target_in_the_directory() {
        let version = newest_version(DIRECTORY, "nightly").unwrap();
        assert_eq!(from_directory(Part::Mcu, version, "nightly", "f2").unwrap().sha256, "m7");
        assert!(from_directory(Part::Mcu, version, "nightly", "f1").is_none());
    }

    #[test]
    fn each_channel_offers_its_own() {
        let version = newest_version(DIRECTORY, "release").unwrap();
        let b = from_directory(Part::BootMenu, version, "release", "f2").unwrap();
        assert_eq!((b.version.as_str(), b.sha256.as_str()), ("0.1.0", "r1"));
        assert!(from_directory(Part::Recovery, version, "release", "f2").is_none());
        assert!(newest_version(DIRECTORY, "dev").is_none());
    }

    /// The channels in the installer's order whatever the directory's, each version
    /// with the rootfs build of its profile packs, newest first.
    #[test]
    fn the_channels_are_the_installers() {
        let pack = |b: &str| {
            format!(
                r#"{{"type":"profile-pack","details":{{"profile":"Basic","profile_build":"{b}"}}}}"#
            )
        };
        let directory = format!(
            r#"{{"channels":[
 {{"id":"nightly","versions":[{{"version":"20261209","timestamp":20,"files":[{}]}},{{"version":"20261210","timestamp":30,"files":[{}]}}]}},
 {{"id":"zz","versions":[]}},
 {{"id":"dev","versions":[{{"version":"bare","timestamp":5,"files":[]}}]}},
 {{"id":"release-candidate","versions":[{{"version":"0.2.0-rc2","timestamp":40,"files":[{}]}}]}},
 {{"id":"release","versions":[{{"version":"0.1.0","timestamp":10,"files":[{}]}}]}}]}}"#,
            pack("1531"),
            pack("1555"),
            pack("1555"),
            pack("1371")
        );
        let all = channels(&directory);
        let ids: Vec<&str> = all.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["release", "release-candidate", "nightly", "dev", "zz"]);
        assert_eq!(all[1].label(), "Release candidate");
        assert_eq!(all[1].versions, [("0.2.0-rc2".to_string(), 1555)]);
        assert_eq!(all[2].versions.iter().map(|v| v.1).collect::<Vec<_>>(), [1555, 1531]);
        assert!(all[2].has(1531) && !all[2].has(1371));
        assert!(all[3].versions.is_empty(), "a version with no profile packs has no build");
        assert!(channels("").is_empty());
    }

    /// Each channel's installer for this board, in the installer's channel order and
    /// newest first; another board's, and a version without one, are not offered.
    #[test]
    fn a_channel_reads_as_its_label_and_a_branch_as_it_is() {
        assert_eq!(branch_label("nightly"), "Nightly");
        assert_eq!(branch_label("release-candidate"), "Release candidate");
        assert_eq!(branch_label("refs/pull/242/head"), "refs/pull/242/head");
        assert_eq!(branch_label("profile-rename"), "profile-rename");
    }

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

    /// What is recorded of a directory version reads as JSON naming it.
    #[test]
    fn a_directory_record_names_the_version() {
        let version = newest_version(DIRECTORY, "nightly").unwrap();
        let b = from_directory(Part::BootMenu, version, "nightly", "f2").unwrap();
        assert_eq!(json::string(&b.record, "version").as_deref(), Some("20261207-71d7136"));
        assert_eq!(json::string(&b.record, "channel").as_deref(), Some("nightly"));
        assert_eq!(json::string(&b.record, "sha256").as_deref(), Some("n7"));
    }

    #[test]
    fn the_boards_file_is_read_out_of_a_build() {
        let b = read_build(Part::BootMenu, BOOTMENU, "x=1/", "dev", "").unwrap();
        assert_eq!(b.version, "84");
        assert_eq!(b.bytes, 19_785_216);
        assert_eq!(b.sha256, "bb");
        assert_eq!(b.revision.as_deref(), Some("a08eb00633444c10"));
        assert_eq!(b.url, format!("{SERVER}/falcon-bootmenu/x=1/flipper-one/bootmenu-falcon.itb"));
        let number = json::object(&b.record, "build").and_then(|b| json::number(b, "number"));
        assert_eq!(number, Some(84));
        assert_eq!(json::records(&b.record, "sourcestamps").len(), 2);
    }

    #[test]
    fn another_branch_is_not_on_the_channel() {
        assert!(read_build(Part::BootMenu, BOOTMENU, "x/", "release", "").is_none());
    }

    #[test]
    fn the_mcu_image_is_the_boards_target() {
        let b = read_build(Part::Mcu, MCU, "m/", "dev", "f2").unwrap();
        assert_eq!(b.sha256, "f2");
        assert!(b.url.ends_with("/m/f2/flipperone-mcu-firmware.uf2"), "{}", b.url);
        assert!(read_build(Part::Mcu, MCU, "m/", "dev", "f3").is_none());
    }

    #[test]
    fn the_build_is_read_out_of_device_info() {
        let said = "\r\ncontrol>: device_info\r\nname                          : Flipper One\r\n\
                    rp2350_firmware_commit        : 61fa612\r\nrp2350_firmware_branch : dev\r\n";
        assert_eq!(parse_build(said), Some(("61fa612".into(), "dev".into())));
        assert_eq!(parse_build("control>: "), None);
        assert!(same_commit("61fa612", "61fa612c0ffee"));
        assert!(!same_commit("61fa61", "61fa612c0ffee"));
        assert!(!same_commit("", "61fa612c0ffee"));
    }

    /// A UF2 block's payload is at 32, its length at 16; what lies past the length
    /// is padding and not part of the image.
    #[test]
    fn a_uf2_is_read_as_its_payloads() {
        let block = |payload: &[u8]| {
            let mut b = vec![0xeeu8; 512];
            b[16..20].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            b[32..32 + payload.len()].copy_from_slice(payload);
            b
        };
        let uf2 = [block(b"61fa6"), block(b"12\0dev\0")].concat();
        let image = uf2_payload(&uf2);
        assert_eq!(image, b"61fa612\0dev\0");
        assert!(carries(&image, "61fa612", "dev"));
    }

    /// As the images lay them out: an eight-character commit is padded to the next
    /// four bytes, a seven-character one is not.
    #[test]
    fn the_image_carries_the_build_past_its_padding() {
        let rc = b"complete\0\0\0\0ed8ef07c\0\0\0\x000.2.0-rc3\0\0\x002026-12-11\0";
        assert!(carries(rc, "ed8ef07c", "0.2.0-rc3"));
        assert!(!carries(rc, "ed8ef07c", "dev"));
        assert!(!carries(rc, "51570a6c", "0.2.0-rc3"));
        assert!(carries(b"61fa612\0dev\x002026-12-04\0", "61fa612", "dev"));
        assert!(!carries(b"ed8ef07c\0\0\0\0", "", ""));
    }

    #[test]
    fn the_row_says_where_a_part_stands() {
        let s = |state| Status { part: Part::BootMenu, state };
        let b = Build { version: "20261207-71d7136".into(), ..Default::default() };
        assert_eq!(s(State::Offer(b)).value(), "20261207-71d7136");
        assert_eq!(s(State::Current).value(), "Up to date");
        assert_eq!(s(State::Unknown("x".into())).value(), "-");
        assert_eq!(s(State::Checking).value(), "..");
    }

    /// Against the real update server, so `#[ignore]`: it needs the network. The only
    /// check that the directory still has the shape read above.
    ///
    ///     cargo test -p flipper-ui --lib component:: -- --ignored --nocapture
    #[test]
    #[ignore = "needs the update server"]
    fn the_directory_offers_every_part_on_nightly() {
        let directory = directory();
        let version = newest_version(&directory, "nightly").expect("a nightly");
        for part in Part::ALL {
            let b = from_directory(part, version, "nightly", "f2").expect("the part");
            println!("{part:?} {} {}", b.version, b.url);
            assert_eq!(b.sha256.len(), 64, "{part:?}");
            assert!(content_length(&b.url).is_some_and(|n| n > 0), "{part:?}");
        }
    }

    /// A direct read of a boot menu image's exact length, 4 KiB aligned or not, fails
    /// with EINVAL at its last, short read.
    #[test]
    fn a_read_back_ends_on_a_whole_block() {
        let script = digest_script("/dev/sda1", 19_832_320);
        assert!(script.contains("count=19 "), "{script}");
        assert!(script.contains("head -c 19832320 "), "{script}");
        assert!(!script.contains("count_bytes"), "{script}");
        assert!(digest_script("/dev/sdd", 52_428_800).contains("count=50 "));
    }

    #[test]
    fn the_mcu_goes_last() {
        assert_eq!(Part::ALL.last(), Some(&Part::Mcu));
    }
}

//! Bootable profiles and the entries that boot them.
//!
//! A row is a profile: a btrfs subvolume the device can boot into, as `list-profiles`
//! reports it. Each carries its boot entries, the files under /boot/loader/entries
//! that name a kernel, an initrd, a command line and the device tree overlays -- one
//! per kernel installed in it, in boot order, so a profile's first entry is the kernel
//! it boots.
//!
//! **What boots is the first entry.** Nothing records a choice anywhere else: no
//! marker, no pin. Entries are sorted, and the first one wins, so marking a profile or
//! choosing a kernel means writing digits into an entry's `sort-key` -- which is
//! `set-boot-order`'s job, never this module's. See `order` for the rule, which
//! `libs/flipper-blsname.sh` implements in shell against the same fields.
//!
//! None of this has a kernel interface to read instead: the subvolume layout and the
//! boot order are conventions of this image, not facts the kernel exposes.
//!
//! Nothing here writes. Renaming, cloning, deleting and factory-resetting a
//! profile are the destructive half of the boot menu and are deliberately absent
//! until they have somewhere safe to be tested.

pub use flipper_data::boot::*;

use std::io::Write;
use std::process::Stdio;

use crate::cmd::{output, sudo, tool, which};

/// A boot entry as its own file states it, before the profile it names is looked up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conf {
    /// The file's name without its boot counter or `.conf`.
    pub id: String,
    /// The subvolume its command line mounts, from `rootflags=subvol=`.
    pub subvol: String,
    pub version: String,
    pub short: String,
    /// The `sort-key` line, verbatim.
    pub key: String,
    /// Tries left, from the counter in the file name; None when it carries none.
    pub tries: Option<u32>,
    pub system: Vec<String>,
    pub user: Vec<String>,
    /// The `devicetreedir` line, verbatim: where this entry's trees and overlays are,
    /// written as the loader sees them.
    pub dtdir: String,
    /// The `options` line, verbatim.
    pub options: String,
    /// When the file was written, in seconds since the epoch, or 0 when unknown, and
    /// the file's own name. Both are tiebreaks in the order; see `order`.
    pub at: u64,
    pub file: String,
}

impl Conf {
    /// This conf as an entry.
    fn entry(&self) -> Entry {
        Entry {
            id: self.id.clone(),
            version: self.version.clone(),
            short: self.short.clone(),
            key: self.key.clone(),
            tries: self.tries,
            system: self.system.clone(),
            user: self.user.clone(),
            dtdir: self.dtdir.clone(),
            file: self.file.clone(),
            options: self.options.clone(),
            at: self.at,
        }
    }
}

/// Sort entries into boot order: the first one is what boots.
///
/// Takes references so a caller can order a selection out of one drive's confs without
/// copying them, which is what `listing` does per profile.
///
/// The rule, which `libs/flipper-blsname.sh` implements in shell against the same
/// fields, and which the BLS spec is the source of except where noted:
///
/// 1. an entry with no tries left sorts after everything else
/// 2. then by `sort-key`, ascending
/// 3. then by kernel version, descending, as far as a version compares: the numbers
///    before the first dash. What follows them is a git-describe suffix that does not
///    compare, `7.2.0-00249-g26619ffca0bd` against `7.2.0-ga0d2d145deeb` having no
///    answer in either direction
/// 4. then newest file first, which is what separates two builds of one version, and
///    the fact that answers "the one just put on"
/// 5. then by file name, descending, which is the spec's own last resort
pub fn sort_confs(confs: &mut [&Conf]) {
    confs.sort_by_key(|c| order(c));
}

/// One entry's place in the boot order, comparable against another's.
type Order = (
    bool,
    String,
    std::cmp::Reverse<(u32, u32, u32)>,
    std::cmp::Reverse<u64>,
    std::cmp::Reverse<String>,
);

/// One entry's place in that order, as a sort key.
fn order(c: &Conf) -> Order {
    (
        c.tries == Some(0),
        c.key.clone(),
        std::cmp::Reverse(version_rank(&c.version)),
        std::cmp::Reverse(c.at),
        std::cmp::Reverse(c.file.clone()),
    )
}

/// Whether this machine has a boot menu at all.
///
/// `list-profiles` is the Flipper's own helper; a machine without it has no btrfs
/// profiles to boot into, so the menu entry and the idle screen's profile line are
/// hidden rather than shown empty.
///
/// A lookup, not a run: answering by executing the helper would cost a process and a
/// sudo prompt on every screen that asks. Answered once and remembered, because a
/// helper does not appear halfway through a session and the caller asks per frame.
///
/// Our own PATH plus the administration directories, because the listing goes through
/// sudo and sudo resolves it against secure_path. A service's PATH routinely leaves
/// the sbin directories out, and the helper is installed in one of them, so looking
/// only where we would find it ourselves reports a machine with no profiles at all
/// while `sudo list-profiles` would have answered.
pub fn available() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| which("list-profiles").is_some())
}

/// The partition type every filesystem of ours carries: the Discoverable Partitions
/// Spec's Linux root for arm64.
const ROOT_TYPE: &str = "b921b045-1df0-41c3-af44-4c6f280d3fae";

/// A filesystem that can hold profiles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Store {
    /// The partition, e.g. `/dev/sda3` or `/dev/mmcblk0p3`.
    pub dev: String,
    /// The whole drive it is a partition of, e.g. `/dev/sda`.
    pub disk: String,
    /// What it is sitting on.
    pub medium: Medium,
    /// What to call that on screen: UFS, eMMC, SD, USB, NVMe, SATA.
    pub kind: &'static str,
    /// The filesystem this system booted from.
    pub booted: bool,
}

/// What a block device is, from what sysfs says about it.
///
/// `lsblk` reports the chain of subsystems a device hangs off and its transport, both
/// read out of sysfs, and that is what tells these apart. Measured on the device: UFS
/// reports **no** transport at all and only its controller (`...ufshc...`) in the path,
/// while an SD card reports `mmc`. So neither the transport alone nor the name alone is
/// enough, and the removable-media flag is worse than useless: an SD card sets `RM=0`.
///
/// mmc covers both a card and soldered eMMC, which are opposite answers to "is this the
/// machine or something I put in", so the card's own `type` file decides: `SD` for a
/// card, `MMC` for eMMC.
/// What it is, and what to call it on screen.
///
/// No lsblk column ever says UFS: the internal storage looks like plain SCSI on a
/// platform bus, model `BWU2A0516B064G`, with an empty transport. Its controller is
/// the only thing that names it, so the answer comes from the device's sysfs path.
fn classify(subsystems: &str, tran: &str, disk: &str, hotplug: bool) -> (Medium, &'static str) {
    let has = |what: &str| subsystems.split(':').any(|s| s == what);
    if has("usb") {
        return (Medium::Usb, "USB");
    }
    if tran == "nvme" || has("nvme") {
        return (Medium::Ssd, "NVMe");
    }
    if tran == "sata" || has("ata") {
        return (Medium::Ssd, "SATA");
    }
    if tran == "mmc" || has("mmc") {
        // A card and soldered eMMC are opposite answers to "is this the machine or
        // something I put in", and mmc covers both, so the card's own type decides.
        let kind = std::fs::read_to_string(format!("/sys/block/{disk}/device/type"))
            .unwrap_or_default()
            .trim()
            .to_string();
        return if kind == "MMC" { (Medium::Internal, "eMMC") } else { (Medium::Sd, "SD") };
    }
    // The controller, for the buses lsblk does not name.
    let path = std::fs::canonicalize(format!("/sys/block/{disk}"))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if path.contains("ufshc") || path.contains("ufs") {
        return (Medium::Internal, "UFS");
    }
    // Nothing recognisable. Hotplug is the last clue: something that can be unplugged
    // is not the machine's own storage, and a USB disk is the likeliest of those.
    if hotplug {
        (Medium::Usb, "USB")
    } else {
        (Medium::Internal, "disk")
    }
}

/// The device the running root is on, without the subvolume that follows it in
/// brackets. None in the boot menu's initramfs, whose root is no device.
fn booted_dev() -> Option<String> {
    output(&["findmnt", "-no", "SOURCE", "/"])
        .map(|s| s.trim().split('[').next().unwrap_or("").to_string())
        .filter(|d| d.starts_with("/dev/"))
}

/// Every filesystem of ours the machine can see, the booted one first.
///
/// Found by partition type rather than by filesystem label, because the label
/// cannot tell them apart: a card written with our own image carries the same
/// `flipperos` label as the internal storage, on a partition of the same type. What
/// separates them is hotplug. Note that the removable-media flag does not: an SD
/// card reports `RM=0` and `HOTPLUG=1`, which is the opposite way round to what the
/// name suggests.
pub fn stores() -> Vec<Store> {
    let Some(listing) =
        output(&["lsblk", "-P", "-o", "PATH,PARTTYPE,FSTYPE,HOTPLUG,SUBSYSTEMS,TRAN,PKNAME"])
    else {
        return Vec::new();
    };
    let booted = booted_dev().unwrap_or_default();

    let mut out: Vec<Store> = Vec::new();
    for line in listing.lines() {
        let val = |key: &str| -> String {
            line.split(' ')
                .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
                .map(|v| v.trim_matches('"').to_string())
                .unwrap_or_default()
        };
        if !val("PARTTYPE").eq_ignore_ascii_case(ROOT_TYPE) || val("FSTYPE") != "btrfs" {
            continue;
        }
        let dev = val("PATH");
        if dev.is_empty() {
            continue;
        }
        let parent = val("PKNAME");
        let (medium, kind) =
            classify(&val("SUBSYSTEMS"), &val("TRAN"), &parent, val("HOTPLUG") == "1");
        out.push(Store {
            booted: dev == booted,
            disk: if parent.is_empty() { dev.clone() } else { format!("/dev/{parent}") },
            medium,
            kind,
            dev,
        });
    }
    // The booted filesystem first, then the machine's own, then everything plugged in:
    // the list on screen reads outward from where you are.
    out.sort_by_key(|s| (!s.booted, s.medium.as_i32(), s.dev.clone()));
    out
}

/// The profiles on every filesystem of ours, the booted drive's first.
///
/// For what reasons about profiles rather than about what boots: a name check, a
/// delete, a factory reset. The kernels a profile has are on it either way.
pub fn profiles() -> Vec<Profile> {
    listing(Kernels::All).profiles
}

/// Every profile and every entry, in one read, ordered as the menu shows them.
///
/// One read because it is one walk: each drive is mounted once, its `list-profiles`
/// and its `loader/entries` read on the same thread, and asking twice would mount
/// every filesystem again for an answer already in hand.
///
/// **Which profile boots** is the profile holding the first entry in `order`, counting
/// only the machine's own storage. A card carries entries of its own, with keys and
/// names that repeat, so a card's order says what that card would boot on its own
/// hardware and nothing about this machine: including it would let inserting a card
/// change what the device does when left alone.
///
/// An entry that mounts a subvolume which is no profile here is dropped, with a log
/// line: nothing can be booted from an entry whose root does not exist, and one left
/// behind by a deleted profile looks from the outside like a missing row.
pub fn listing(kernels: Kernels) -> Listing {
    let drives = read_drives();
    let mut profiles: Vec<Profile> = Vec::new();
    // Entries left out for naming a kernel below the floor, counted rather than
    // announced one profile at a time: it is the same sentence about every profile that
    // still has a BSP entry, on every boot.
    let mut hidden = 0usize;
    // The best (profile index, order key) seen on internal storage, which is what boots.
    let mut best: Option<(usize, Order)> = None;

    for drive in &drives {
        for conf in &drive.confs {
            if !drive.profiles.iter().any(|p| p.name == conf.subvol) {
                flipper_log::logline!(
                    "boot           entry {} mounts {}, which is no profile here",
                    conf.id,
                    conf.subvol
                );
            }
        }
        for profile in &drive.profiles {
            let mut mine: Vec<&Conf> =
                drive.confs.iter().filter(|c| c.subvol == profile.name).collect();
            let all = mine.len();
            if kernels == Kernels::Modern {
                mine.retain(|c| version_at_least(&c.version, MIN_KERNEL));
            }
            hidden += all - mine.len();
            sort_confs(&mut mine);

            let at = profiles.len();
            if drive.store.medium == Medium::Internal {
                if let Some(front) = mine.first() {
                    let key = order(front);
                    if best.as_ref().is_none_or(|(_, b)| key < *b) {
                        best = Some((at, key));
                    }
                }
            }
            let mut profile = profile.clone();
            profile.entries = mine.iter().map(|c| c.entry()).collect();
            profile.swap =
                drive.swaps.iter().find(|(name, _)| *name == profile.name).map_or(0, |(_, s)| *s);
            profiles.push(profile);
        }
    }

    let first = best.map(|(at, _)| at);
    if let Some(at) = first {
        profiles[at].auto_boot = true;
        flipper_log::logline!(
            "boot           {} boots by itself, kernel {}",
            profiles[at].name,
            profiles[at].entries.first().map_or("none", |e| e.version.as_str())
        );
    } else {
        flipper_log::logline!("boot           nothing on the machine's own storage is bootable");
    }
    Listing { profiles, first, hidden }
}

/// One drive's answer: what it is, the profiles on it, and the entries that boot them.
struct Drive {
    store: Store,
    profiles: Vec<Profile>,
    confs: Vec<Conf>,
    /// What each subvolume an entry mounts is set to for swap, by subvolume.
    swaps: Vec<(String, usize)>,
}

/// Every filesystem of ours, read at once: its profiles and the entries that boot them.
///
/// A listing mounts that filesystem's top level and walks every subvolume on it, which
/// is seconds of I/O per drive, and the drives are independent: nothing is shared and
/// the read-only tools take no lock, only the mutating ones do. Done in turn, the menu
/// waits for the sum; done at once, for the slowest. The order of the results is the
/// order of `stores`, so the list on screen does not depend on which drive answered
/// first.
///
/// Each drive's entries are read on that drive's own thread, because reading them is
/// reading through a mount of it: read afterwards instead, every drive would be mounted
/// twice for a few hundred bytes a file.
///
/// No check that the tools are there: they ship in the boot menu image, and an image
/// without them has nothing to do. flipctl still checks, to hide its Boot row on a
/// machine with no profile tools at all.
fn read_drives() -> Vec<Drive> {
    let found = stores();
    // All of them on one line, and before the reads: which drives were seen is what a
    // read that never returns leaves behind, and /dev/kmsg gives a process ten lines
    // every five seconds, so a line per drive is one the pivot cannot spare.
    if !found.is_empty() {
        let seen: Vec<String> = found
            .iter()
            .map(|s| {
                format!(
                    "{} on {} ({}{})",
                    s.dev,
                    s.disk,
                    s.kind,
                    if s.booted { ", booted" } else { "" }
                )
            })
            .collect();
        flipper_log::logline!("boot           drives: {}", seen.join("; "));
    }
    // No lsblk, or nothing recognisable: ask about the booted filesystem alone, which
    // is what every tool takes as its default and where our own /boot is. Named as a
    // store rather than handled apart, so there is one read path and not two.
    let stores = if found.is_empty() {
        vec![Store {
            dev: String::new(),
            disk: String::new(),
            medium: Medium::Internal,
            kind: "disk",
            booted: true,
        }]
    } else {
        found
    };

    // One thread per drive.
    let read = std::thread::scope(|scope| {
        let reads: Vec<_> = stores
            .iter()
            .map(|store| {
                scope.spawn(move || {
                    let at = std::time::Instant::now();
                    let listing = if store.booted {
                        sudo(&["list-profiles"])
                    } else {
                        sudo(&["list-profiles", "-d", &store.dev])
                    };
                    let (confs, swaps) = drive_confs(store);
                    flipper_log::logline!(
                        "boot           read {} in {:.3}s, {} rows and {} entries",
                        dev_label(store),
                        at.elapsed().as_secs_f64(),
                        listing.as_deref().map_or(0, |l| l.lines().count()),
                        confs.len()
                    );
                    (listing, confs, swaps)
                })
            })
            .collect();
        reads
            .into_iter()
            .map(|r| r.join().unwrap_or((None, Vec::new(), Vec::new())))
            .collect::<Vec<(Option<String>, Vec<Conf>, Vec<(String, usize)>)>>()
    });

    let mut out = Vec::new();
    for (store, (listing, confs, swaps)) in stores.into_iter().zip(read) {
        let Some(listing) = listing else {
            // A drive that answers nothing is not the same as a drive with no profiles,
            // and only the log can tell the two apart afterwards.
            flipper_log::logline!(
                "boot           list-profiles answered nothing for {}",
                dev_label(&store)
            );
            continue;
        };
        // The booted filesystem is every tool's default, so it needs no device: this
        // way a profile carries one only when saying which is the point.
        let dev = if store.booted { "" } else { store.dev.as_str() };
        let profiles = parse_listing(&listing, store.medium, dev, &store.disk, store.kind);
        out.push(Drive { store, profiles, confs, swaps });
    }
    out
}

/// What to call a drive in the log. The booted filesystem has no device of its own
/// here, being every tool's default.
fn dev_label(store: &Store) -> &str {
    if store.dev.is_empty() {
        "the booted filesystem"
    } else {
        store.dev.as_str()
    }
}

/// The boot entries one drive carries, and the swap setting of every root they mount.
///
/// A profile's entries live on the profile's own drive: a card's entry names kernels
/// only that card has, and profile names repeat across drives, so the booted /boot
/// would answer with the wrong entry rather than with none. For the booted filesystem
/// that is /boot itself; any other drive is read through a read-only top-level mount,
/// as the tools do.
///
/// The swap setting is in each profile's own root, which only a top-level mount
/// reaches, so the booted drive is mounted too, for that alone. Read here because the
/// other drives are mounted here already, and only for roots an entry mounts: a
/// subvolume nothing boots has no row to show it on.
fn drive_confs(store: &Store) -> (Vec<Conf>, Vec<(String, usize)>) {
    let top = if store.dev.is_empty() { None } else { TopLevel::ro(&store.dev) };
    let confs = match (&top, store.booted) {
        (_, true) => read_confs(std::path::Path::new(BOOTED_ENTRIES)),
        (Some(top), false) => read_confs(&top.path.join("boot/loader/entries")),
        (None, false) => Vec::new(),
    };
    let mut swaps: Vec<(String, usize)> = Vec::new();
    if let Some(top) = &top {
        for conf in &confs {
            if valid_name(&conf.subvol) && !swaps.iter().any(|(name, _)| *name == conf.subvol) {
                swaps.push((conf.subvol.clone(), read_swap(&top.path.join(&conf.subvol))));
            }
        }
    }
    (confs, swaps)
}

/// Every entry in one directory, parsed.
///
/// A file that cannot be read or does not name a subvolume is skipped: the loader
/// directory holds whatever anyone has put there, and only an entry that mounts
/// something is a row.
fn read_confs(dir: &std::path::Path) -> Vec<Conf> {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for file in listing.flatten() {
        let path = file.path();
        if path.extension().is_none_or(|x| x != "conf") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some(mut conf) = parse_conf(name, &text) else {
            continue;
        };
        conf.at = file
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        out.push(conf);
    }
    out
}

/// One entry file, parsed from its name and its text. None when it mounts no
/// subvolume.
///
/// `name` is the file name, counter and suffix included: the counter is boot-counting
/// state and the id is the name without it, so both come out of the same string. See
/// `libs/flipper-blsname.sh`, which spells the same two names out in shell.
///
/// Fields are `key value` and a key has to end at whitespace, or `devicetree` would
/// answer with `devicetreedir`'s value. The first line that says something wins, as a
/// loader would take it.
///
/// Overlays are gathered from every `devicetree-overlay` line rather than the first,
/// since a profile's own drop-ins may be listed apart from the image's, and split by
/// path: something under /etc/kernel/dtbo is what someone added, anything else ships
/// with the image.
pub fn parse_conf(name: &str, text: &str) -> Option<Conf> {
    let field = |key: &str| -> &str {
        text.lines()
            .filter_map(|l| l.strip_prefix(key))
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map(str::trim)
            .find(|rest| !rest.is_empty())
            .unwrap_or_default()
    };

    // rootflags carries the subvolume, and may carry more after it.
    let subvol = field("options")
        .split_whitespace()
        .find_map(|opt| opt.strip_prefix("rootflags=subvol="))?
        .split(',')
        .next()
        .unwrap_or_default()
        .to_string();
    if subvol.is_empty() {
        return None;
    }

    // Older entries carry no version line; the kernel path holds it either way.
    let version = match field("version") {
        "" => version_in_path(field("linux")),
        stated => stated.to_string(),
    };

    let mut system = Vec::new();
    let mut user = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("devicetree-overlay") else {
            continue;
        };
        for path in rest.split_whitespace() {
            let base = path.rsplit('/').next().unwrap_or(path).to_string();
            if path.contains("/etc/kernel/dtbo/") {
                user.push(base);
            } else {
                system.push(base);
            }
        }
    }

    let (id, tries) = split_counter(name);
    Some(Conf {
        id,
        tries,
        subvol,
        key: field("sort-key").to_string(),
        short: short_version(&version),
        version,
        system,
        user,
        dtdir: field("devicetreedir").to_string(),
        options: field("options").to_string(),
        at: 0,
        file: name.to_string(),
    })
}

/// The entry file's text with `choice` applied.
pub fn with_video_out(text: &str, choice: usize) -> String {
    let chosen = VIDEO_OUT.get(choice).map(|(name, _)| *name).filter(|name| !name.is_empty());
    with_overlays(
        text,
        |base| VIDEO_OUT.iter().any(|(name, _)| !name.is_empty() && base == format!("{name}.dtbo")),
        chosen.as_slice(),
    )
}

/// The entry file's text with the overlays `ours` knows by file name swapped for `chosen`.
///
/// Pure, so what the file should say can be tested without a device or a loader. The
/// rule: every overlay `ours` knows comes off, the chosen ones go on from under the
/// entry's own `devicetreedir`, and every other overlay the entry carried stays exactly
/// where it was, user drop-ins included. A line that ends up with nothing on it is
/// removed rather than left empty, and an entry that had no such line gets one after its
/// `devicetreedir`, which is where kernel-install writes it and where a reader looks for
/// it.
fn with_overlays(text: &str, ours: impl Fn(&str) -> bool, chosen: &[&str]) -> String {
    let dtdir = text
        .lines()
        .filter_map(|l| l.strip_prefix("devicetreedir"))
        .map(str::trim)
        .find(|rest| !rest.is_empty())
        .unwrap_or_default();

    let mut keep: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("devicetree-overlay") {
            keep.extend(
                rest.split_whitespace()
                    .filter(|p| !ours(p.rsplit('/').next().unwrap_or(p)))
                    .map(str::to_string),
            );
        }
    }
    keep.extend(chosen.iter().map(|name| format!("{dtdir}/rockchip/{name}.dtbo")));

    let mut out = String::with_capacity(text.len() + 96);
    let mut written = false;
    for line in text.lines() {
        if line.starts_with("devicetree-overlay") {
            // The first of them carries the whole list, and the rest go: one line is
            // what kernel-install writes and what a reader of this file expects.
            if !written && !keep.is_empty() {
                out.push_str(&format!("devicetree-overlay {}\n", keep.join(" ")));
                written = true;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
        if line.starts_with("devicetreedir") && !written && !keep.is_empty() {
            out.push_str(&format!("devicetree-overlay {}\n", keep.join(" ")));
            written = true;
        }
    }
    out
}

/// Put `choice` on every entry of a profile.
///
/// Every entry, not the one that boots: the row says what comes out of this profile's
/// video connectors, and a profile that answered differently depending on which of its
/// kernels happened to boot would be a setting nobody could rely on. Each entry names
/// its own kernel's tree directory, so each gets the overlay from under its own, which
/// is why the path is read out of every file rather than built once.
///
/// Entries below `MIN_KERNEL` are skipped, and `video_out_of` reads the first entry
/// at or above it, so a profile that still carries a 6.1 entry answers for the
/// kernels it actually boots.
pub fn set_video_out(p: &Profile, choice: usize) -> Result<(), String> {
    rewrite_entries(p, |text| with_video_out(text, choice))
}

/// The overlays of the buses flagged in `on`.
fn gpio_header_chosen(on: &[bool]) -> Vec<&'static str> {
    GPIO_HEADER.iter().zip(on).filter_map(|((name, _, _), &set)| set.then_some(*name)).collect()
}

/// The entry file's text with exactly the buses flagged in `on` enabled.
pub fn with_gpio_header(text: &str, on: &[bool]) -> String {
    with_overlays(
        text,
        |base| GPIO_HEADER.iter().any(|(name, _, _)| base == format!("{name}.dtbo")),
        &gpio_header_chosen(on),
    )
}

/// Put `on` on every entry of a profile, as Video Out does.
///
/// Refused when an entry's kernel does not ship an overlay that is to go on: these
/// came with a later kernel than Video Out's, and an entry naming a file its kernel
/// does not have is one the loader fails on.
pub fn set_gpio_header(p: &Profile, on: &[bool]) -> Result<(), String> {
    let chosen = gpio_header_chosen(on);
    if !chosen.is_empty() {
        let dev = if p.dev.is_empty() { booted_dev().unwrap_or_default() } else { p.dev.clone() };
        let top = TopLevel::ro(&dev).ok_or_else(|| format!("could not mount {dev} to check"))?;
        for entry in p.entries.iter().filter(|e| version_at_least(&e.version, MIN_KERNEL)) {
            let dir = top.path.join(entry.dtdir.trim_start_matches('/')).join("rockchip");
            if let Some(name) = chosen.iter().find(|n| !dir.join(format!("{n}.dtbo")).exists()) {
                return Err(format!("kernel {} has no {name}", entry.version));
            }
        }
    }
    rewrite_entries(p, |text| with_gpio_header(text, on))
}

/// Rewrite every entry of a profile at or above `MIN_KERNEL` with `edit`.
///
/// The booted filesystem is written in place; any other drive is mounted at its top
/// level for as long as the rewrite takes, because that is where its entries are. Both
/// are the same file edit: nothing here knows or cares which drive it is on, and the
/// kernel row beside these settings has always reached any profile the same way.
fn rewrite_entries(p: &Profile, edit: impl Fn(&str) -> String) -> Result<(), String> {
    // Held for the whole loop, so one mount covers every entry, and dropped with it.
    let hold = match p.dev.is_empty() {
        true => None,
        false => Some(
            TopLevel::rw(&p.dev).ok_or_else(|| format!("could not mount {} to write to", p.dev))?,
        ),
    };
    let dir = match &hold {
        Some(top) => top.path.join("boot/loader/entries"),
        None => std::path::PathBuf::from(BOOTED_ENTRIES),
    };
    for entry in &p.entries {
        // The BSP kernels are not written to. Our overlays are nodes of our own tree
        // and a 6.1 entry's directory does not hold them, so an overlay line there
        // would name a file that is not there and the loader would fail on an entry
        // that boots today. Those entries are hidden from the menu anyway;
        // --all-kernels brings them back for a bisect and this still leaves them be.
        if !version_at_least(&entry.version, MIN_KERNEL) {
            continue;
        }
        if entry.file.is_empty() || entry.file.contains('/') {
            return Err("an entry with no file".into());
        }
        rewrite_one(&dir.join(&entry.file), &edit)?;
    }
    // The lines are written, but on btrfs metadata reaches the disk with the next
    // transaction commit, up to `commit=` seconds later, and what these rows change is
    // what the next boot does. Somebody who picks a setting and pulls the power should
    // not come back to the old one. Once for the whole change, since a profile can have
    // four entries, and `sync` needs no privilege, unlike the writes above.
    unsafe { libc::sync() };
    Ok(())
}

/// One file, rewritten by `edit`, and left alone when that changes nothing.
fn rewrite_one(path: &std::path::Path, edit: impl Fn(&str) -> String) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let next = edit(&text);
    if next == text {
        return Ok(());
    }
    write_file(path, &next)
}

/// Write a root-owned file.
///
/// flipctl is not root, so the bytes go through `tee`: deciding what the file should
/// say is the caller's job, and the privileged step is as small as writing it.
fn write_file(path: &std::path::Path, text: &str) -> Result<(), String> {
    let shown = path.display();
    let Some(target) = path.to_str() else {
        return Err(format!("{shown}: not a path a tool can take"));
    };
    let mut child = tool(&["tee", target])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("tee: {e}"))?;
    child
        .stdin
        .take()
        .ok_or_else(|| "tee: no stdin".to_string())?
        .write_all(text.as_bytes())
        .map_err(|e| format!("tee: {e}"))?;
    match child.wait() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("tee {shown}: {status}")),
        Err(e) => Err(format!("tee {shown}: {e}")),
    }
}

/// The entry file's text with `choice` on its command line.
///
/// Pure, for the same reason as `with_video_out`. Every `mem=` comes off and the chosen
/// one goes on the end; every other argument stays where it was, and so does the
/// spacing after `options`.
pub fn with_ram(text: &str, choice: usize) -> String {
    let value = RAM.get(choice).map_or("", |(v, _)| *v);
    let mut out = String::with_capacity(text.len() + 16);
    for line in text.lines() {
        match line.strip_prefix("options").filter(|r| r.starts_with(char::is_whitespace)) {
            Some(rest) => {
                let lead = &line[..line.len() - rest.trim_start().len()];
                let mut args: Vec<&str> =
                    rest.split_whitespace().filter(|a| !a.starts_with("mem=")).collect();
                let mem = format!("mem={value}");
                if !value.is_empty() {
                    args.push(&mem);
                }
                out.push_str(lead);
                out.push_str(&args.join(" "));
            }
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

/// Put `choice` on every entry of a profile, as `set_video_out` does.
pub fn set_ram(p: &Profile, choice: usize) -> Result<(), String> {
    rewrite_entries(p, |text| with_ram(text, choice))
}

const SWAP_ZSWAP: usize = 2;

/// The swap file, as the fstab line that turns it on names it, and where @swap is mounted.
const SWAP_FILE: &str = "/swap/swapfile";
const SWAP_LINE: &str = "/swap/swapfile none swap defaults,discard=pages 0 0";
const SWAP_MOUNT: &str = "/swap";
/// Where in a profile zswap is set, and its settings.
const ZSWAP_CONF: &str = "etc/tmpfiles.d/zswap.conf";
const ZSWAP_ENABLED: &str = "/sys/module/zswap/parameters/enabled";
const ZSWAP_COMPRESSOR: &str = "/sys/module/zswap/parameters/compressor";
const ZSWAP_SHRINKER: &str = "/sys/module/zswap/parameters/shrinker_enabled";

/// Which of `SWAP` a profile's fstab and zswap drop-in say.
///
/// No drop-in reads as zswap on, because that is the kernel's own default: a profile
/// somebody gave a swap line by hand gets zswap, and the row says so.
pub fn swap_of(fstab: &str, zswap: &str) -> usize {
    let on = fstab.lines().any(|l| {
        let mut f = l.split_whitespace();
        f.next() == Some(SWAP_FILE) && f.nth(1) == Some("swap")
    });
    let zswap = zswap
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() == 7 && f[0] == "w" && f[1] == ZSWAP_ENABLED).then(|| f[6])
        })
        .next_back()
        .is_none_or(|v| matches!(v, "Y" | "y" | "1"));
    match (on, zswap) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => SWAP_ZSWAP,
    }
}

/// The fstab with swap put on or taken off: @swap mounted at /swap, and the swap file in
/// it. Every other line stays, and a file that does not end in a newline gets one before
/// the lines go on.
///
/// @swap is mounted from whatever the root line mounts, so a profile on a card swaps to
/// the card's own file. `nofail` because a mount that fails here would otherwise stop
/// the boot at local-fs.target, for the want of swap. Err when on and there is no root
/// line to take the filesystem from.
pub fn with_swap(fstab: &str, on: bool) -> Result<String, String> {
    let ours = |l: &str| {
        let mut f = l.split_whitespace();
        let (spec, at) = (f.next(), f.next());
        spec == Some(SWAP_FILE) || at == Some(SWAP_MOUNT)
    };
    let mut out = String::with_capacity(fstab.len() + 128);
    for line in fstab.lines().filter(|l| !ours(l)) {
        out.push_str(line);
        out.push('\n');
    }
    if on {
        let root = fstab
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .find_map(|l| {
                let mut f = l.split_whitespace();
                let spec = f.next()?;
                (f.next() == Some("/")).then_some(spec)
            })
            .ok_or("the profile's fstab mounts no root")?;
        out.push_str(&format!("{root} {SWAP_MOUNT} btrfs subvol=@swap,noatime,nofail 0 0\n"));
        out.push_str(SWAP_LINE);
        out.push('\n');
    }
    Ok(out)
}

/// The zswap drop-in for a choice.
///
/// Written for every choice, Off included. The switch is the kernel's, not the
/// profile's, so it outlives a pivot: a profile that left it unsaid would run with
/// whatever the profile before it chose. ZSwap also moves it from the kernel's lzo to
/// zstd, which is a module here and loads on demand, and turns the shrinker on, so cold
/// compressed pages go out to the swap file under memory pressure rather than holding
/// RAM until the pool is full. Both are set before it is enabled, so the pool starts
/// out in zstd.
pub fn zswap_conf(choice: usize) -> String {
    match choice == SWAP_ZSWAP {
        true => format!(
            "w {ZSWAP_COMPRESSOR} - - - - zstd\nw {ZSWAP_SHRINKER} - - - - Y\n\
             w {ZSWAP_ENABLED} - - - - Y\n"
        ),
        false => format!("w {ZSWAP_ENABLED} - - - - N\n"),
    }
}

/// What one profile's root says, or Off when it cannot be read.
fn read_swap(root: &std::path::Path) -> usize {
    let fstab = std::fs::read_to_string(root.join("etc/fstab")).unwrap_or_default();
    let zswap = std::fs::read_to_string(root.join(ZSWAP_CONF)).unwrap_or_default();
    swap_of(&fstab, &zswap)
}

/// Write `choice` into a profile's root.
///
/// Through a writable top-level mount on every drive, the booted one included: the
/// profile may be the one running, or another one beside it, and a top-level mount is
/// the one place both are the same path.
pub fn set_swap(p: &Profile, choice: usize) -> Result<(), String> {
    if !valid_name(&p.name) {
        return Err("invalid name".into());
    }
    let dev = match p.dev.is_empty() {
        true => booted_dev().ok_or("cannot find the booted drive")?,
        false => p.dev.clone(),
    };
    // The file every profile on the drive shares, made the first time one turns swap on.
    if choice != 0 {
        run(&on_dev("create-swap", &p.dev, &[]))?;
    }
    let top = TopLevel::rw(&dev).ok_or_else(|| format!("could not mount {dev} to write to"))?;
    let root = top.path.join(&p.name);
    let fstab = root.join("etc/fstab");
    let text = std::fs::read_to_string(&fstab).map_err(|e| format!("{}: {e}", fstab.display()))?;
    let next = with_swap(&text, choice != 0)?;
    if next != text {
        write_file(&fstab, &next)?;
    }
    let conf = root.join(ZSWAP_CONF);
    let want = zswap_conf(choice);
    if std::fs::read_to_string(&conf).ok().as_deref() != Some(want.as_str()) {
        write_file(&conf, &want)?;
    }
    // As for the entries: what this changes is the next boot.
    unsafe { libc::sync() };
    Ok(())
}

/// An entry file name split into its id and the tries left in its boot counter.
///
/// `900-flipperos-Desktop-7.2.0-x+2-1.conf` is that entry on its second attempt of
/// three; without a `+` it has been blessed by a good boot and is not counted at all.
/// A counter that will not parse is treated as no counter: a name nobody here wrote is
/// not a reason to call an entry bad and refuse to boot it.
pub fn split_counter(name: &str) -> (String, Option<u32>) {
    let stem = name.strip_suffix(".conf").unwrap_or(name);
    match stem.split_once('+') {
        Some((id, counter)) => {
            (id.to_string(), counter.split('-').next().and_then(|left| left.parse::<u32>().ok()))
        }
        None => (stem.to_string(), None),
    }
}

/// The kernel release a `linux` path holds, for an entry that states no version.
///
/// Ours put the kernel in its modules directory, which is where the release is named;
/// an image that keeps kernels in /boot names it in the file instead.
fn version_in_path(path: &str) -> String {
    let mut parts = path.split('/');
    while let Some(part) = parts.next() {
        if part == "modules" {
            return parts.next().unwrap_or_default().to_string();
        }
    }
    path.rsplit('/')
        .next()
        .and_then(|file| file.strip_prefix("vmlinuz-"))
        .unwrap_or_default()
        .to_string()
}

/// The version as a title carries it: `title Desktop 7.2.0-00249-g26619` gives
/// `7.2.0-00249-g26619`.
///
/// Taken from the title because kernel-install has already trimmed it there to fit a
/// menu, and this menu is 256 pixels wide. A title that ends in anything but a version
/// -- a profile whose name is the whole title -- falls back to the release itself.
/// How much of a kernel release a menu line shows. Long enough for the release and
/// enough of the git hash to tell two builds apart.
const SHORT_VERSION_MAX: usize = 18;

fn short_version(version: &str) -> String {
    version.chars().take(SHORT_VERSION_MAX).collect()
}

/// The listing, parsed. Split out so it can be tested against real output.
///
/// Columns are positional and separated by runs of two or more spaces:
///
/// ```text
/// NAME [<- booted] KIND ID CREATED LAST_USED RO PARENT ORIGIN
/// ```
///
/// The booted marker sits in its own column and shifts everything after it, which is
/// why the offset is computed rather than fixed. Anything that is not a `profile` is
/// skipped: `_old` backups are leftovers, not somewhere to boot.
pub fn parse_listing(
    listing: &str,
    medium: Medium,
    dev: &str,
    disk: &str,
    kind: &'static str,
) -> Vec<Profile> {
    let mut out = Vec::new();
    let mut started = false;
    for line in listing.lines() {
        let line = line.trim();
        if !started {
            started = line.starts_with("NAME");
            continue;
        }
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> =
            line.split("  ").filter(|c| !c.trim().is_empty()).map(str::trim).collect();
        if cols.len() < 4 {
            continue;
        }
        let booted = cols.get(1).is_some_and(|c| *c == "<- booted");
        let base = if booted { 2 } else { 1 };
        if cols.get(base).is_none_or(|k| *k != "profile") {
            continue;
        }
        // PARENT and ORIGIN carry the stock's id as "name (id)".
        let strip_id = |s: &str| s.split(" (").next().unwrap_or(s).trim().to_string();
        let dash_to_empty = |s: String| if s == "-" { String::new() } else { s };
        out.push(Profile {
            // Filled in by `listing`, which is what reads the entries and the roots.
            entries: Vec::new(),
            swap: 0,
            auto_boot: false,
            medium,
            dev: dev.to_string(),
            disk: disk.to_string(),
            kind,
            name: cols[0].to_string(),
            booted,
            id: cols.get(base + 1).unwrap_or(&"").to_string(),
            created: cols.get(base + 2).unwrap_or(&"").to_string(),
            last_used: cols.get(base + 3).unwrap_or(&"").to_string(),
            parent: dash_to_empty(strip_id(cols.get(base + 5).unwrap_or(&""))),
            origin: dash_to_empty(strip_id(cols.get(base + 6).unwrap_or(&""))),
        });
    }
    out
}

/// The kernel this system is running, which is half of what "running" means.
///
/// From procfs rather than from `uname`: it is the same string the tools compare against
/// (boot-profile reads `uname -r`, which reads this file) and it costs no process.
///
/// Read once and remembered: a system does not change kernels without rebooting, and the
/// row status asks per frame.
pub fn running_kernel() -> &'static str {
    static RELEASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RELEASE.get_or_init(|| {
        std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default().trim().to_string()
    })
}

/// Disk space for one subvolume.
///
/// `btrfs-show-space -q <@subvol>` prints just that subvolume, as
/// `TOTAL=.. UNIQUE=..`, and takes a few seconds. Without the name it measures
/// every subvolume on the filesystem, which is 19 of them here and over a minute:
/// that is the whole-filesystem report, not this.
///
/// `-q` skips the compsize walk that produces REFERENCED, which is the expensive
/// half. The popup only labels one number "Size", so the extra walk buys nothing.
///
/// Sizes are the tool's own strings ("3.5GB") and are never reformatted, so every
/// view of the same number agrees.
///
/// `dev` names the filesystem the profile is on, as `boot_now` does and for the same
/// reason: the tool finds its own device from the mounted root, and there is no
/// mounted root of ours in an initramfs, nor the right one for a profile on a card.
pub fn space(dev: &str, name: &str) -> Option<Space> {
    if !valid_name(name) {
        return None;
    }
    let mut args: Vec<&str> = vec!["btrfs-show-space", "-q"];
    if !dev.is_empty() {
        args.push("-d");
        args.push(dev);
    }
    args.push(name);
    parse_space(&sudo(&args)?)
}

/// The `KEY=value` pairs `btrfs-show-space <@subvol>` prints.
pub fn parse_space(out: &str) -> Option<Space> {
    let field = |key: &str| {
        out.split_whitespace().find_map(|tok| tok.strip_prefix(key)).map(str::to_string)
    };
    let total = field("TOTAL=")?;
    Some(Space {
        unique: field("UNIQUE=").unwrap_or_default(),
        // Absent under -q, which is the mode this uses.
        referenced: field("REFERENCED=").unwrap_or_default(),
        total,
    })
}

/// The entries of the filesystem this system booted from, shared by every profile on
/// it. `Profile::dev` is empty for exactly those, which is what selects this path.
const BOOTED_ENTRIES: &str = "/boot/loader/entries";

/// A name for one mount, which no other mount of this process will use.
///
/// The drives are read one thread each, and every one of them mounts a filesystem to
/// read its entries. Named per process, as this was, they all mount over the same
/// directory: the second mount stacks on the first, so a thread reads whatever
/// filesystem is on top rather than the one it asked for, and which thread that is
/// depends on the order two mounts land in.
///
/// What that looked like: two drives, and each pass one of them reported its entries
/// while the other reported none, swapping between passes. A profile marked to boot
/// by itself on the drive that came back empty was then not marked at all -- no
/// heart on its row, and nothing for the countdown to boot -- until the list was
/// read again and the race fell the other way.
///
/// The device's own name is in here because it makes the mount legible in
/// /proc/mounts while it exists, and the counter because the same device can be
/// mounted twice at once: the marker read goes alongside the listings, and on the
/// internal drive that is the same filesystem twice.
fn mount_point(dev: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let leaf = dev.rsplit('/').find(|part| !part.is_empty()).unwrap_or("dev");
    format!(
        "flipctl-entries.{}.{leaf}.{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

/// A top-level mount of another filesystem, unmounted when dropped.
///
/// A profile's boot entry lives on the profile's own drive: a card's entry names
/// kernels only that card has, and an initramfs has no /boot of ours at all.
/// subvolid=5 because that is where the entries are, as the tools mount it.
///
/// Read-only for a listing, which is all a listing needs, and writable for a setting
/// that lands in an entry file. Writable is the shorter of the two: a file is
/// rewritten and the mount goes, rather than being held for as long as a popup is open.
///
/// Drop does the unmounting so a read that returns early, or panics, cannot leave the
/// filesystem mounted: this runs while a popup is open, and the drive it holds is one
/// someone may pull out.
struct TopLevel {
    path: std::path::PathBuf,
}

impl TopLevel {
    fn ro(dev: &str) -> Option<Self> {
        Self::mount(dev, "ro,subvolid=5")
    }

    /// Writable, for changing a setting that lives in a boot entry.
    fn rw(dev: &str) -> Option<Self> {
        Self::mount(dev, "rw,subvolid=5")
    }

    fn mount(dev: &str, opts: &str) -> Option<Self> {
        // /run first, as the tools do: it is tmpfs, root-only, and nobody sweeps it by
        // glob. Whether it can be written is not a question the mode bits answer -- an
        // unprivileged flipctl cannot write root's 0755 /run -- so try and see.
        let name = mount_point(dev);
        let path = ["/run", "/tmp"]
            .into_iter()
            .map(|base| std::path::Path::new(base).join(&name))
            .find(|path| std::fs::create_dir_all(path).is_ok())?;
        let mount = TopLevel { path };
        let target = mount.path.to_str()?;
        match run(&["mount", "-t", "btrfs", "-o", opts, dev, target]) {
            Ok(()) => Some(mount),
            Err(_) => None,
        }
    }
}

impl Drop for TopLevel {
    fn drop(&mut self) {
        if let Some(target) = self.path.to_str() {
            let _ = run(&["umount", target]);
        }
        let _ = std::fs::remove_dir(&self.path);
    }
}

// ── Actions ────────────────────────────────────────────────────────────────

/// A subvolume name safe to hand to the tools.
///
/// The prototype's server checks the same shape because it builds a shell command
/// out of it. Here the arguments go straight to execve with no shell, so this is
/// not about quoting: it is about not asking a tool to operate on something that
/// cannot be a profile.
fn valid_name(name: &str) -> bool {
    name.len() > 1
        && name.starts_with('@')
        && name[1..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// An entry id safe to hand to the tools: an entry file's name without `.conf`.
///
/// Not a quoting question -- these go straight to execve with no shell -- but a "this
/// cannot be an entry" one. kernel-install's names carry a band, a profile and a
/// version and nothing else, and nothing here builds a path out of one, so anything
/// with a separator in it is refused.
pub fn valid_entry_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && !id.starts_with('.')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

fn run(args: &[&str]) -> Result<(), String> {
    let out = tool(args).output().map_err(|e| format!("cannot run {}: {e}", args[0]))?;
    if out.status.success() {
        // A tool that succeeded can still have something to say, and it says it on
        // stderr: boot-profile warns there when it has to boot a profile without
        // this machine's memory node. Swallowing that is how a broken graft sat through
        // several hangs, each looking exactly like the bug it was meant to fix.
        for line in String::from_utf8_lossy(&out.stderr).lines() {
            if !line.trim().is_empty() {
                flipper_log::logline!("tool           {}", line.trim());
            }
        }
        return Ok(());
    }
    // The tools put the useful line last, on either stream.
    let text =
        format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    // A tool's own last line is its error and goes on screen as it stands. A tool that
    // fails silently leaves only its exit status, which is a fact for the log and not
    // for a 256x144 panel: the screen says what happened, the log says what to chase.
    // Reporting nothing at all is the one thing that must not happen -- a bare
    // "failed" on both is how a stack overflow in a shell shim went three rounds
    // undiagnosed.
    if let Some(line) = text.lines().rev().find(|l| !l.trim().is_empty()) {
        return Err(line.trim().to_string());
    }
    use std::os::unix::process::ExitStatusExt;
    match (out.status.code(), out.status.signal()) {
        (Some(code), _) => {
            flipper_log::logline!("tool           {} exited {code}, saying nothing", args[0])
        }
        (_, Some(sig)) => {
            flipper_log::logline!("tool           {} killed by signal {sig}", args[0])
        }
        _ => flipper_log::logline!("tool           {} died without a status", args[0]),
    }
    Err("the tool gave no answer".into())
}

/// Boot a profile now, and do not come back.
///
/// `boot-profile` picks one of two ways over, and says in the kernel log which one it
/// took. A profile whose kernel and device tree are the ones already running is
/// pivoted into: its root is put in place and PID 1 handed over, which costs a mount
/// rather than a second kernel boot. From the boot menu's initramfs that is
/// switch_root; from a booted profile it is systemd's soft-reboot, which replaces
/// userspace without touching the kernel. Everything else is kexec'd, which is the
/// only way a profile boots with a kernel or a tree of its own: the tool reads that
/// entry for the kernel, the initrd and the command line, assembles its device tree
/// from the board base plus the entry's overlays through fdtoverlay, loads all of it
/// and hands over. Which way is the tool's call alone: it compares the tree it
/// assembled with the one the kernel is running, so a change to an entry since this
/// kernel booted is seen there, whoever made it.
///
/// The entry is named, not the profile: the row on screen showed one kernel, and that
/// is the one that has to boot. Handing over a profile name would let the tool choose
/// again, and a second opinion about which kernel a profile boots is exactly what this
/// design removes.
///
/// Returns `Ok(false)` only when it failed to leave, which on a real boot cannot
/// happen: the machine is already on its way out. `Ok(true)` is the dry run, which
/// loaded the image, unloaded it and stayed.
///
/// `FLIPCTL_BOOT_DRY_RUN=1` is that dry run: it proves the entry resolves, the kernel
/// and initrd are there and the device tree assembles, without losing the session that
/// asked. The caller has to say so on screen, because nothing else will.
///
/// A profile on another filesystem is booted with `-d`, which is what makes it that
/// card's entry rather than the one of the same name on the internal storage: entry
/// ids repeat across filesystems written from the same image.
pub fn boot_now(p: &Profile) -> Result<bool, String> {
    let Some(entry) = p.entries.first() else {
        return Err(format!("{} has no kernel to boot", display_name(&p.name)));
    };
    if !valid_entry_id(&entry.id) {
        return Err("invalid entry".into());
    }
    let dry = std::env::var_os("FLIPCTL_BOOT_DRY_RUN").is_some();
    let mut args: Vec<&str> = vec!["boot-profile"];
    if dry {
        args.push("--dry-run");
    }
    if !p.dev.is_empty() {
        args.push("-d");
        args.push(&p.dev);
    }
    args.push(&entry.id);
    run(&args)?;
    Ok(dry)
}

/// kexec into a FIT image that is not a profile: the system updater's, from /tmp.
///
/// The image is booted with the bootargs of its own device tree, not with this
/// system's line, whose root and consoles are not the installer's.
///
/// `boot-profile --image` reads the configuration for this board out of the FIT by
/// `compatible`, takes the kernel, ramdisk and device tree from it, grafts this
/// machine's memory node onto that tree and hands over with `systemctl kexec`. The
/// graft is the part not to reimplement: a shipped tree carries no `/memory`, and
/// without the running one kexec hangs after the handover while a hard reset works,
/// which reads as the image being broken.
///
/// Nothing is read from the boot order and no profile is consulted. There is no
/// filesystem running this kernel to pivot into, so it always kexecs.
///
/// `FLIPCTL_BOOT_DRY_RUN=1` loads the image, unloads it and stays, which is
/// `Ok(true)`; a real boot does not return at all. The caller has to say so on
/// screen, because nothing else will.
pub fn boot_image(image: &std::path::Path) -> Result<bool, String> {
    let Some(path) = image.to_str() else {
        return Err("the image path is not text".into());
    };
    let dry = std::env::var_os("FLIPCTL_BOOT_DRY_RUN").is_some();
    let mut args: Vec<&str> = vec!["boot-profile"];
    if dry {
        args.push("--dry-run");
    }
    args.push("--image");
    args.push(path);
    run(&args)?;
    Ok(dry)
}

/// Load the image a profile would kexec into, while nobody is pressing anything.
///
/// The loading is the slow half of a kexec boot and none of it is I/O: one syscall
/// placing a 29MB kernel at its destination and cloning the kernel's page tables,
/// against 0.05s to read the files and 0.04s to assemble the device tree. Measured on
/// this board, both kernels: 2.48s in that syscall until `arm64: trans_pgd: clone only
/// the linear map that exists at runtime`, which stopped the walk cloning the whole
/// kernel table 16 times on a VA-52 kernel running at VA 48, and 0.43s after it. The
/// clone was 88% of it; what is left is copying and hashing the image, which no patch
/// makes free.
///
/// Either figure is time a boot then does not spend, and a menu waiting for a key has
/// it to spare.
///
/// Nothing is loaded for a profile that would be pivoted into: a pivot keeps this
/// kernel, so there is no image. The kernel holds one image at a time, so each of
/// these replaces the last, and which profile is worth holding is the caller's
/// decision rather than this function's.
///
/// Returns whether the kernel now holds an image, read from it rather than assumed:
/// the difference between a load and a decision not to load is invisible in the exit
/// status, and a caller timing the syscall would otherwise time the decision.
///
/// Arming does not count as an attempt -- the tool leaves the counter alone until it
/// actually hands over -- so a menu that arms and then sits there costs a profile
/// nothing.
pub fn arm(p: &Profile) -> Result<bool, String> {
    let Some(entry) = p.entries.first() else {
        return Err("nothing to arm".into());
    };
    if !valid_entry_id(&entry.id) {
        return Err("invalid entry".into());
    }
    let mut args: Vec<&str> = vec!["boot-profile", "--arm"];
    if !p.dev.is_empty() {
        args.push("-d");
        args.push(&p.dev);
    }
    args.push(&entry.id);
    run(&args)?;
    Ok(kexec_loaded())
}

/// Whether the kernel is holding a kexec image.
///
/// The kernel's own answer, and the only one there is: what a profile's entry asks for
/// decides whether the tool loads anything, and nothing in the reply distinguishes
/// "loaded" from "nothing to load".
pub fn kexec_loaded() -> bool {
    std::fs::read_to_string("/sys/kernel/kexec_loaded").map(|s| s.trim() == "1").unwrap_or(false)
}

/// Discard an image left loaded by `arm`.
///
/// Takes no profile: the kernel holds one image at a time, so there is only ever one
/// image to discard, whichever profile it was loaded for.
///
/// Detached and unwaited, because this runs when a screen closes and the panel must
/// not stop for it. The tool retries the kexec syscall for up to four seconds to
/// wait out a load that is still going, which is the case that matters here: an arm
/// still in flight lands and is then discarded, rather than the discard being the
/// thing that is lost.
pub fn disarm() {
    let mut cmd = tool(&["boot-profile", "--disarm"]);
    if let Err(e) = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        flipper_log::logline!("boot menu      cannot disarm: {e}");
    }
}

/// Make this profile the one that boots when nobody presses anything.
///
/// Nothing is recorded anywhere: `set-boot-order` moves the autoboot digit in the
/// entries' sort-keys, and the first entry is what boots. So the answer to "what boots"
/// is always the entries themselves, and there is no marker left to dangle when a
/// profile or a kernel goes away.
pub fn set_auto_start(dev: &str, name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err("invalid name".into());
    }
    run(&on_dev("set-boot-order", dev, &["--autoboot", name]))
}

/// Boot this kernel for its profile from now on.
///
/// The same mechanism one level in: the rank digit moves within that profile's entries.
/// The tool also puts the entry back on trial, because a kernel nobody has booted with
/// this profile's device tree is not a kernel this profile is known to boot -- and if
/// it does not, the counter runs out and the profile's other kernel becomes first again.
///
/// Installing a kernel does the same thing for itself: a new entry is written at rank 0
/// with a full counter, so the kernel you just installed is the one that boots. This is
/// for going back, or for picking something other than the newest.
pub fn set_kernel(dev: &str, id: &str) -> Result<(), String> {
    if !valid_entry_id(id) {
        return Err("invalid entry".into());
    }
    run(&on_dev("set-boot-order", dev, &["--kernel", id]))
}

/// A tool command against one filesystem, with the drive named unless it is the booted one.
///
/// `Profile::dev` is empty for the filesystem this system booted from, which every tool
/// takes as its default. Anything else has to be named, or the tool acts on the booted
/// drive instead: profile names repeat across drives, so deleting a card's @Basic
/// would delete the machine's own. In an initramfs there is no default to fall back on
/// either -- the root is `rootfs`, which is not a block device, and the tool refuses.
fn on_dev<'a>(tool: &'a str, dev: &'a str, rest: &[&'a str]) -> Vec<&'a str> {
    let mut args: Vec<&str> = vec![tool];
    if !dev.is_empty() {
        args.push("-d");
        args.push(dev);
    }
    args.extend(rest.iter().copied());
    args
}

/// Copy a profile under a new name, on the drive the profile is on.
pub fn clone(dev: &str, source: &str, dest: &str) -> Result<(), String> {
    if !valid_name(source) || !valid_name(dest) {
        return Err("invalid name".into());
    }
    run(&on_dev("create-profile", dev, &["-y", source, dest]))
}

/// Delete a profile.
///
/// Nothing to repair afterwards: `delete-profile` removes the entries that boot this
/// profile along with it, and what boots is whatever entry is first once they are gone
/// -- the next band's chosen kernel. That is the whole benefit of keeping the order in
/// the entries rather than in a marker pointing at one.
pub fn delete(dev: &str, name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err("invalid name".into());
    }
    run(&on_dev("delete-profile", dev, &["-y", name]))
}

/// Remove the `_old_<stamp>` copy a factory reset of the booted profile left behind.
///
/// `--no-keep` cannot drop the live root, so `create-profile` moves it aside and the
/// machine reboots into the fresh one. Once that has happened the copy is dead weight,
/// and this is the first moment anything can say so, which is why it runs at startup
/// rather than as part of the reset.
///
/// Only the booted profile's own copies go: a leftover belonging to any other profile
/// may still be someone's way back, and a hand-made backup is not ours to delete. The
/// boot menu never calls this, having no booted profile of ours to reason about.
pub fn reap_old_backups() {
    if !available() {
        return;
    }
    let Some(booted) = sudo(&["findmnt", "-no", "FSROOT", "/"]) else {
        return;
    };
    let booted = booted.trim().trim_start_matches('/');
    if booted.is_empty() || !valid_name(booted) {
        return;
    }
    // Named rather than left to the tools' default. The booted profile is on the
    // booted filesystem by definition, but a leftover is deleted here and a delete
    // aimed at a filesystem by assumption is not one to leave to assumption: profile
    // names repeat across drives, so a default that ever went elsewhere would delete
    // another drive's subvolume of the same name.
    let dev = stores().into_iter().find(|s| s.booted).map(|s| s.dev).unwrap_or_default();
    let on_dev = |rest: &[&str]| -> Vec<String> {
        let mut args: Vec<String> = vec![rest[0].to_string()];
        if !dev.is_empty() {
            args.push("-d".into());
            args.push(dev.clone());
        }
        args.extend(rest[1..].iter().map(|a| a.to_string()));
        args
    };
    let list = on_dev(&["list-profiles"]);
    let Some(listing) = sudo(&list.iter().map(String::as_str).collect::<Vec<_>>()) else {
        return;
    };
    for line in listing.lines() {
        let name = line.split("  ").next().unwrap_or("").trim();
        if !is_old_backup(name, booted) {
            continue;
        }
        let del = on_dev(&["delete-profile", "-y", name]);
        match run(&del.iter().map(String::as_str).collect::<Vec<_>>()) {
            Ok(()) => flipper_log::logline!("boot           reaped leftover backup {name}"),
            Err(e) => flipper_log::logline!("boot           could not reap {name}: {e}"),
        }
    }
}

/// Whether `name` is a `<booted>_old_<stamp>` copy, with create-profile's own stamp
/// shape: `YYYY-MM-DD_HH-MM-SS`, plus the `_<n>` it adds when two land in one second.
///
/// Spelled out rather than pattern-matched loosely, because the answer decides what
/// gets deleted: `@Desktop_old_notes` is someone's subvolume, not a leftover.
pub fn is_old_backup(name: &str, booted: &str) -> bool {
    let Some(stamp) = name.strip_prefix(booted).and_then(|rest| rest.strip_prefix("_old_")) else {
        return false;
    };
    let (stamp, extra) = match stamp.split_once('_') {
        // The date, then the time, then anything more is the collision counter.
        Some((date, rest)) => match rest.split_once('_') {
            Some((time, n)) => (format!("{date}_{time}"), Some(n)),
            None => (format!("{date}_{rest}"), None),
        },
        None => return false,
    };
    if extra.is_some_and(|n| n.is_empty() || !n.chars().all(|c| c.is_ascii_digit())) {
        return false;
    }
    // YYYY-MM-DD_HH-MM-SS: digits where digits belong, separators where they belong.
    let shape = "dddd-dd-dd_dd-dd-dd";
    stamp.len() == shape.len()
        && stamp.chars().zip(shape.chars()).all(|(c, s)| match s {
            'd' => c.is_ascii_digit(),
            sep => c == sep,
        })
}

/// Replace a profile with a fresh copy of the stock it came from.
///
/// The order survives: an entry's name and key are built from the profile's name and
/// the kernel version, and a reset changes neither, so the entries come back as they
/// were and the profile keeps its place. It was the subvolume id the old marker used
/// that a reset invalidated.
///
/// Returns true when the profile reset was the running one, which means the
/// caller has to reboot: the root now mounted is the copy that was moved aside.
pub fn factory_reset(dev: &str, name: &str, origin: &str) -> Result<bool, String> {
    if !valid_name(name) || !valid_name(origin) {
        return Err("invalid name".into());
    }
    let booted = profiles().iter().find(|p| p.name == name).is_some_and(|p| p.booted);

    run(&on_dev("create-profile", dev, &["-y", "--no-keep", origin, name]))?;
    Ok(booted)
}

/// Rename a profile's label, on the drive the profile is on.
///
/// `rename-profile` removes the profile's entries and reissues them under the new name,
/// and it carries the autoboot digit across itself: a profile that booted by itself
/// still does afterwards. Nothing to do here, which is the point of the order living
/// in the entries the tool is already rewriting.
pub fn rename(dev: &str, name: &str, dest: &str) -> Result<(), String> {
    if !valid_name(name) || !valid_name(dest) {
        return Err("invalid name".into());
    }
    run(&on_dev("rename-profile", dev, &[name, dest]))
}

#[cfg(test)]
mod mount_tests {
    use super::*;

    /// Two mounts never share a directory, whether they are two drives being read at
    /// once or the same drive read twice, which the marker read does alongside the
    /// listings.
    ///
    /// Sharing one is what made a marked profile lose its heart: the drives are read
    /// a thread each, the second mount stacked on the first, and a thread read the
    /// wrong filesystem and reported no entries at all.
    #[test]
    fn every_mount_gets_a_directory_of_its_own() {
        let names =
            [mount_point("/dev/sda3"), mount_point("/dev/mmcblk0p3"), mount_point("/dev/sda3")];
        let unique: std::collections::HashSet<&String> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "two mounts share a name: {names:?}");
        // The device is in the name, so the mount is legible in /proc/mounts while
        // it is there.
        assert!(names[0].contains("sda3"), "{}", names[0]);
        assert!(names[1].contains("mmcblk0p3"), "{}", names[1]);
        // And nothing in it can walk out of /run or /tmp.
        for name in &names {
            assert!(!name.contains('/'), "{name}");
            assert!(!name.contains(".."), "{name}");
        }
    }

    /// A device path that is only slashes, or empty, still yields a usable name
    /// rather than one that resolves to the parent directory.
    #[test]
    fn an_odd_device_name_is_still_a_directory_name() {
        for dev in ["", "/", "///", "/dev/"] {
            let name = mount_point(dev);
            assert!(!name.contains('/'), "{dev:?} -> {name}");
            assert!(name.starts_with("flipctl-entries."), "{dev:?} -> {name}");
        }
    }
}

#[cfg(test)]
mod ram_tests {
    use super::*;

    const ENTRY: &str = "\
title      Desktop 7.2.0-ge8750f615eb
version    7.2.0-ge8750f615ebf
options    root=UUID=fe225468 rootflags=subvol=@Desktop flipper.entry=900-x
linux      /@Desktop/usr/lib/modules/7.2.0-ge8750f615ebf/vmlinuz
";

    fn options(text: &str) -> &str {
        text.lines().find_map(|l| l.strip_prefix("options")).unwrap_or_default()
    }

    /// All of it writes nothing, so a profile nobody configured is still one the boot
    /// menu can pivot into.
    #[test]
    fn the_default_leaves_the_file_alone() {
        assert_eq!(with_ram(ENTRY, RAM_ALL), ENTRY);
        assert_eq!(ram_of(options(ENTRY)), RAM_ALL);
    }

    /// A choice is one argument, read back as the same choice, and replaced rather
    /// than added to when it changes.
    #[test]
    fn a_choice_reads_back_and_replaces_itself() {
        let four = with_ram(ENTRY, 1);
        assert!(options(&four).ends_with(" mem=4G"), "{four}");
        assert_eq!(ram_of(options(&four)), 1);
        let two = with_ram(&four, 0);
        assert_eq!(options(&two).matches("mem=").count(), 1, "{two}");
        assert_eq!(ram_of(options(&two)), 0);
        assert_eq!(with_ram(&two, RAM_ALL), ENTRY);
    }

    /// Only `mem=` itself: an argument that merely starts the same way is somebody
    /// else's, and the spacing kernel-install wrote after `options` stays.
    #[test]
    fn other_arguments_are_untouched() {
        let busy = ENTRY.replace("flipper.entry", "memmap=1G$4G flipper.entry");
        let two = with_ram(&busy, 0);
        assert!(two.contains("options    root=UUID"), "{two}");
        assert!(two.contains(" memmap=1G$4G flipper.entry=900-x mem=2G\n"), "{two}");
    }
}

#[cfg(test)]
mod swap_tests {
    use super::*;

    const FSTAB: &str = "\
UUID=fe225468 / btrfs defaults 0 1
UUID=fe225468 /home btrfs subvol=@home 0 0
";

    fn on(fstab: &str) -> String {
        with_swap(fstab, true).expect("a root line")
    }

    /// Each choice reads back as itself from what it writes.
    #[test]
    fn every_choice_reads_back() {
        for (choice, label) in SWAP.iter().enumerate() {
            let fstab = with_swap(FSTAB, choice != 0).unwrap();
            assert_eq!(swap_of(&fstab, &zswap_conf(choice)), choice, "{label}");
        }
    }

    /// A stock profile: no swap line and no drop-in, so Off.
    #[test]
    fn a_stock_profile_is_off() {
        assert_eq!(swap_of(FSTAB, ""), 0);
    }

    /// A swap line with no drop-in is zswap on, because that is the kernel's default.
    #[test]
    fn no_drop_in_reads_as_the_kernel_default() {
        assert_eq!(swap_of(&on(FSTAB), ""), 2);
    }

    /// @swap is mounted from the root's own filesystem, before the file in it, and
    /// with nofail so a mount that fails cannot stop the boot.
    #[test]
    fn swap_is_mounted_from_the_root_filesystem() {
        let lines: Vec<String> = on(FSTAB).lines().map(str::to_string).collect();
        assert_eq!(lines[2], "UUID=fe225468 /swap btrfs subvol=@swap,noatime,nofail 0 0");
        assert_eq!(lines[3], SWAP_LINE);
        assert!(with_swap("tmpfs /tmp tmpfs defaults 0 0\n", true).is_err());
    }

    /// The other lines stay as they were, the swap lines are never doubled, and turning
    /// swap off gives back the file it started as.
    #[test]
    fn the_fstab_keeps_its_other_lines() {
        let twice = on(&on(FSTAB));
        assert_eq!(twice.lines().filter(|l| l.contains("/swap")).count(), 2, "{twice}");
        assert!(twice.starts_with(FSTAB), "{twice}");
        assert_eq!(with_swap(&twice, false).unwrap(), FSTAB);
        // A file missing its last newline still gets the lines on lines of their own.
        let ragged = on(FSTAB.trim_end());
        assert!(ragged.contains("0 0\nUUID=fe225468 /swap"), "{ragged}");
    }

    /// Off still says zswap is off: the switch outlives a pivot. ZSwap names zstd
    /// before it switches on.
    #[test]
    fn every_choice_sets_the_switch() {
        assert!(zswap_conf(0).ends_with("enabled - - - - N\n"));
        assert!(zswap_conf(1).ends_with("enabled - - - - N\n"));
        let z = zswap_conf(2);
        assert!(z.ends_with("enabled - - - - Y\n"), "{z}");
        assert!(z.starts_with("w /sys/module/zswap/parameters/compressor - - - - zstd\n"), "{z}");
        assert!(z.contains("\nw /sys/module/zswap/parameters/shrinker_enabled - - - - Y\n"), "{z}");
    }
}

#[cfg(test)]
mod video_tests {
    use super::*;

    const ENTRY: &str = "\
title      Desktop 7.2.0-ge8750f615eb
version    7.2.0-ge8750f615ebf
sort-key   debian-1100-Desktop-0
options    root=UUID=fe225468 rootflags=subvol=@Desktop flipper.entry=900-x
linux      /@Desktop/usr/lib/modules/7.2.0-ge8750f615ebf/vmlinuz
devicetreedir /@Desktop/usr/lib/linux-image-7.2.0-ge8750f615ebf
initrd     /@Desktop/usr/lib/modules/7.2.0-ge8750f615ebf/initrd
";

    fn overlays(text: &str) -> Vec<String> {
        text.lines()
            .filter_map(|l| l.strip_prefix("devicetree-overlay"))
            .flat_map(|rest| rest.split_whitespace().map(str::to_string))
            .collect()
    }

    /// The default applies nothing, so an entry that had no overlay line still has
    /// none: a line saying "no overlays" is a line a reader has to interpret.
    #[test]
    fn the_default_leaves_the_file_alone() {
        assert_eq!(with_video_out(ENTRY, 0), ENTRY);
        assert!(!with_video_out(ENTRY, 0).contains("devicetree-overlay"));
    }

    /// A choice becomes one line, holding the overlay under the device tree
    /// directory this entry already names.
    #[test]
    fn a_choice_is_written_under_the_entrys_own_tree_directory() {
        let headless = with_video_out(ENTRY, 2);
        assert_eq!(
            overlays(&headless),
            vec!["/@Desktop/usr/lib/linux-image-7.2.0-ge8750f615ebf/rockchip/\
                 rk3576-no-graphics.dtbo"
                .replace("                 ", "")]
        );
        // And it sits after the directory it is relative to, which is where
        // kernel-install puts it.
        let lines: Vec<&str> = headless.lines().collect();
        let dir = lines.iter().position(|l| l.starts_with("devicetreedir")).unwrap();
        assert!(lines[dir + 1].starts_with("devicetree-overlay"));
        // Nothing else moved.
        assert_eq!(
            headless.lines().filter(|l| !l.starts_with("devicetree-overlay")).count(),
            ENTRY.lines().count()
        );
    }

    /// One at a time: picking another replaces the first rather than stacking, and
    /// picking the default takes the line away again.
    #[test]
    fn a_choice_replaces_the_last_one() {
        let headless = with_video_out(ENTRY, 2);
        let dp = with_video_out(&headless, 1);
        assert_eq!(overlays(&dp).len(), 1);
        assert!(overlays(&dp)[0].ends_with("rk3576-dp-4k-hdmi-2.5k.dtbo"));
        assert_eq!(with_video_out(&dp, 0), ENTRY);
    }

    /// Every other overlay stays, wherever it came from. A user drop-in belongs to
    /// whoever put it there and add-dtbo is what manages it; an overlay the image
    /// shipped for something other than video is not this line's business either.
    #[test]
    fn overlays_that_are_not_ours_are_untouched() {
        let with_others = ENTRY.replace(
            "initrd",
            "devicetree-overlay /@Desktop/usr/lib/linux-image-7.2.0-ge8750f615ebf/rockchip/\
             rk3576-flipper-one-sata.dtbo /etc/kernel/dtbo/mine.dtbo\ninitrd",
        );
        let headless = with_video_out(&with_others, 2);
        let got = overlays(&headless);
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got.iter().any(|o| o.ends_with("rk3576-flipper-one-sata.dtbo")));
        assert!(got.iter().any(|o| o == "/etc/kernel/dtbo/mine.dtbo"));
        assert!(got.iter().any(|o| o.ends_with("rk3576-no-graphics.dtbo")));
        // Back to the default: ours goes, theirs stays, and the line survives.
        let plain = with_video_out(&headless, 0);
        assert_eq!(overlays(&plain).len(), 2);
        assert!(!plain.contains("no-graphics"));
    }

    fn header(names: &[&str]) -> Vec<bool> {
        GPIO_HEADER.iter().map(|(_, label, _)| names.contains(label)).collect()
    }

    /// The GPIO header writes one overlay per bus that is on, under the entry's own
    /// tree directory, and nothing when every bus is off.
    #[test]
    fn the_gpio_header_writes_one_overlay_per_bus() {
        assert_eq!(with_gpio_header(ENTRY, &header(&[])), ENTRY);
        let got = overlays(&with_gpio_header(ENTRY, &header(&["UART5", "PWM2 ch4"])));
        assert_eq!(
            got,
            vec![
                "/@Desktop/usr/lib/linux-image-7.2.0-ge8750f615ebf/rockchip/rk3576-flipper-one-uart5.dtbo",
                "/@Desktop/usr/lib/linux-image-7.2.0-ge8750f615ebf/rockchip/rk3576-flipper-one-pwm2ch4.dtbo",
            ]
        );
    }

    /// The GPIO header and Video Out each change only their own overlays, so setting
    /// one keeps the other and any user drop-in, and reading one back gives what was set.
    #[test]
    fn the_gpio_header_and_video_out_leave_each_other_alone() {
        let mine = ENTRY.replace("initrd", "devicetree-overlay /etc/kernel/dtbo/mine.dtbo\ninitrd");
        let both = with_video_out(&with_gpio_header(&mine, &header(&["I2C4"])), 2);
        let got = overlays(&both);
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got.iter().any(|o| o.ends_with("rk3576-flipper-one-i2c4.dtbo")));
        assert!(got.iter().any(|o| o.ends_with("rk3576-no-graphics.dtbo")));
        let off = overlays(&with_gpio_header(&both, &header(&[])));
        assert_eq!(off.len(), 2, "{off:?}");
        assert!(!off.iter().any(|o| o.contains("i2c4")));

        let entry =
            Entry { system: vec!["rk3576-flipper-one-i2c4.dtbo".into()], ..Default::default() };
        assert_eq!(gpio_header_of(&entry), header(&["I2C4"]));
    }

    /// A real entry, off the device, kept verbatim: the leading comment,
    /// kernel-install's own spacing and a full UUID, none of which the shortened
    /// fixture above has.
    const REAL: &str = r#"# Boot Loader Specification type#1 entry (Flipper One)
title      Desktop 7.2.0-ge8750f615eb
version    7.2.0-ge8750f615ebf
sort-key   debian-1100-Desktop-0
options    root=UUID=fe225468-8170-4391-bd08-934eced9ea38 audit=0 console=tty1 console=ttyS0,1500000n8 console=ttyS4,1500000n8 fbcon=map:1 rootflags=subvol=@Desktop flipper.entry=900-flipperos-Desktop-7.2.0-ge8750f615ebf
linux      /@Desktop/usr/lib/modules/7.2.0-ge8750f615ebf/vmlinuz
devicetreedir /@Desktop/usr/lib/linux-image-7.2.0-ge8750f615ebf
initrd     /@Desktop/usr/lib/modules/7.2.0-ge8750f615ebf/initrd
"#;

    /// The transformation run against that, so what a keypress writes to a file
    /// which then has to boot is read before it ever does.
    #[test]
    fn a_real_entry_survives_the_round_trip() {
        let real = REAL;
        let headless = with_video_out(real, 2);
        // The overlay goes in the loader's namespace, like every other path in the
        // file: U-Boot reads the filesystem's top level, so a path without the
        // subvolume in front of it names nothing.
        assert!(headless.contains(
            "devicetree-overlay /@Desktop/usr/lib/linux-image-7.2.0-ge8750f615ebf/\
             rockchip/rk3576-no-graphics.dtbo"
                .replace("             ", "")
                .as_str()
        ));
        let back = with_video_out(&headless, 0);
        assert_eq!(back, real, "the round trip did not land back where it started");
    }

    /// A profile's other kernels get the same answer, each under its own tree
    /// directory, and a BSP entry is left alone: these overlays are nodes of our own
    /// tree, so a 6.1 entry would name a file that does not exist and fail to boot
    /// something that boots today.
    #[test]
    fn every_modern_entry_is_written_and_the_old_ones_are_not() {
        let conf = |file: &str, version: &str, dir: &str| Conf {
            file: file.into(),
            version: version.into(),
            dtdir: dir.into(),
            ..Default::default()
        };
        let p = Profile {
            entries: vec![
                conf("900-a.conf", "7.2.0-new", "/@Desktop/usr/lib/linux-image-7.2.0-new").entry(),
                conf("900-b.conf", "7.1.0-old", "/@Desktop/usr/lib/linux-image-7.1.0-old").entry(),
                conf("900-c.conf", "6.1.172", "/@Desktop/usr/lib/linux-image-6.1.172").entry(),
            ],
            ..Default::default()
        };
        let written: Vec<&str> = p
            .entries
            .iter()
            .filter(|e| version_at_least(&e.version, MIN_KERNEL))
            .map(|e| e.file.as_str())
            .collect();
        assert_eq!(written, vec!["900-a.conf", "900-b.conf"], "the BSP entry was written");

        // Each takes the overlay from under its own kernel, not the first one's.
        for entry in &p.entries {
            let text = format!("devicetreedir {}\n", entry.dtdir);
            let out = with_video_out(&text, 2);
            assert!(
                out.contains(&format!("{}/rockchip/rk3576-no-graphics.dtbo", entry.dtdir)),
                "{out}"
            );
        }
    }

    /// What the row reads back, which has to agree with what it wrote.
    #[test]
    fn an_entry_says_which_one_it_is_on() {
        let entry = |text: &str| parse_conf("900-x.conf", text).expect("conf").entry();
        assert_eq!(video_out_of(&entry(ENTRY)), 0);
        assert_eq!(video_out_of(&entry(&with_video_out(ENTRY, 1))), 1);
        assert_eq!(video_out_of(&entry(&with_video_out(ENTRY, 2))), 2);
        // A user drop-in of the same name is theirs, and is not this row's answer.
        let mine = ENTRY.replace(
            "initrd",
            "devicetree-overlay /etc/kernel/dtbo/rk3576-no-graphics.dtbo\ninitrd",
        );
        assert_eq!(video_out_of(&entry(&mine)), 0);
    }
}

#[cfg(test)]
mod listing_tests {
    use super::*;

    /// `list-profiles` output as the device prints it, booted marker and all.
    const LISTING: &str = "\
Currently booted profile: @Minimal (id 263)

NAME                      KIND     ID   CREATED              LAST USED  RO  PARENT                         ORIGIN
@Desktop                  profile  265  2026-08-20 10:36:19  never      rw  @Desktop_968_stock (264)       @Desktop_968_stock (264)
@Minimal       <- booted  profile  263  2026-08-20 10:34:01  now        rw  @Minimal_968_stock (262)       @Minimal_968_stock (262)
@Desktop__My-Games__      profile  280  2026-08-19 09:00:00  2026-08-19 12:00:00  rw  @Desktop (265)  @Desktop_968_stock (264)
@Minimal_old_1            old      299  2026-08-01 00:00:00  never      ro  -                              -
";

    /// The booted marker occupies its own column, shifting every field after it.
    ///
    /// Parsing at fixed offsets reads the booted row's KIND as its ID and drops it,
    /// so the profile you are running would be missing from the list.
    #[test]
    fn the_booted_marker_does_not_shift_the_other_columns() {
        let rows = parse_listing(LISTING, Medium::Internal, "", "/dev/sda", "UFS");
        let names: Vec<&str> = rows.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            ["@Desktop", "@Minimal", "@Desktop__My-Games__"],
            "the _old row is a leftover, not somewhere to boot"
        );

        let minimal = rows.iter().find(|p| p.name == "@Minimal").unwrap();
        assert!(minimal.booted);
        assert_eq!(minimal.id, "263");
        assert_eq!(minimal.last_used, "now");
        assert_eq!(minimal.origin, "@Minimal_968_stock", "the id is stripped");

        let desktop = rows.iter().find(|p| p.name == "@Desktop").unwrap();
        assert!(!desktop.booted);
        assert_eq!(desktop.id, "265");
        assert_eq!(desktop.last_used, "never");
    }

    /// Names that cannot be a profile are refused before a tool is asked to act.
    #[test]
    fn actions_refuse_a_name_that_cannot_be_a_profile() {
        for bad in ["", "@", "Minimal", "@has space", "@semi;colon", "@../escape"] {
            assert!(clone("", bad, "@Ok__x__").is_err(), "{bad:?} should be refused as a source");
            assert!(
                clone("", "@Minimal", bad).is_err(),
                "{bad:?} should be refused as a destination"
            );
        }
        // The marker names an entry file, so a name is what it takes and a path is not:
        // nothing here builds a path out of one, and a value with a separator in it cannot
        // be an entry.
        for bad in ["", ".hidden", "has space", "../escape", "sub/dir", "semi;colon"] {
            assert!(set_auto_start("", bad).is_err(), "{bad:?} should be refused as an entry id");
        }
        assert!(valid_entry_id("900-flipperos-Desktop-7.2.0-00249-g26619ffca0bd"));
    }

    /// A real entry, as kernel-install writes it for a profile on this device.
    const ENTRY: &str = "\
# Boot Loader Specification type#1 entry (Flipper One)
title      Desktop 7.2.0-00249-g26619
version    7.2.0-00249-g26619ffca0bd
sort-key   debian
options    root=UUID=b34a8456 audit=0 console=tty1 rootflags=subvol=@Desktop
linux      /@Desktop/usr/lib/modules/7.2.0-00249-g26619ffca0bd/vmlinuz
devicetreedir /@Desktop/usr/lib/linux-image-7.2.0-00249-g26619ffca0bd
initrd     /@Desktop/usr/lib/modules/7.2.0-00249-g26619ffca0bd/initrd
";

    /// What a row is: the profile its command line mounts, and the kernel it names.
    #[test]
    fn an_entry_names_the_subvolume_and_the_kernel_it_boots() {
        let conf = parse_conf("900-flipperos-Desktop-7.2.0-00249-g26619ffca0bd", ENTRY)
            .expect("an entry that mounts a subvolume");
        assert_eq!(conf.subvol, "@Desktop");
        assert_eq!(conf.version, "7.2.0-00249-g26619ffca0bd");
        // What a row shows is the release, trimmed here rather than taken from the title.
        assert_eq!(conf.short, "7.2.0-00249-g26619");

        // devicetreedir must not be read as devicetree, and neither is an overlay.
        assert!(conf.system.is_empty() && conf.user.is_empty());

        // An entry that mounts nothing is not a row: the loader directory holds whatever
        // anyone has put there.
        assert!(parse_conf("stray", "title Nothing\nlinux /vmlinuz\n").is_none());
    }

    /// A long profile label must not cost the kernel its name.
    ///
    /// The title is composed as the label then whatever room is left, so a 24-character
    /// profile leaves one character for the release. Taking a row's kernel from the title
    /// gave every kernel of such a profile the same name, and the selector could not tell
    /// two of them apart.
    #[test]
    fn a_long_profile_label_does_not_swallow_the_kernel_name() {
        let entry = |version: &str| {
            format!(
                "title      Desktop__Desktop-clone__ 7\n\
                 version    {version}\n\
                 options    root=UUID=b34a8456 rootflags=subvol=@Desktop__Desktop-clone__\n\
                 linux      /@Desktop__Desktop-clone__/usr/lib/modules/{version}/vmlinuz\n"
            )
        };
        let a = parse_conf("901-x", &entry("7.3.0-rc2-g4f88cfd50a94")).unwrap();
        let b = parse_conf("901-y", &entry("7.3.0-rc2-gd83595fdc473")).unwrap();

        assert_eq!(a.short, "7.3.0-rc2-g4f88cfd");
        assert_eq!(b.short, "7.3.0-rc2-gd83595f");
        assert_ne!(a.short, b.short, "two kernels of one profile must not share a name");
    }

    /// The kernel release, for the entries that state none.
    #[test]
    fn a_version_comes_from_the_kernel_path_when_the_entry_states_none() {
        let older = "\
options root=UUID=x rootflags=subvol=@Minimal
linux /@Minimal/usr/lib/modules/6.1.172/vmlinuz
";
        let conf = parse_conf("600-flipperos-Minimal-6.1.172", older).unwrap();
        assert_eq!(conf.version, "6.1.172");
        // Short enough to show whole.
        assert_eq!(conf.short, "6.1.172");

        // An image that keeps its kernels in /boot names the release in the file.
        let in_boot = "\
options rootflags=subvol=@Minimal
linux /boot/vmlinuz-7.2.0-ga0d2d145deeb
";
        assert_eq!(parse_conf("x", in_boot).unwrap().version, "7.2.0-ga0d2d145deeb");
    }

    /// Overlays are the entry's own, and a drop-in is the user's.
    ///
    /// Read from the entry rather than from a directory: a profile's overlay files live
    /// inside its subvolume, which is not mounted unless it is the one running, so a
    /// directory walk would report none for every profile but the booted one.
    #[test]
    fn overlays_are_read_from_the_entry_and_split_by_path() {
        let text = "\
options root=UUID=x rootflags=subvol=@No-Graphics
linux /@No-Graphics/usr/lib/modules/7.2.0/vmlinuz
devicetree-overlay /@No-Graphics/usr/lib/rk3576-no-graphics.dtbo /@No-Graphics/etc/kernel/dtbo/mine.dtbo
";
        let conf = parse_conf("500-flipperos-No-Graphics-7.2.0", text).unwrap();
        assert_eq!(conf.system, ["rk3576-no-graphics.dtbo"]);
        assert_eq!(conf.user, ["mine.dtbo"], "a drop-in under /etc/kernel/dtbo is the user's");
    }

    /// The per-subvolume size output is KEY=value pairs, and -q omits REFERENCED.
    #[test]
    fn size_output_is_parsed_from_key_value_pairs() {
        let quick = parse_space("TOTAL=3.6GB UNIQUE=1.1GB\n").unwrap();
        assert_eq!(quick.total, "3.6GB");
        assert_eq!(quick.unique, "1.1GB");
        assert_eq!(quick.referenced, "", "-q skips the compsize walk");

        let full =
            parse_space("TOTAL=2.5GB UNIQUE=0.0B REFERENCED=1.4GB COMPRESSION=1.8\n").unwrap();
        assert_eq!(full.referenced, "1.4GB");

        // The whole-filesystem report has no such pairs, so it must not be mistaken
        // for an answer.
        assert!(parse_space("== subvolumes ==\n@Minimal 1.1GB 2.0GB 3.6GB\n").is_none());
        assert!(parse_space("Error: No such subvolume: @Nope\n").is_none());
    }

    /// A card's listing, as `list-profiles -d` prints it.
    ///
    /// The preamble line before the header has to survive: the booted listing does not
    /// have one. The ids here are the ones the card in the test device actually carries,
    /// and they overlap the internal storage's, which is why a card's row can never wear
    /// the heart: nothing in a listing says which filesystem issued an id.
    #[test]
    fn a_cards_listing_is_tagged_and_never_marked() {
        let listing = "\
Listing /dev/mmcblk0p3, which is not the filesystem you booted from

NAME             KIND     ID   CREATED              LAST USED            RO  PARENT                         ORIGIN
@Desktop         profile  265  2026-08-20 08:44:06  2026-08-26 10:41:34  rw  @Desktop_966_stock (264)       @Desktop_966_stock (264)
@Minimal         profile  263  2026-08-20 08:41:48  never                rw  @Minimal_966_stock (262)       @Minimal_966_stock (262)
";

        // What flipctl passes for a card: no marker, and removable.
        let rows = parse_listing(listing, Medium::Sd, "/dev/mmcblk0p3", "/dev/mmcblk0", "SD");
        assert_eq!(rows.len(), 2, "the preamble must not be read as a row");
        assert!(rows.iter().all(|p| p.medium == Medium::Sd), "every row came off the card");
        assert_eq!(rows[0].name, "@Desktop");
        assert_eq!(rows[0].id, "265");
        assert!(!rows[0].booted, "the card's profile is not what is running");

        // The same ids on the internal storage: the tag is what tells the two apart, not
        // the id, which is why a card's row can never wear the heart.
        let own = parse_listing(listing, Medium::Internal, "", "/dev/sda", "UFS");
        assert!(own[0].medium == Medium::Internal);
    }

    /// A card's rows carry the device that tells them apart from the internal storage's
    /// profiles of the same name.
    #[test]
    fn a_cards_rows_carry_their_device() {
        let listing = "\
NAME             KIND     ID   CREATED              LAST USED  RO  PARENT  ORIGIN
@Desktop         profile  265  2026-08-20 08:44:06  never      rw  -       -
";
        let card = parse_listing(listing, Medium::Sd, "/dev/mmcblk0p3", "/dev/mmcblk0", "SD");
        assert_eq!(card[0].dev, "/dev/mmcblk0p3");
        // What the Info popup's Drive line reads from.
        assert_eq!(card[0].disk, "/dev/mmcblk0");
        assert_eq!(card[0].kind, "SD");
        // The booted filesystem is every tool's default, so its rows name no device.
        let own = parse_listing(listing, Medium::Internal, "", "/dev/sda", "UFS");
        assert!(own[0].dev.is_empty());
    }

    /// What counts as a leftover from a factory reset, and what does not.
    ///
    /// The answer decides what gets deleted, so the stamp's shape is checked rather than
    /// assumed: `@Desktop_old_notes` is somebody's own subvolume.
    #[test]
    fn only_stamped_copies_of_the_booted_profile_are_leftovers() {
        assert!(is_old_backup("@Desktop_old_2026-08-27_14-31-05", "@Desktop"));
        // create-profile adds a counter when two land in the same second.
        assert!(is_old_backup("@Desktop_old_2026-08-27_14-31-05_2", "@Desktop"));

        assert!(!is_old_backup("@Desktop_old_notes", "@Desktop"), "not a stamp");
        assert!(!is_old_backup("@Desktop_old_2026-8-27_14-31-05", "@Desktop"), "short month");
        assert!(
            !is_old_backup("@Desktop_old_2026-08-27_14-31-05_x", "@Desktop"),
            "counter is digits"
        );
        assert!(!is_old_backup("@Desktop", "@Desktop"), "the profile itself");
        assert!(
            !is_old_backup("@Minimal_old_2026-08-27_14-31-05", "@Desktop"),
            "another profile's leftover may be someone's way back"
        );
    }

    /// An entry file name carries boot-counting state, and the id survives it.
    ///
    /// The counter moves under us -- every attempt renames the file -- so anything that
    /// remembers an entry has to remember the id, and anything that reads one has to take
    /// the counter off the name first.
    #[test]
    fn a_boot_counter_is_part_of_the_name_and_not_of_the_id() {
        let id = "900-flipperos-Desktop-7.2.0-00249-g26619ffca0bd";
        assert_eq!(
            split_counter(&format!("{id}+3-0.conf")),
            (id.to_string(), Some(3)),
            "freshly armed: three tries, none spent"
        );
        assert_eq!(split_counter(&format!("{id}+1-2.conf")), (id.to_string(), Some(1)));
        assert_eq!(
            split_counter(&format!("{id}+0-3.conf")),
            (id.to_string(), Some(0)),
            "spent every try, which is what 'bad' means"
        );
        assert_eq!(
            split_counter(&format!("{id}.conf")),
            (id.to_string(), None),
            "no counter at all: a good boot blessed it"
        );

        // A name nobody here wrote is not a reason to call an entry bad and refuse it.
        assert_eq!(split_counter("weird+notanumber.conf"), ("weird".to_string(), None));
    }

    /// The boot order, which is the whole of the menu's state.
    ///
    /// The same four rules `libs/flipper-blsname.sh` sorts by in shell, so the menu and the
    /// tools always agree about what boots. Pinned here because the failure is invisible:
    /// every entry still boots, just not the one anybody chose.
    #[test]
    fn the_first_entry_is_the_one_that_boots() {
        let conf = |file: &str, version: &str, key: &str, at: u64, tries: Option<u32>| Conf {
            id: split_counter(file).0,
            version: version.to_string(),
            file: file.to_string(),
            key: key.to_string(),
            tries,
            at,
            ..Default::default()
        };

        // The device as it stands: @Desktop boots by itself (autoboot digit 0) and has two
        // kernels, the chosen one at rank 0; the other profiles follow by band.
        let desktop_new = conf(
            "900-flipperos-Desktop-7.2.0-00249+3-0.conf",
            "7.2.0-00249",
            "debian-0100-Desktop-0",
            200,
            Some(3),
        );
        let desktop_old = conf(
            "900-flipperos-Desktop-7.2.0-ga0d2.conf",
            "7.2.0-ga0d2",
            "debian-0100-Desktop-1",
            100,
            None,
        );
        let tv = conf(
            "800-flipperos-TV-Media-Box-7.2.0-ga0d2.conf",
            "7.2.0-ga0d2",
            "debian-1200-TV-Media-Box-0",
            100,
            None,
        );
        let minimal = conf(
            "600-flipperos-Minimal-7.2.0-ga0d2.conf",
            "7.2.0-ga0d2",
            "debian-1400-Minimal-0",
            100,
            None,
        );

        let mut order: Vec<&Conf> = vec![&minimal, &tv, &desktop_old, &desktop_new];
        sort_confs(&mut order);
        assert_eq!(
            order.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(),
            [
                "debian-0100-Desktop-0",
                "debian-0100-Desktop-1",
                "debian-1200-TV-Media-Box-0",
                "debian-1400-Minimal-0"
            ],
            "the autoboot digit leads, then the band, then the rank"
        );

        // Every try spent: the entry sorts last however good its key, and the kernel that
        // was booting before leads again. This is the fallback, and it needs no state.
        let failed = conf(
            "900-flipperos-Desktop-7.2.0-00249+0-3.conf",
            "7.2.0-00249",
            "debian-0100-Desktop-0",
            200,
            Some(0),
        );
        let mut order: Vec<&Conf> = vec![&failed, &desktop_old, &tv];
        sort_confs(&mut order);
        assert_eq!(
            order.first().map(|c| c.file.as_str()),
            Some("900-flipperos-Desktop-7.2.0-ga0d2.conf"),
            "a kernel that will not boot hands the device back"
        );
        assert_eq!(order.last().map(|c| c.tries), Some(Some(0)));

        // A higher version leads, whenever the version says anything: an old kernel rebuilt
        // today must not outrank a new one just for being newer on disk.
        let old_rebuilt = conf(
            "900-flipperos-Desktop-6.1.172.conf",
            "6.1.172",
            "debian-0100-Desktop-1",
            900,
            None,
        );
        let mut order: Vec<&Conf> = vec![&old_rebuilt, &desktop_old];
        sort_confs(&mut order);
        assert_eq!(
            order.first().map(|c| c.file.as_str()),
            Some("900-flipperos-Desktop-7.2.0-ga0d2.conf"),
            "7.2.0 leads 6.1.172 whatever the file dates say"
        );

        // Two entries a build wrote in the same second, with keys that cannot separate them
        // either: newest first, then the name descending, and never an arbitrary answer.
        let a = conf(
            "900-flipperos-Desktop-7.2.0-a.conf",
            "7.2.0-a",
            "debian-0100-Desktop-1",
            100,
            None,
        );
        let b = conf(
            "900-flipperos-Desktop-7.2.0-b.conf",
            "7.2.0-b",
            "debian-0100-Desktop-1",
            100,
            None,
        );
        let newer = conf(
            "900-flipperos-Desktop-7.2.0-c.conf",
            "7.2.0-c",
            "debian-0100-Desktop-1",
            500,
            None,
        );
        let mut order: Vec<&Conf> = vec![&a, &b, &newer];
        sort_confs(&mut order);
        assert_eq!(
            order.iter().map(|c| c.file.as_str()).collect::<Vec<_>>(),
            [
                "900-flipperos-Desktop-7.2.0-c.conf",
                "900-flipperos-Desktop-7.2.0-b.conf",
                "900-flipperos-Desktop-7.2.0-a.conf"
            ]
        );
    }

    /// The sort-key is read off the entry, since that is where the order lives.
    #[test]
    fn an_entry_carries_the_key_that_orders_it() {
        let text = "\
title      Desktop 7.2.0-00249-g26619
version    7.2.0-00249-g26619ffca0bd
sort-key   debian-0100-Desktop-0
options    root=UUID=x rootflags=subvol=@Desktop flipper.entry=900-flipperos-Desktop-7.2.0-00249-g26619ffca0bd
linux      /@Desktop/usr/lib/modules/7.2.0-00249-g26619ffca0bd/vmlinuz
";
        let conf = parse_conf("900-flipperos-Desktop-7.2.0-00249-g26619ffca0bd+3-0.conf", text)
            .expect("an entry that mounts a subvolume");
        assert_eq!(conf.key, "debian-0100-Desktop-0");
        assert_eq!(conf.tries, Some(3));
        assert_eq!(conf.id, "900-flipperos-Desktop-7.2.0-00249-g26619ffca0bd");
        assert_eq!(conf.file, "900-flipperos-Desktop-7.2.0-00249-g26619ffca0bd+3-0.conf");
        assert_eq!(conf.subvol, "@Desktop");
        assert_eq!(conf.short, "7.2.0-00249-g26619");
    }
}

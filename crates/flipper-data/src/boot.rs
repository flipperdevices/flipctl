//! The boot profiles and their kernels, as the boot tools list them, and the rules
//! for their settings and names.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    /// Subvolume name, e.g. `@Basic` or `@Basic__My-Games__`.
    pub name: String,
    /// The profile currently running.
    pub booted: bool,
    /// Subvolume id, which is also what the boot marker records.
    pub id: String,
    pub created: String,
    /// `now` for the booted one, `never` if it has not been, else a timestamp.
    pub last_used: String,
    pub parent: String,
    /// `origin_stock_name`, from which the base name and the icon are derived.
    pub origin: String,
    /// Its boot entries, in boot order: `entries[0]` is the kernel this profile boots.
    /// Empty for a profile with no kernel the menu will show, which has no row.
    pub entries: Vec<Entry>,
    /// Whether this profile is the one that boots when nobody presses anything: its
    /// entries carry the autoboot digit, and one of them is first on the machine.
    pub auto_boot: bool,
    /// What its filesystem is sitting on. Anything but `Internal` can be listed and
    /// booted, but never marked: see `stores`.
    pub medium: Medium,
    /// The partition it lives on, e.g. `/dev/mmcblk0p3`. Empty for the filesystem
    /// this system booted from, which every tool takes as its default.
    pub dev: String,
    /// The drive that partition is on, e.g. `/dev/sda`, and what to call it.
    pub disk: String,
    pub kind: &'static str,
    /// Which of `SWAP` its root is set to.
    pub swap: usize,
}

impl Profile {
    /// Whether every kernel the menu shows for it has spent its tries.
    ///
    /// Spent entries sort last, so the first one being spent means all of them are. Such a
    /// profile boots only when asked for by hand, and a clean boot that way blesses it again.
    pub fn failed(&self) -> bool {
        self.entries.first().is_some_and(Entry::bad)
    }
}

/// One boot entry: one kernel of one profile, as its file states it.
///
/// `id` is the file name without its boot counter or `.conf`, which is what
/// `boot-profile` and `set-boot-order` take and what stays the same across attempts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    /// The kernel release it names, e.g. `7.2.0-00249-g26619ffca0bd`.
    pub version: String,
    /// The same release, trimmed to what a menu line shows. Taken from `version`
    /// and never from the entry's `title`: a title is the profile's label, and the
    /// version gets only the room the label leaves it, which for a long profile
    /// name is a single character and names no kernel at all.
    pub short: String,
    /// The `sort-key`, which is where the order lives. Read, never written here.
    pub key: String,
    /// Tries left from the file name's boot counter; `None` for an entry that a good
    /// boot has blessed, `Some(0)` for one that has spent every attempt.
    pub tries: Option<u32>,
    /// Overlays the entry applies: shipped with the image, and added by hand.
    pub system: Vec<String>,
    pub user: Vec<String>,
    /// Where its device trees and overlays live, and the file it is written in: what
    /// changing one of its settings has to edit.
    pub dtdir: String,
    pub file: String,
    /// The `options` line, verbatim: the command line it boots with.
    pub options: String,
    /// When its file was written, in seconds since the epoch. Which kernel is newest,
    /// since git-describe releases do not compare; see `order`.
    pub at: u64,
}

impl Entry {
    /// Whether every attempt is spent. The spec calls it 'bad': it sorts after
    /// everything else and boots only if somebody asks for it by name.
    pub fn bad(&self) -> bool {
        self.tries == Some(0)
    }

    /// What a screen says about this kernel beside its version, or nothing.
    ///
    /// Nothing where the entry carries no counter, because the file says nothing: the
    /// spec makes an entry good by REMOVING its counter, so one that a boot blessed and
    /// one that was never counted are identical on disk. Naming that state would be
    /// claiming to know which, and `set-boot-order --list` prints the same dash for the
    /// same reason.
    pub fn state(&self) -> Option<&'static str> {
        match self.tries {
            None => None,
            Some(0) => Some("failed"),
            Some(_) => Some("untried"),
        }
    }
}

/// Which kernels the menu offers.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Kernels {
    /// `MIN_KERNEL` and newer, which is every kernel this board is run on.
    #[default]
    Modern,
    /// Every entry there is, whatever kernel it names: `--all-kernels`.
    All,
}

/// The oldest kernel the menu offers, as major and minor.
///
/// This device runs mainline; the 6.1 BSP entries an older image left on disk boot
/// nothing anybody wants, and a menu is a list of things worth choosing. They are
/// hidden rather than removed, because the files are not ours to delete, and
/// `--all-kernels` brings them back for a bisect.
pub const MIN_KERNEL: (u32, u32) = (7, 0);

/// What a filesystem is sitting on.
///
/// Kept apart because they are not interchangeable to a person holding the device: a
/// profile on the machine's own storage is the machine, one on a card is something
/// they put in and can take out again. Each kind gets its own icon; until the design
/// has them, everything that is not internal borrows the card's.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Medium {
    /// The machine's own storage: UFS here, or soldered eMMC elsewhere.
    #[default]
    Internal,
    /// An SD card.
    Sd,
    /// A USB stick or disk.
    Usb,
    /// A SATA or NVMe drive.
    Ssd,
}

impl Medium {
    /// Which of the four, as the Slint row wants it: 0 internal, 1 card, 2 USB, 3 drive.
    pub fn as_i32(self) -> i32 {
        match self {
            Medium::Internal => 0,
            Medium::Sd => 1,
            Medium::Usb => 2,
            Medium::Ssd => 3,
        }
    }
}

/// Everything the boot menu reads: the profiles, and which of their entries boots.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    /// Profiles in the order `list-profiles` reports them, each carrying its own
    /// entries in boot order. A profile whose every kernel is hidden keeps its place
    /// with no entries: it has no row, and a name check still has to see it.
    pub profiles: Vec<Profile>,
    /// Which profile boots when nobody presses anything: the one holding the first
    /// entry on the machine's own storage. None when nothing is bootable there.
    pub first: Option<usize>,
    /// How many entries this listing left out for naming a kernel below
    /// `MIN_KERNEL`. Reported once by whoever asked, not per profile.
    pub hidden: usize,
}

// ── Video out ──────────────────────────────────────────────────────────────

/// What the Video Out line offers, and the overlay each choice applies.
///
/// A table rather than a search of the overlay directory: a `.dtbo` says nothing
/// about what it does, and that directory holds every board's, so "video" in a file
/// name is as likely to be another machine's demo panel as this one's HDMI.
///
/// The first applies nothing, because the base tree already wires HDMI to the 4K pipe
/// and DP to the 2.5K one. The second swaps them. The third disables the display
/// pipeline, both PHYs and the HDMI and DP audio cards, and leaves the GPU up for the
/// panel that is soldered on. Both overlays are SoC nodes from rk3576.dtsi rather than
/// board ones, which is why they are offered whatever board the profile is for.
///
/// User overlays are not part of this. What somebody dropped into /etc/kernel/dtbo is
/// theirs, `add-dtbo` is what manages it, and this touches only the overlays an entry
/// carries because the image put them there.
pub const VIDEO_OUT: &[(&str, &str)] =
    &[("", "HDMI 4k"), ("rk3576-dp-4k-hdmi-2.5k", "DisplayPort 4k"), ("rk3576-no-graphics", "Off")];

/// Which of them a profile is on: what its newest entry that this setting is written
/// to says, so the row reads back what the write put there.
pub fn video_out_for(p: &Profile) -> usize {
    p.entries.iter().find(|e| version_at_least(&e.version, MIN_KERNEL)).map_or(0, video_out_of)
}

// ── GPIO header ────────────────────────────────────────────────────────────

/// What a GPIO header bus takes: each signal's role, empty for a lone output, and the
/// pin it is on.
pub type HeaderPins = &'static [(&'static str, &'static str)];

/// The buses the GPIO header can carry: the overlay that enables each, its name, and
/// its signals.
///
/// Two that share a pin cannot both be on, since the second to probe finds its pins
/// taken. Pins are named as the header's pinout diagram prints them, GPIO4's port and
/// bit, which is also how the ext_gpio lines are named.
#[rustfmt::skip]
pub const GPIO_HEADER: &[(&str, &str, HeaderPins)] = &[
    ("rk3576-flipper-one-uart2",   "UART2",    &[("TX", "B5"), ("RX", "B4")]),
    ("rk3576-flipper-one-uart5",   "UART5",    &[("TX", "B0"), ("RX", "B1")]),
    ("rk3576-flipper-one-uart6",   "UART6",    &[("TX", "A4"), ("RX", "A6")]),
    ("rk3576-flipper-one-i2c3",    "I2C3",     &[("SCL", "B5"), ("SDA", "B4")]),
    ("rk3576-flipper-one-i2c4",    "I2C4",     &[("SCL", "A4"), ("SDA", "A6")]),
    ("rk3576-flipper-one-pwm2ch4", "PWM2 ch4", &[("", "A3")]),
    ("rk3576-flipper-one-pwm2ch5", "PWM2 ch5", &[("", "A2")]),
    ("rk3576-flipper-one-pwm2ch6", "PWM2 ch6", &[("", "A7")]),
    ("rk3576-flipper-one-pwm2ch7", "PWM2 ch7", &[("", "B3")]),
];

/// Which of them a profile has on, read from the same entry Video Out reads.
pub fn gpio_header_for(p: &Profile) -> Vec<bool> {
    p.entries
        .iter()
        .find(|e| version_at_least(&e.version, MIN_KERNEL))
        .map_or_else(|| vec![false; GPIO_HEADER.len()], gpio_header_of)
}

/// Whether turning `at` on would take a header pin one of the others in `on` holds.
pub fn gpio_header_clash(on: &[bool], at: usize) -> bool {
    let Some((_, _, pins)) = GPIO_HEADER.get(at) else { return false };
    GPIO_HEADER.iter().enumerate().any(|(i, (_, _, theirs))| {
        i != at
            && on.get(i).copied().unwrap_or(false)
            && theirs.iter().any(|(_, theirs)| pins.iter().any(|(_, mine)| mine == theirs))
    })
}

// ── RAM ────────────────────────────────────────────────────────────────────

/// What the RAM line offers, and the `mem=` each choice boots with.
///
/// Smallest first, so Right gives more. The last is all of it and writes no argument at
/// all, which is also what an entry without one reads as. The default has to cost
/// nothing: `mem=` is fixed when the kernel boots, so a profile that carries one can
/// never be pivoted into from a kernel started without it, and has to be kexec'd.
pub const RAM: &[(&str, &str)] = &[("2G", "2 GB"), ("4G", "4 GB"), ("6G", "6 GB"), ("", "8 GB")];

/// The choice that is all of it.
pub const RAM_ALL: usize = RAM.len() - 1;

/// Which of them a profile is on: what its newest entry that this setting is written
/// to says, so the row reads back what the write put there.
pub fn ram_for(p: &Profile) -> usize {
    p.entries
        .iter()
        .find(|e| version_at_least(&e.version, MIN_KERNEL))
        .map_or(RAM_ALL, |e| ram_of(&e.options))
}

// ── Swap ───────────────────────────────────────────────────────────────────

/// What the Swap line offers: none, the shared swap file in @swap, or that file with
/// zswap's compressed pool in front of it.
///
/// Kept in the profile's own root rather than on its command line, so a profile is
/// still pivoted into whatever it is set to: whichever way it is entered, it is its own
/// systemd that reads its own fstab and tmpfiles.d.
pub const SWAP: &[&str] = &["Off", "On", "ZSwap"];

/// What the row shows.
///
/// One a user derived is named `@Base__label__` and shows its label in brackets,
/// so a clone is visibly a clone. A build an update kept shows as the profile it
/// was, then "obsolete" and its build. Anything else shows its plain name.
///
/// A dash reads as a space either way. boot_menu.js only does that inside the
/// brackets, which leaves an image called `@TV-Media-Box` reading as a subvolume
/// name rather than as a name; every profile is spelled the same way here.
pub fn display_name(name: &str) -> String {
    if let Some((profile, build)) = obsolete_of(name) {
        return format!("{} obsolete {build}", display_name(profile));
    }
    let raw = name.trim_start_matches('@');
    match raw.split_once("__") {
        Some((_, rest)) => match rest.strip_suffix("__") {
            Some(label) => format!("[{}]", label.replace('-', " ")),
            None => raw.replace('-', " "),
        },
        None => raw.replace('-', " "),
    }
}

// ── Sizes and details, for the Info popup ──────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Space {
    /// Freed by deleting this subvolume alone, uncompressed.
    pub unique: String,
    /// Real on-disk size, compressed. Counts shared extents, so not additive.
    pub referenced: String,
    /// Apparent size, uncompressed.
    pub total: String,
}

/// The destination name a clone of `p` should take.
///
/// `@Base__label__`, with the label derived from the source and a number appended
/// if that is taken, so cloning twice does not fail on a name collision.
pub fn clone_dest(p: &Profile, existing: &[Profile]) -> String {
    let base = {
        let b = origin_base(&p.origin);
        if b.is_empty() {
            p.name.trim_start_matches('@').to_string()
        } else {
            b
        }
    };
    let raw = p.name.trim_start_matches('@');
    let src = match raw.split_once("__") {
        Some((_, rest)) => rest.trim_end_matches('_').to_string(),
        None => raw.to_string(),
    };
    let safe: String =
        src.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    let taken = |n: &str| existing.iter().any(|e| e.name == n);
    let first = format!("@{base}__{safe}-clone__");
    if !taken(&first) {
        return first;
    }
    (2..).map(|n| format!("@{base}__{safe}-clone-{n}__")).find(|c| !taken(c)).unwrap_or(first)
}

/// The name a rename to `text` would produce, or empty if the text carries no
/// usable label.
pub fn rename_dest(p: &Profile, text: &str) -> String {
    let label = encode_label(text);
    if label.is_empty() {
        return String::new();
    }
    let base = {
        let b = origin_base(&p.origin);
        if b.is_empty() {
            p.name.trim_start_matches('@').split("__").next().unwrap_or("").to_string()
        } else {
            b
        }
    };
    format!("@{base}__{label}__")
}

/// Whether a kernel release is `min` or newer, on major and minor alone.
///
/// Ours are git-describe strings -- `7.2.0-00249-g26619ffca0bd` -- so only the numbers
/// before the first dash compare at all. That is enough for the question being asked,
/// which is whether an entry names a 6.1 BSP kernel or a mainline one.
///
/// A release that will not parse counts as new enough: a hidden row cannot be booted,
/// so the safer of the two mistakes is to show one kernel too many.
pub fn version_at_least(version: &str, min: (u32, u32)) -> bool {
    // A release that will not parse ranks 0 and would fail every comparison, so it is
    // answered before the numbers are looked at.
    if version
        .split('-')
        .next()
        .and_then(|n| n.split('.').next())
        .is_none_or(|major| major.parse::<u32>().is_err())
    {
        return true;
    }
    let (major, minor, _) = version_rank(version);
    (major, minor) >= min
}

/// Which of them an entry is on, as an index into `VIDEO_OUT`.
pub fn video_out_of(entry: &Entry) -> usize {
    VIDEO_OUT
        .iter()
        .position(|(name, _)| {
            !name.is_empty() && entry.system.iter().any(|o| o == &format!("{name}.dtbo"))
        })
        .unwrap_or(0)
}

/// Which of them an entry carries, one flag per row of `GPIO_HEADER`.
pub fn gpio_header_of(entry: &Entry) -> Vec<bool> {
    GPIO_HEADER
        .iter()
        .map(|(name, _, _)| entry.system.iter().any(|o| o == &format!("{name}.dtbo")))
        .collect()
}

/// Which of them a command line is on. The last `mem=` counts, as the kernel takes it,
/// and a value not in the table reads as the default.
pub fn ram_of(options: &str) -> usize {
    let value = options
        .split_whitespace()
        .filter_map(|a| a.strip_prefix("mem="))
        .next_back()
        .unwrap_or_default();
    RAM.iter().position(|(v, _)| *v == value).unwrap_or(RAM_ALL)
}

/// The base name inside an origin, e.g. `@Basic_968_stock` gives `Basic`.
pub fn origin_base(origin: &str) -> String {
    let trimmed = origin.trim_start_matches('@');
    let Some(rest) = trimmed.strip_suffix("_stock") else {
        return String::new();
    };
    // What remains is `<base>_<build>`; the build is all digits.
    match rest.rsplit_once('_') {
        Some((base, build)) if !build.is_empty() && build.chars().all(|c| c.is_ascii_digit()) => {
            base.to_string()
        }
        _ => String::new(),
    }
}

/// A build `update-profile` kept, named `<profile>-obsolete-<build>`: the profile it
/// was, and the build. The name sorts right after the profile's own.
pub fn obsolete_of(name: &str) -> Option<(&str, &str)> {
    let (profile, build) = name.rsplit_once("-obsolete-")?;
    let digits = !build.is_empty() && build.bytes().all(|b| b.is_ascii_digit());
    (digits && !profile.trim_start_matches('@').is_empty()).then_some((profile, build))
}

/// Free text to a subvolume label: spaces become dashes and anything else that is
/// not a letter, a digit or a dash is dropped.
pub fn encode_label(text: &str) -> String {
    let collapsed: String = text
        .trim()
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    // A run of spaces became a run of dashes, and leading or trailing dashes are
    // not part of a name.
    let mut out = String::new();
    for c in collapsed.chars() {
        if c == '-' && out.ends_with('-') {
            continue;
        }
        out.push(c);
    }
    out.trim_matches('-').to_string()
}

/// A kernel release as major, minor and patch, for comparing two of them.
///
/// Only the numbers before the first dash: what follows is a git-describe suffix, and
/// `libs/flipper-blsname.sh` reads the same three numbers out of it in shell. A release
/// with no numbers ranks below every real one and is still bootable by name.
pub fn version_rank(version: &str) -> (u32, u32, u32) {
    let numbers = version.split('-').next().unwrap_or_default();
    let mut parts = numbers.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// `YYYY-MM-DD HH:MM:SS` as a Unix timestamp, treated as UTC.
///
/// Written out rather than pulled from a crate: the only timestamps here come
/// from one tool in one format, and the comparison is against wall-clock seconds.
pub fn parse_stamp(s: &str) -> Option<i64> {
    let (date, time) = s.trim().split_once(' ')?;
    let mut d = date.split('-');
    let (y, m, day) = (
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<i64>().ok()?,
    );
    let mut t = time.split(':');
    let (hh, mm, ss) = (
        t.next()?.parse::<i64>().ok()?,
        t.next()?.parse::<i64>().ok()?,
        t.next().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0),
    );
    Some(days_from_civil(y, m, day) * 86400 + hh * 3600 + mm * 60 + ss)
}

/// Howard Hinnant's civil-to-days conversion, which is exact and short.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Whether a profile is one a user made, which is the `@Base__label__` shape the
/// list shows in brackets, or a build an update kept for the user to go back to.
///
/// Everything else is an image: a factory profile, whose name is what ties it to
/// its stock, or a subvolume made outside this menu. Neither may be renamed or
/// deleted.
pub fn is_user_profile(name: &str) -> bool {
    label_of(name).is_some() || obsolete_of(name).is_some()
}

/// The label inside a `@Base__label__` name, if it has one.
pub fn label_of(name: &str) -> Option<&str> {
    let raw = name.trim_start_matches('@');
    let (_, rest) = raw.split_once("__")?;
    let label = rest.strip_suffix("__")?;
    (!label.is_empty()).then_some(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value not in the table reads as the default rather than as some other row,
    /// and the last of several is the one the kernel takes.
    #[test]
    fn an_unknown_value_reads_as_the_default() {
        assert_eq!(ram_of("root=x mem=3G"), RAM_ALL);
        assert_eq!(ram_of("mem=2G root=x mem=6G"), 2);
    }

    /// Buses that share a header pin clash; ones that do not, do not.
    #[test]
    fn buses_sharing_a_pin_clash() {
        let header = |names: &[&str]| -> Vec<bool> {
            GPIO_HEADER.iter().map(|(_, label, _)| names.contains(label)).collect()
        };
        let at = |label: &str| GPIO_HEADER.iter().position(|(_, l, _)| *l == label).unwrap();
        assert!(gpio_header_clash(&header(&["UART6"]), at("I2C4")));
        assert!(gpio_header_clash(&header(&["I2C3"]), at("UART2")));
        assert!(!gpio_header_clash(&header(&["UART6", "I2C3"]), at("UART5")));
        assert!(
            !gpio_header_clash(&header(&["I2C4"]), at("I2C4")),
            "a bus does not clash with itself"
        );
    }

    /// A user profile shows its label in brackets; a factory one shows its name.
    #[test]
    fn a_derived_profile_is_named_by_its_label() {
        assert_eq!(display_name("@Minimal"), "Minimal");
        assert_eq!(display_name("@Desktop__My-Games__"), "[My Games]");
        // A dash is a space in every name, not only inside a label.
        assert_eq!(display_name("@No-Graphics"), "No Graphics");
    }

    /// A build an update kept shows as the profile it was, then "obsolete" and its build,
    /// and is the user's to rename or delete. Its name sorts right after the profile's.
    #[test]
    fn a_kept_build_is_named_obsolete() {
        assert_eq!(display_name("@Desktop-obsolete-1230"), "Desktop obsolete 1230");
        assert_eq!(
            display_name("@Desktop__Desktop-clone__-obsolete-1230"),
            "[Desktop clone] obsolete 1230"
        );
        assert_eq!(display_name("@No-Graphics-obsolete-1219"), "No Graphics obsolete 1219");
        assert!(is_user_profile("@Desktop-obsolete-1230"));
        assert!(is_user_profile("@Desktop__Desktop-clone__-obsolete-1230"));
        // Only a build number after "-obsolete-" makes one.
        assert!(!is_user_profile("@Desktop-obsolete-new"));
        assert!(!is_user_profile("@-obsolete-1230"));
        assert_eq!(display_name("@Desktop-obsolete-new"), "Desktop obsolete new");
        let mut names = ["@Desktop__Desktop-clone__-obsolete-1230", "@Desktop__Desktop-clone__"];
        names.sort();
        assert_eq!(names[0], "@Desktop__Desktop-clone__");
    }

    /// The icon is keyed by the origin's base name, which only a stock name has.
    #[test]
    fn an_origin_base_is_a_stock_name() {
        assert_eq!(origin_base("@Desktop_968_stock"), "Desktop");
        assert_eq!(origin_base("@Desktop"), "", "not a stock name");
    }

    /// A clone gets a fresh name, and cloning twice does not collide.
    #[test]
    fn a_clone_is_named_from_its_source() {
        let src = Profile {
            name: "@Minimal".into(),
            origin: "@Minimal_968_stock".into(),
            ..Default::default()
        };
        let existing = vec![src.clone()];
        let first = clone_dest(&src, &existing);
        assert_eq!(first, "@Minimal__Minimal-clone__");

        // With that one taken, the next gets a number rather than failing.
        let mut existing = existing;
        existing.push(Profile { name: first.clone(), ..Default::default() });
        assert_eq!(clone_dest(&src, &existing), "@Minimal__Minimal-clone-2__");

        // A clone of a clone reads from its label, not the whole subvolume name.
        let clone = Profile {
            name: "@Desktop__My-Games__".into(),
            origin: "@Desktop_968_stock".into(),
            ..Default::default()
        };
        assert_eq!(clone_dest(&clone, &[]), "@Desktop__My-Games-clone__");
    }

    /// An image made outside the menu shows its name, and only a user profile is in
    /// brackets.
    #[test]
    fn only_a_user_profile_is_in_brackets() {
        assert_eq!(display_name("@Desktop_Computer"), "Desktop_Computer");
        assert_eq!(display_name("@TV-Media-Box"), "TV Media Box");
        assert_eq!(display_name("@TV-Media-Box__TV-Media-Box-clone__"), "[TV Media Box clone]");
    }

    /// A rename is a `@Base__label__` name built from the origin.
    #[test]
    fn a_rename_builds_a_name_from_the_origin_base() {
        let p = Profile {
            name: "@TV-Media-Box__movie-night__".into(),
            origin: "@TV-Media-Box_968_stock".into(),
            ..Default::default()
        };
        assert_eq!(rename_dest(&p, "Movie Night 2"), "@TV-Media-Box__Movie-Night-2__");
        // Punctuation is not part of a subvolume name, and the edges are trimmed.
        assert_eq!(encode_label("  hello, world!  "), "hello-world");
        assert_eq!(encode_label("***"), "");
        // Nothing usable in the text means no destination, which is what refuses the
        // commit.
        assert_eq!(rename_dest(&p, "  "), "");
    }

    /// Old kernels are hidden, and an unreadable version is not.
    ///
    /// The releases are git-describe strings, so only the numbers before the first dash
    /// compare: that is enough to tell a BSP kernel from a mainline one, which is the
    /// question the menu asks. A release that will not parse is shown, because a hidden
    /// row cannot be booted and showing one kernel too many is the safer mistake.
    #[test]
    fn only_the_kernels_worth_choosing_are_offered() {
        for old in ["6.1.172", "6.16.0-rc1", "0.1"] {
            assert!(!version_at_least(old, (7, 0)), "{old} is older than 7.0");
        }
        for new in ["7.2.0-00249-g26619ffca0bd", "7.2.0-ga0d2d145deeb", "7.0", "8.1.0"] {
            assert!(version_at_least(new, (7, 0)), "{new} is 7.0 or newer");
        }
        for unreadable in ["", "mainline", "v7.2.0"] {
            assert!(
                version_at_least(unreadable, (7, 0)),
                "{unreadable:?} does not parse, so it is shown"
            );
        }
    }

    /// What an entry says about itself, which the Config screen shows beside its version.
    #[test]
    fn an_entry_reports_whether_its_boot_is_proven() {
        let armed = Entry { tries: Some(3), ..Default::default() };
        let tried = Entry { tries: Some(1), ..Default::default() };
        let spent = Entry { tries: Some(0), ..Default::default() };
        let blessed = Entry { tries: None, ..Default::default() };

        assert_eq!(armed.state(), Some("untried"));
        assert_eq!(tried.state(), Some("untried"));
        assert_eq!(spent.state(), Some("failed"));
        assert_eq!(
            blessed.state(),
            None,
            "no counter says nothing: blessed and never-counted are the same file"
        );

        assert!(spent.bad(), "an entry with no tries left sorts last");
        assert!(!armed.bad() && !tried.bad() && !blessed.bad());
    }

    /// A profile fails when its first entry is spent, which, spent entries sorting last,
    /// means every one is. One spent kernel beside a good one still boots the good one.
    #[test]
    fn a_profile_fails_only_when_every_kernel_is_spent() {
        let spent = Entry { tries: Some(0), ..Default::default() };
        let good = Entry { tries: None, ..Default::default() };
        let with = |entries: Vec<Entry>| Profile { entries, ..Default::default() };

        assert!(with(vec![spent.clone()]).failed());
        assert!(with(vec![spent.clone(), spent.clone()]).failed());
        assert!(!with(vec![good.clone(), spent]).failed(), "the good kernel still boots");
        assert!(!with(vec![good]).failed());
        assert!(!with(vec![]).failed(), "no kernel shown is no row, not a failure");
    }

    /// Versions compare by number, and one that does not parse ranks lowest.
    #[test]
    fn a_version_ranks_by_number() {
        assert!(version_rank("7.10.0") > version_rank("7.9.0"));
        assert_eq!(version_rank("mainline"), (0, 0, 0));
    }
}

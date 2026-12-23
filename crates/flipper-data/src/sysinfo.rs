//! What Settings shows about the machine: its storage, battery, interfaces and
//! routes, and what the installer put on it.

// ── Routing ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// "IPv4" or "IPv6", as the prototype labels them.
    pub family: &'static str,
    pub gateway: String,
    pub dev: String,
    pub metric: Option<i32>,
}

// ── Disk ───────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub device: String,
    pub mounted: bool,
    pub used_gb: f32,
    pub total_gb: f32,
}

// ── Battery ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    pub available: bool,
    /// "Charging", "Discharging", "Full", ... straight from sysfs.
    pub status: String,
    pub capacity: Option<i32>,
    /// Volts, amps and watts, each to three decimals as the prototype reports.
    pub voltage: Option<f32>,
    pub current: Option<f32>,
    pub power: Option<f32>,
    /// Amp-hours.
    pub charge_now: Option<f32>,
    pub charge_full: Option<f32>,
    pub time_to_empty: Option<i64>,
    pub time_to_full: Option<i64>,
    /// Tenths of a degree Celsius, as sysfs reports it.
    pub temp: Option<i64>,
}

// ── Ethernet ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Iface {
    /// Kernel name, e.g. `end0` or `flipusb0`.
    pub name: String,
    /// True only with a carrier: an interface that is up but unplugged is not a
    /// connection, and the prototype's `isConnected` says the same.
    pub connected: bool,
    /// Negotiated link rate in Mbit/s, or None when down.
    pub speed: Option<i64>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    /// NetworkManager's `ipv4.method`: auto, manual, shared, link-local.
    pub method: String,
    pub gateway: String,
    pub dns: Vec<String>,
    pub mac: String,
    pub mtu: Option<i64>,
}

/// Display name, from `ifaceDisplayName`: `end0` reads as ETH0 and the USB gadget
/// as USB ETH, because "flipusb0" means nothing to a person holding the device.
pub fn iface_display_name(name: &str) -> String {
    if name.starts_with("flipusb") {
        return "USB ETH".into();
    }
    match name.strip_prefix("end") {
        Some(n) => format!("ETH{n}"),
        None => name.to_uppercase(),
    }
}

/// A byte count as the prototype's `formatBytes`: three significant figures, with
/// the decimals dropped once the number is big enough not to need them.
///
/// Decimal steps, not the prototype's 1024: it divided by 1024 and labelled the
/// result KB, MB, GB, which reads as a different number from the one a desktop shows
/// for the same counter. The labels were always the decimal ones; now the arithmetic
/// matches them.
pub fn format_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut num = n as f64;
    let mut u = 0;
    while num >= 1000.0 && u < UNITS.len() - 1 {
        num /= 1000.0;
        u += 1;
    }
    let s = if num >= 100.0 || u == 0 {
        format!("{num:.0}")
    } else if num >= 10.0 {
        format!("{num:.1}")
    } else {
        format!("{num:.2}")
    };
    format!("{s} {}", UNITS[u])
}

// ── System info ─────────────────────────────────────────────────────────────

/// What Settings > System info shows: what the machine is, what it runs, its
/// storage, its radios and their addresses, and how long it has been up.
///
/// All of it from files and two ioctls a user may make, with no tool run: it is read
/// every couple of seconds on a thread, and most of it never changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct System {
    pub model: String,
    pub hostname: String,
    pub soc: String,
    pub cpu: String,
    /// The serial U-Boot derives from the OTP, the one in the SSH banner and the
    /// Wi-Fi access point's SSID.
    pub serial: String,
    pub mem_used: u64,
    /// What is fitted, from the device tree, rather than what the kernel was left
    /// with: `MemTotal` is short by the firmware's carve-out and the kernel's own.
    pub mem_total: u64,
    pub os: String,
    pub profile: String,
    /// The build the running profile was made from, `BUILD_ID` in its os-release.
    pub build: String,
    /// When the running profile was made, from its root's birth time.
    pub installed: String,
    pub kernel: String,
    pub ufs: Option<Ufs>,
    /// The card in the slot, or None with the slot empty.
    pub sd: Option<SdCard>,
    pub pack: Option<Pack>,
    pub mcu: Option<Mcu>,
    /// What each radio is, as (kind, what): `("Wi-Fi", "MediaTek mt7921u")`.
    pub radios: Vec<(String, String)>,
    /// The hardware addresses, as (what, address).
    pub macs: Vec<(String, String)>,
    pub uptime: String,
    /// What the installer put on the machine, from the metadata partition. Left
    /// empty by [`system`]; whoever shows it reads it with [`install`].
    pub install: Install,
}

/// The installer's record: the bundle it installed from, or, for a custom install,
/// each component it wrote from a build of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Install {
    /// The bundle, named by its channel. None for a custom install.
    pub bundle: Option<Installed>,
    /// A custom install's components, in [`PARTS`] order.
    pub parts: Vec<Installed>,
    /// What has been written to a part since, the latest of each, in [`PARTS`]
    /// order. The install record itself is never changed.
    pub updates: Vec<Installed>,
}

impl Install {
    /// Whether there is a record at all.
    pub fn is_empty(&self) -> bool {
        self.bundle.is_none() && self.parts.is_empty() && self.updates.is_empty()
    }
}

/// The components of a custom install, in the order they are shown: the system
/// first, then what boots it.
pub const PARTS: [&str; 5] = ["rootfs", "u-boot", "boot-menu", "recovery", "mcu-firmware"];

/// A build the installer wrote and the sources it was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Installed {
    /// The component, or a bundle's channel.
    pub name: String,
    pub number: Option<u64>,
    /// When it was built, as the build server stamps it: `2026-10-10T02:19:12Z`.
    pub built: String,
    pub sources: Vec<Source>,
    /// An update from the update directory: its channel, version and file's sha256.
    /// Empty for a build off the build server, which has a number instead.
    pub channel: String,
    pub version: String,
    pub sha256: String,
}

/// One codebase a build was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub codebase: String,
    pub branch: String,
    pub revision: String,
}

/// The UFS the system runs from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ufs {
    pub name: String,
    pub size: String,
    pub version: String,
    pub link: String,
    /// How much of its rated life is used, the worse of the two estimates.
    pub life: String,
    pub health: String,
}

/// An SD card, from what the kernel read of its CID, CSD, SCR and SD Status
/// registers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SdCard {
    pub name: String,
    pub size: String,
    /// SD, SDHC or SDXC.
    pub kind: String,
    /// What its SD Status says it is rated for, each empty when it is not.
    pub ratings: SdRatings,
    /// The physical layer spec it implements: `6.xx`.
    pub spec: String,
    /// Its allocation unit: `4M`.
    pub au: String,
    /// What it has for speed beyond its classes: `cache, CQ 32`.
    pub perf: String,
    /// Whether it takes discard, and full user area logical erase: `yes, FULE`.
    pub discard: String,
    /// Write-protected by its CSD, permanently or until power off.
    pub locked: bool,
    /// A CSD 3.0 card, which the boot ROM cannot read.
    pub sduc: bool,
    /// What it supports and has selected, from CMD6. Left empty by [`system`];
    /// whoever shows it reads it with [`sd_switch`].
    pub switch: SdSwitch,
    pub made: String,
    pub serial: String,
    pub oem: String,
    pub rev: String,
}

/// An SD card's ratings, each with what it promises.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SdRatings {
    /// `C10 (10 MB/s)`.
    pub speed: String,
    /// `U3 (30 MB/s)`.
    pub uhs: String,
    /// `V30 (30 MB/s)`.
    pub video: String,
    /// `A2 (4000/2000 IOPS)`, random read and write.
    pub app: String,
}

/// What a card says to CMD6, each list with the selected function in brackets
/// where there is a choice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SdSwitch {
    /// The most it draws in the mode it is in: `250 mA`.
    pub current: String,
    /// `SDR12, SDR25, SDR50, [SDR104], DDR50`.
    pub speeds: String,
    /// `[default], vendor`.
    pub commands: String,
    /// `[0.72W], 1.44W`, or `0.72W` alone.
    pub power: String,
}

impl SdSwitch {
    /// Its fields as lines, `key: value`, which is how `flipctl sd-modes` hands them
    /// over.
    pub fn to_text(&self) -> String {
        format!(
            "current: {}\nspeeds: {}\ncommands: {}\npower: {}\n",
            self.current, self.speeds, self.commands, self.power
        )
    }

    pub fn from_text(text: &str) -> SdSwitch {
        let mut out = SdSwitch::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once(": ")) {
            let field = match key {
                "current" => &mut out.current,
                "speeds" => &mut out.speeds,
                "commands" => &mut out.commands,
                "power" => &mut out.power,
                _ => continue,
            };
            *field = value.to_string();
        }
        out
    }
}

/// The battery pack: what it is and how worn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pack {
    pub technology: String,
    pub capacity: Option<i32>,
    pub status: String,
    /// Full-charge and design capacity, in microamp-hours.
    pub full: Option<u64>,
    pub design: Option<u64>,
    pub cycles: Option<u64>,
    pub health: String,
}

/// The MCU's firmware, as its update driver reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mcu {
    pub version: String,
    /// The flash slot it booted from: `A` or `B`.
    pub slot: String,
    /// How it came to boot: `flash-update` after an update.
    pub boot: String,
}

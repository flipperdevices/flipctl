//! ModemManager, over D-Bus, for the 5G Modem pages and the status bar's badge.
//!
//! Told rather than asked, like `net`: one thread holds a connection to the system
//! bus, reads every modem once, and then reads again only when ModemManager says
//! something changed -- a property, a modem coming or going, ModemManager itself
//! restarting. Reading is one `GetManagedObjects` call, every modem with every
//! property in about 7 ms, so a change is answered by reading the lot rather than
//! by patching the one property that moved.
//!
//! Two things ModemManager only does when asked, and they are asked here:
//!
//! - **Detailed signal** (RSRP, SNR) is read by ModemManager only after
//!   `Signal.Setup(rate)`. Every modem gets a 10 s rate when it appears, so the
//!   status bar and the menu always have an RSRP to work from, and 2 s while a
//!   screen holds a `Focus`.
//! - **Cell info** (the serving cell's channel, so its band) is a method call, made
//!   every 5 s while a screen holds a `Focus` and not otherwise. A refusal is logged
//!   once and the band shows `--`.
//!
//! Reading needs no permission. `Signal.Setup`, `GetCellInfo`, `Command` and `Reset`
//! need polkit's Device.Control, which flipctl's user does not have and must not:
//! every app flipctl starts runs as that user. So those go as root through `sudo -n
//! busctl`, as flipctl does every privileged thing (see `as_root`).
//!
//! What it reports is here as well as how it is read, with what it means: which
//! modem is which (`ordered`, `port`), whether it is off, what it is connected over
//! (`Tech`), how strong the signal is (`percent`) and which band a channel is in. The
//! status bar and the pages in `modem` both build on that.
//!
//! Started on first use, from whichever of the status bar or the menu asks first, so
//! a build that shows neither never connects. Without the `modem` feature the same
//! functions answer "no modems" and nothing is started.

/// ModemManager's numbers for the things the pages read, from its API headers.
pub mod api {
    /// `MMModemState`.
    pub const STATE_FAILED: i32 = -1;
    pub const STATE_LOCKED: i32 = 2;
    pub const STATE_DISABLED: i32 = 3;
    pub const STATE_DISABLING: i32 = 4;
    pub const STATE_ENABLED: i32 = 6;
    pub const STATE_REGISTERED: i32 = 8;
    pub const STATE_CONNECTED: i32 = 11;

    /// `MMModemStateFailedReason`.
    pub const FAILED_SIM_MISSING: u32 = 2;
    pub const FAILED_SIM_ERROR: u32 = 3;
    pub const FAILED_ESIM_WITHOUT_PROFILES: u32 = 5;

    /// `MMModemAccessTechnology`, a bit mask.
    pub const TECH_GSM: u32 = 1 << 1;
    pub const TECH_GSM_COMPACT: u32 = 1 << 2;
    pub const TECH_GPRS: u32 = 1 << 3;
    pub const TECH_EDGE: u32 = 1 << 4;
    pub const TECH_UMTS: u32 = 1 << 5;
    pub const TECH_HSDPA: u32 = 1 << 6;
    pub const TECH_HSUPA: u32 = 1 << 7;
    pub const TECH_HSPA: u32 = 1 << 8;
    pub const TECH_HSPA_PLUS: u32 = 1 << 9;
    pub const TECH_LTE: u32 = 1 << 14;
    pub const TECH_5GNR: u32 = 1 << 15;

    /// `MMModem3gppRegistrationState`.
    pub const REG_IDLE: u32 = 0;
    pub const REG_DENIED: u32 = 3;
    pub const REG_UNKNOWN: u32 = 4;
    pub const REG_ROAMING: u32 = 5;
    pub const REG_ROAMING_SMS_ONLY: u32 = 7;
    pub const REG_ROAMING_CSFB_NOT_PREFERRED: u32 = 10;

    /// `MMCellType`.
    pub const CELL_UMTS: u32 = 3;
    pub const CELL_LTE: u32 = 5;
    pub const CELL_5GNR: u32 = 6;

    /// `MMModemLock`, what the SIM wants before it will work.
    pub const LOCK_NONE: u32 = 1;
    pub const LOCK_SIM_PIN: u32 = 2;
    pub const LOCK_SIM_PUK: u32 = 4;

    /// `MMModemPortType`, by name. 1 is MM's own "unknown".
    pub fn port_type(t: u32) -> &'static str {
        match t {
            2 => "net",
            3 => "at",
            4 => "qcdm",
            5 => "gps",
            6 => "qmi",
            7 => "mbim",
            8 => "audio",
            9 => "ignored",
            _ => "unknown",
        }
    }
}

/// LTE signal, from ModemManager's `Signal.Lte`. Each value is `None` when the modem
/// did not report it, which ModemManager also spells `-3276.8`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lte {
    pub rssi: Option<f64>,
    pub rsrp: Option<f64>,
    pub rsrq: Option<f64>,
    pub snr: Option<f64>,
}

/// 5G signal, from `Signal.Nr5g`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Nr {
    pub rsrp: Option<f64>,
    pub rsrq: Option<f64>,
    pub snr: Option<f64>,
}

/// 3G signal, from `Signal.Umts`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Umts {
    pub rssi: Option<f64>,
    pub rscp: Option<f64>,
    pub ecio: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rat {
    #[default]
    Other,
    Umts,
    Lte,
    Nr,
}

/// One cell from ModemManager's `GetCellInfo`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub rat: Rat,
    pub serving: bool,
    /// The downlink channel: UARFCN, EARFCN or NR-ARFCN for the cell's `rat`.
    pub channel: Option<u32>,
    /// Physical cell ID. MM gives it as a hex string; this is the number.
    pub pci: Option<u32>,
    /// Cell identity and tracking area, as MM gives them: hex strings.
    pub ci: String,
    pub tac: String,
    pub rsrp: Option<f64>,
    pub rsrq: Option<f64>,
    pub sinr: Option<f64>,
}

/// The SIM in use, from MM's `Sim` object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sim {
    pub iccid: String,
    pub imsi: String,
    /// MCC/MNC the SIM belongs to, and the name it carries, often empty.
    pub operator_id: String,
    pub operator_name: String,
    /// The eUICC's ID, on an eSIM.
    pub eid: String,
}

/// The data connection, from MM's bearer. MM-only, so no NetworkManager is asked:
/// the bearer has the interface, the addresses, the APN and the byte counters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bearer {
    pub connected: bool,
    pub iface: String,
    pub apn: String,
    /// `address/prefix`.
    pub ipv4: String,
    pub ipv4_gateway: String,
    pub ipv6: String,
    pub dns: Vec<String>,
    pub mtu: Option<u32>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    /// Seconds since the connection came up.
    pub duration: u32,
}

/// The four receive paths' readings for one radio, from Quectel's `AT+QRSRP`,
/// `AT+QRSRQ` and `AT+QSINR`, in the modem's order: PRX, DRX, RX2, RX3. `None` is
/// the modem's `-32768`: no reading on that path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Antennas {
    /// The radio the readings are for, as the modem names it: `LTE`, `NR5G`.
    pub rat: String,
    pub rsrp: [Option<i32>; 4],
    pub rsrq: [Option<i32>; 4],
    pub sinr: [Option<i32>; 4],
}

/// The receive paths, in the order the modem reports them.
pub const PATHS: [&str; 4] = ["PRX", "DRX", "RX2", "RX3"];

/// One reply's lines, `<prefix> <p0>,..,<rat>`, as `(rat, values)`: one value per
/// receive path the modem has, four on the RM520N-GL and two on the RG255C-GL, the
/// missing ones `None`. A modem on 5G NSA can answer with a line for each radio.
pub fn parse_paths(reply: &str, prefix: &str) -> Vec<(String, [Option<i32>; 4])> {
    reply
        .lines()
        .filter_map(|line| line.trim().strip_prefix(prefix))
        .filter_map(|rest| {
            let fields: Vec<&str> = rest.split(',').map(str::trim).collect();
            let (rat, paths) = fields.split_last()?;
            if paths.is_empty() || paths.len() > PATHS.len() {
                return None;
            }
            let mut values = [None; 4];
            for (slot, v) in values.iter_mut().zip(paths) {
                *slot = v.parse::<i32>().ok().filter(|&v| v != -32768);
            }
            Some((rat.to_string(), values))
        })
        .collect()
}

/// The three replies put together, one set per radio, in the order of the RSRP reply.
pub fn antennas(rsrp: &str, rsrq: &str, sinr: &str) -> Vec<Antennas> {
    let (q, s) = (parse_paths(rsrq, "+QRSRQ:"), parse_paths(sinr, "+QSINR:"));
    let find = |set: &[(String, [Option<i32>; 4])], rat: &str| {
        set.iter().find(|(r, _)| r == rat).map(|(_, v)| *v).unwrap_or_default()
    };
    parse_paths(rsrp, "+QRSRP:")
        .into_iter()
        .map(|(rat, rsrp)| Antennas { rsrq: find(&q, &rat), sinr: find(&s, &rat), rat, rsrp })
        .collect()
}

/// One modem as ModemManager describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Modem {
    /// The USB (or PCIe) device in sysfs, MM's `Physdev`. Where the modem is plugged
    /// in, which is what names it: see `port`.
    pub physdev: String,
    pub model: String,
    /// MM's `EquipmentIdentifier`, the IMEI on a 3GPP modem.
    pub imei: String,
    pub state: i32,
    pub failed_reason: u32,
    pub access_tech: u32,
    /// MM's own `SignalQuality`, used only when there is no RSRP to go on.
    pub quality: Option<u32>,
    pub operator_name: String,
    pub operator_code: String,
    pub registration: u32,
    pub lte: Lte,
    pub nr: Nr,
    pub umts: Umts,
    /// Empty until the screen has asked, and while ModemManager refuses it.
    pub cells: Vec<Cell>,

    // What the device page shows.
    pub manufacturer: String,
    pub revision: String,
    pub hardware_revision: String,
    pub carrier_config: String,
    pub carrier_revision: String,
    pub plugin: String,
    pub primary_port: String,
    /// `name (type)`, in MM's order.
    pub ports: Vec<String>,
    pub drivers: Vec<String>,
    /// The USB link in Mbit/s, from sysfs: 5000 is USB 3, 480 USB 2.
    pub usb_speed: Option<u32>,

    /// The SIM's own phone number, when it stores one: MM's `OwnNumbers`.
    pub own_numbers: Vec<String>,
    pub unlock_required: u32,
    /// Tries left, by lock: `(MMModemLock, tries)`.
    pub unlock_retries: Vec<(u32, u32)>,
    /// Read only while a screen holds focus, like the cells.
    pub sim: Option<Sim>,
    pub bearer: Option<Bearer>,
    /// Read only while the Signal page is open, through MM's `Command()`.
    pub antennas: Vec<Antennas>,
    /// Why there are no antenna readings, when there are none for a reason.
    pub antennas_note: String,
    /// ModemManager's own version, which decides how `percent` reads the signal.
    pub mm_version: (u32, u32, u32),
}

// ── Where it is plugged in ────────────────────────────────────────────────────

/// A modem's port, as the Network menu names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    /// The port on an external hub, for telling two modems on one hub apart.
    pub sub: Option<u32>,
    /// Menu order: the M.2 slot first, then the sockets left to right.
    pub order: u8,
}

/// Name the port a modem is plugged into, from its sysfs path.
///
/// The table is this board's, from rk3576-flipper-one.dtsi: the onboard hub sits on
/// root port 1 of the controller at 23400000, with the Wi-Fi on its port 1, USB-A
/// on 2, USB-C2 on 3 and the M.2 slot on 4. USB-C1 is the other controller. The bus
/// number is not part of it, so a modem keeps its name whether it came up at USB 3
/// (`2-1.4`) or USB 2 (`1-1.4`), and MM's own number (`Modem/0`), which changes on
/// every reset, plays no part.
///
/// A modem on PCIe can only be in the M.2 slot, which is the one PCIe lane.
pub fn port(physdev: &str) -> Port {
    let named = |name: &str, sub: Option<u32>, order: u8| Port { name: name.into(), sub, order };
    if physdev.contains("/pci") {
        return named("M.2", None, 0);
    }
    // The device's own directory is the last part of the path, `<bus>-<port>.<port>..`.
    let leaf = physdev.rsplit('/').next().unwrap_or_default();
    let chain: Vec<u32> = leaf
        .split_once('-')
        .map(|(_, ports)| ports.split('.').filter_map(|p| p.parse().ok()).collect())
        .unwrap_or_default();
    if physdev.contains("/23400000.usb/") && chain.first() == Some(&1) {
        let sub = chain.get(2).copied();
        return match chain.get(1) {
            Some(4) => named("M.2", sub, 0),
            Some(2) => named("USB-A", sub, 1),
            Some(3) => named("USB-C2", sub, 3),
            _ => named(&format!("USB {leaf}"), None, 9),
        };
    }
    if physdev.contains("/23000000.usb/") {
        return named("USB-C1", chain.get(1).copied(), 2);
    }
    named(&format!("USB {leaf}"), None, 9)
}

/// The modems in menu order, each with its port name.
///
/// Two MM entries with one IMEI are one modem: MM lists the RM520N-GL twice in PCIe
/// mode, once for each side. The one further along is kept, since that is the side
/// carrying the connection. Two modems on one external hub share a port name and get
/// their hub port after it.
pub fn ordered(modems: &[Modem]) -> Vec<(String, &Modem)> {
    let mut kept: Vec<&Modem> = Vec::new();
    for m in modems {
        match kept.iter_mut().find(|k| !m.imei.is_empty() && k.imei == m.imei) {
            Some(k) if m.state > k.state => *k = m,
            Some(_) => {}
            None => kept.push(m),
        }
    }
    let mut ports: Vec<(Port, &Modem)> = kept.into_iter().map(|m| (port(&m.physdev), m)).collect();
    ports.sort_by(|(a, am), (b, bm)| {
        (a.order, &a.name, a.sub, &am.physdev).cmp(&(b.order, &b.name, b.sub, &bm.physdev))
    });
    let shared = |name: &str| ports.iter().filter(|(p, _)| p.name == name).count() > 1;
    ports
        .iter()
        .map(|(p, m)| {
            let name = match p.sub {
                Some(sub) if shared(&p.name) => format!("{} {sub}", p.name),
                _ => p.name.clone(),
            };
            (name, *m)
        })
        .collect()
}

/// Whether the modem is switched off: by its radio switch (`blocked`, the M.2 slot's
/// alone), or by ModemManager, which is where Airplane Mode leaves it.
pub fn off(m: &Modem, blocked: bool) -> bool {
    blocked || matches!(m.state, api::STATE_DISABLED | api::STATE_DISABLING)
}

// ── Connection type ───────────────────────────────────────────────────────────

/// What the modem is connected over, from MM's access technologies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tech {
    /// 5G only.
    Sa,
    /// 5G alongside an LTE anchor (EN-DC). MM reports both bits.
    Nsa,
    Lte,
    HspaPlus,
    Hspa,
    Umts,
    /// GSM, GPRS or EDGE.
    Gsm,
}

impl Tech {
    pub fn from_bits(bits: u32) -> Option<Self> {
        use api::*;
        let lte = bits & TECH_LTE != 0;
        let nr = bits & TECH_5GNR != 0;
        Some(match () {
            _ if nr && lte => Tech::Nsa,
            _ if nr => Tech::Sa,
            _ if lte => Tech::Lte,
            _ if bits & TECH_HSPA_PLUS != 0 => Tech::HspaPlus,
            _ if bits & (TECH_HSPA | TECH_HSDPA | TECH_HSUPA) != 0 => Tech::Hspa,
            _ if bits & TECH_UMTS != 0 => Tech::Umts,
            _ if bits & (TECH_GSM | TECH_GSM_COMPACT | TECH_GPRS | TECH_EDGE) != 0 => Tech::Gsm,
            _ => return None,
        })
    }

    /// The modem screen's line. Worded as the iPhone does: 5G+ is standalone 5G.
    pub fn long(self) -> &'static str {
        match self {
            Tech::Sa => "5G SA (Standalone 5G+)",
            Tech::Nsa => "5G NSA (5G + 4G LTE core)",
            Tech::Lte => "4G (LTE)",
            Tech::HspaPlus => "3G HSPA+ (WCDMA)",
            Tech::Hspa => "3G HSPA (WCDMA)",
            Tech::Umts => "3G UMTS (WCDMA)",
            Tech::Gsm => "2G (GSM)",
        }
    }

    /// The status bar's word: the same as the signal block's, so the two agree.
    pub fn badge(self) -> &'static str {
        short(self)
    }
}

// ── Signal strength ───────────────────────────────────────────────────────────

/// The RSRP that is 0% and the one that is 100%. Linear between, so each of the
/// screen's ten bars is 5 dB. -125 dBm is about where an LTE link stops working,
/// -75 dBm is as good as it gets in practice.
const RSRP_RANGE: (f64, f64) = (-125.0, -75.0);
/// The same for 3G's RSCP, which sits about 10 dB higher for the same link.
const RSCP_RANGE: (f64, f64) = (-115.0, -65.0);

/// How strong the signal is, 0..=100, or `None` when there is no reading at all.
///
/// From RSRP, the reference signal's own power, rather than MM's `SignalQuality`:
/// that follows RSSI, which is everything in the channel including neighbours, noise
/// and the cell's own traffic, so it climbs when the cell gets busier. In 5G NSA the
/// 4G anchor is what keeps the connection, so its RSRP is the one used. MM's number
/// stands in when there is no RSRP, which is the case until `Signal.Setup` has run.
///
/// Once ModemManager has `mm_signal_quality_from_range()`, its rule is used instead:
/// see `upstream_percent`.
pub fn percent(m: &Modem) -> Option<u8> {
    let tech = Tech::from_bits(m.access_tech)?;
    if m.mm_version >= MM_RSRP_SNR_QUALITY {
        return upstream_percent(m, tech);
    }
    let scale = |v: f64, (lo, hi): (f64, f64)| ((v - lo) / (hi - lo) * 100.0).clamp(0.0, 100.0);
    let measured = match tech {
        Tech::Nsa | Tech::Lte => m.lte.rsrp.map(|v| scale(v, RSRP_RANGE)),
        Tech::Sa => m.nr.rsrp.map(|v| scale(v, RSRP_RANGE)),
        Tech::HspaPlus | Tech::Hspa | Tech::Umts => m.umts.rscp.map(|v| scale(v, RSCP_RANGE)),
        Tech::Gsm => None,
    };
    measured.map(|p| p.round() as u8).or(m.quality.map(|q| q.min(100) as u8))
}

/// The first ModemManager release with the shared RSRP/SNR quality helper
/// (`mm_signal_quality_from_range()`, upstream !1518, !1523, !1525, merged into
/// `main` on 2026-11-11). Until it ships, `percent` keeps its own RSRP window.
pub const MM_RSRP_SNR_QUALITY: (u32, u32, u32) = (1, 26, 0);

/// `1.24.0`, or `1.25.95-dev`, as numbers; what does not parse is 0.
pub fn parse_version(said: &str) -> (u32, u32, u32) {
    let mut n = said.split(['.', '-']).map(|p| p.parse::<u32>().unwrap_or(0));
    (n.next().unwrap_or(0), n.next().unwrap_or(0), n.next().unwrap_or(0))
}

/// ModemManager's 3GPP measurement ranges for the quality, `MM_RSRP_QUALITY_MIN/MAX`
/// and `MM_SNR_QUALITY_MIN/MAX`.
const MM_RSRP_QUALITY: (f64, f64) = (-140.0, -44.0);
const MM_SNR_QUALITY: (f64, f64) = (-23.0, 40.0);

/// `mm_signal_quality_from_range()`: clamped, scaled, truncated as its `guint` cast.
fn quality_from_range(v: f64, (min, max): (f64, f64)) -> u8 {
    ((v.clamp(min, max) - min) * 100.0 / (max - min)) as u8
}

/// ModemManager's rule since the helper above, as its MBIM and XMM modems apply it:
/// per access technology the worse of the RSRP and SNR based quality, and the best
/// of those across technologies (4G and 5G in NSA). Its QMI modem still reads 4G
/// from RSSI, so for 4G this is the rule rather than what MM would say. 3G and 2G
/// have no such rule, and a modem with no RSRP or SNR yet has nothing to apply it
/// to: MM's own number stands in for both.
fn upstream_percent(m: &Modem, tech: Tech) -> Option<u8> {
    let worse = |rsrp: Option<f64>, snr: Option<f64>| {
        let rsrp = rsrp.map(|v| quality_from_range(v, MM_RSRP_QUALITY));
        let snr = snr.map(|v| quality_from_range(v, MM_SNR_QUALITY));
        rsrp.into_iter().chain(snr).min()
    };
    let measured = match tech {
        Tech::Nsa | Tech::Lte | Tech::Sa => {
            [worse(m.lte.rsrp, m.lte.snr), worse(m.nr.rsrp, m.nr.snr)].into_iter().flatten().max()
        }
        Tech::HspaPlus | Tech::Hspa | Tech::Umts | Tech::Gsm => None,
    };
    measured.or(m.quality.map(|q| q.min(100) as u8))
}

/// Filled bars out of `of`, rounding up so any signal at all lights one.
pub fn bars(percent: Option<u8>, of: u8) -> u8 {
    percent.map_or(0, |p| (u32::from(p) * u32::from(of)).div_ceil(100) as u8)
}

// ── Bands ─────────────────────────────────────────────────────────────────────

/// A band and the frequency it is known by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Band {
    /// `B1`, `n78`.
    pub name: String,
    /// `2100`, in MHz.
    pub mhz: u16,
}

impl Band {
    pub fn label(&self) -> String {
        format!("{} {} MHz", self.name, self.mhz)
    }
}

/// LTE: band, first downlink EARFCN, last, the band's lowest downlink frequency in
/// tenths of a MHz, and the name it goes by. From 3GPP TS 36.101 table 5.7.3-1; the
/// bands the RM520N-GL has and the common ones beside them.
#[rustfmt::skip]
const EUTRA: &[(u16, u32, u32, u32, u16)] = &[
    (1, 0, 599, 21100, 2100),        (2, 600, 1199, 19300, 1900),
    (3, 1200, 1949, 18050, 1800),    (4, 1950, 2399, 21100, 1700),
    (5, 2400, 2649, 8690, 850),      (7, 2750, 3449, 26200, 2600),
    (8, 3450, 3799, 9250, 900),      (12, 5010, 5179, 7290, 700),
    (13, 5180, 5279, 7460, 700),     (14, 5280, 5379, 7580, 700),
    (17, 5730, 5849, 7340, 700),     (18, 5850, 5999, 8600, 800),
    (19, 6000, 6149, 8750, 800),     (20, 6150, 6449, 7910, 800),
    (25, 8040, 8689, 19300, 1900),   (26, 8690, 9039, 8590, 850),
    (28, 9210, 9659, 7580, 700),     (29, 9660, 9769, 7170, 700),
    (30, 9770, 9869, 23500, 2300),   (32, 9920, 10359, 14520, 1500),
    (34, 36200, 36349, 20100, 2000), (38, 37750, 38249, 25700, 2600),
    (39, 38250, 38649, 18800, 1900), (40, 38650, 39649, 23000, 2300),
    (41, 39650, 41589, 24960, 2500), (42, 41590, 43589, 34000, 3500),
    (43, 43590, 45589, 36000, 3700), (46, 46790, 54539, 51500, 5200),
    (48, 55240, 56739, 35500, 3500), (66, 66436, 67335, 21100, 1700),
    (71, 68586, 68935, 6170, 600),
];

/// 5G: band, lowest and highest downlink frequency in MHz, and the name it goes by,
/// from 3GPP TS 38.104 table 5.2-1. A channel number does not say which band it was
/// sent in where bands overlap, so the order here decides: the band more networks
/// use comes first (n78 before n77, n1 before n65 and n66, n28 before n14).
#[rustfmt::skip]
const NR: &[(u16, u32, u32, u16)] = &[
    (78, 3300, 3800, 3500), (77, 3300, 4200, 3700), (79, 4400, 5000, 4700),
    (1, 2110, 2170, 2100),  (3, 1805, 1880, 1800),  (7, 2620, 2690, 2600),
    (8, 925, 960, 900),     (20, 791, 821, 800),    (28, 758, 803, 700),
    (5, 869, 894, 850),     (2, 1930, 1990, 1900),  (25, 1930, 1995, 1900),
    (66, 2110, 2200, 1700), (70, 1995, 2020, 2000), (71, 617, 652, 600),
    (12, 729, 746, 700),    (13, 746, 756, 700),    (14, 758, 768, 700),
    (18, 860, 875, 800),    (26, 859, 894, 850),    (29, 717, 728, 700),
    (30, 2350, 2360, 2300), (38, 2570, 2620, 2600), (40, 2300, 2400, 2300),
    (41, 2496, 2690, 2500), (48, 3550, 3700, 3500), (75, 1432, 1517, 1500),
    (76, 1427, 1432, 1500),
];

/// 3G: band, first and last downlink UARFCN, and the name it goes by, from 3GPP TS
/// 25.101 table 5.2. The five the RM520N-GL has.
#[rustfmt::skip]
const UTRA: &[(u16, u32, u32, u16)] = &[
    (1, 10562, 10838, 2100), (2, 9662, 9938, 1900), (4, 1537, 1738, 1700),
    (5, 4357, 4458, 850),    (8, 2937, 3088, 900),
];

/// The band a cell's downlink channel is in.
pub fn band(cell: &Cell) -> Option<Band> {
    let ch = cell.channel?;
    let found = |name: String, mhz: u16| Some(Band { name, mhz });
    match cell.rat {
        Rat::Lte => EUTRA
            .iter()
            .find(|(_, lo, hi, _, _)| (*lo..=*hi).contains(&ch))
            .and_then(|(b, _, _, _, mhz)| found(format!("B{b}"), *mhz)),
        Rat::Umts => UTRA
            .iter()
            .find(|(_, lo, hi, _)| (*lo..=*hi).contains(&ch))
            .and_then(|(b, _, _, mhz)| found(format!("B{b}"), *mhz)),
        Rat::Nr => {
            let f = nr_mhz(ch)?;
            NR.iter()
                .find(|(_, lo, hi, _)| (f64::from(*lo)..=f64::from(*hi)).contains(&f))
                .and_then(|(b, _, _, mhz)| found(format!("n{b}"), *mhz))
        }
        Rat::Other => None,
    }
}

/// The frequency of an NR-ARFCN, in MHz, from 3GPP TS 38.104 section 5.4.2.1.
fn nr_mhz(n: u32) -> Option<f64> {
    let (step_khz, base_mhz, base_n) = match n {
        0..=599_999 => (5.0, 0.0, 0),
        600_000..=2_016_666 => (15.0, 3000.0, 600_000),
        2_016_667..=3_279_165 => (60.0, 24_250.08, 2_016_667),
        _ => return None,
    };
    Some(base_mhz + step_khz / 1000.0 * f64::from(n - base_n))
}

/// The bands the modem is being served on, as one line: the 4G or 3G cell, and the
/// 5G cell beside it in NSA. Only what MM reports as serving: MM does not report
/// LTE carrier aggregation, and its neighbour list cannot tell a secondary carrier
/// from a neighbouring cell, so nothing is guessed from it.
pub fn bands(m: &Modem) -> Option<String> {
    let mut serving: Vec<&Cell> = m.cells.iter().filter(|c| c.serving).collect();
    // The anchor first, then 5G.
    serving.sort_by_key(|c| c.rat == Rat::Nr);
    let mut named: Vec<String> = Vec::new();
    for b in serving.iter().filter_map(|c| band(c)) {
        let label = b.label();
        if !named.contains(&label) {
            named.push(label);
        }
    }
    (!named.is_empty()).then(|| named.join(" + "))
}

/// The network in the signal block: 5G+ is standalone 5G, as the iPhone says it.
pub fn short(tech: Tech) -> &'static str {
    match tech {
        Tech::Sa => "5G+",
        Tech::Nsa => "5G",
        Tech::Lte => "4G",
        Tech::HspaPlus | Tech::Hspa | Tech::Umts => "3G",
        Tech::Gsm => "2G",
    }
}

// ── Reading ModemManager ──────────────────────────────────────────────────────

#[cfg(feature = "modem")]
pub use watch::{
    antenna_focus, focus, generation, modems, reset, reset_after, AntennaFocus, Focus,
};

/// Restart the modem in `physdev` through ModemManager, which is what makes it read
/// its SIM again.
#[cfg(not(feature = "modem"))]
pub fn reset(_physdev: &str) {}

/// `reset`, once `after` has passed.
#[cfg(not(feature = "modem"))]
pub fn reset_after(_physdev: &str, _after: std::time::Duration) {}

/// The time to leave a radio coming back on before the modem is reset: NetworkManager
/// turns it on in a process of its own, and a reset sent ahead of that would be
/// undone by the enable that follows.
pub const RADIO_SETTLE: std::time::Duration = std::time::Duration::from_secs(3);

/// Reset every modem ModemManager has, once `after` has passed: what turning the
/// radios back on does, so each modem searches for a network afresh rather than
/// keep to one that turned its SIM away.
pub fn reset_all_after(after: std::time::Duration) {
    for m in modems() {
        if !m.physdev.is_empty() {
            reset_after(&m.physdev, after);
        }
    }
}

/// Every modem ModemManager has, newest reading.
#[cfg(not(feature = "modem"))]
pub fn modems() -> Vec<Modem> {
    Vec::new()
}

/// Changes each time `modems()` would answer differently.
#[cfg(not(feature = "modem"))]
pub fn generation() -> u64 {
    0
}

#[cfg(not(feature = "modem"))]
pub struct Focus;

#[cfg(not(feature = "modem"))]
pub fn focus() -> Focus {
    Focus
}

#[cfg(not(feature = "modem"))]
pub struct AntennaFocus;

#[cfg(not(feature = "modem"))]
pub fn antenna_focus() -> AntennaFocus {
    AntennaFocus
}

/// The rfkill switch on the M.2 slot's W_DISABLE1# line, by its name.
const M2_SWITCH: &str = "M.2 WWAN";

/// Whether the M.2 slot's radio switch is blocked, by software or by hand.
///
/// sysfs rather than `/dev/rfkill`: a read of two files per switch, cheap enough to
/// ask whenever a row is built, and the change that matters arrives anyway as
/// ModemManager disabling the modem.
pub fn m2_blocked() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/rfkill") else {
        return false;
    };
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    dir.flatten().map(|e| e.path()).any(|p| {
        read(p.join("name")).trim() == M2_SWITCH
            && (read(p.join("soft")).trim() == "1" || read(p.join("hard")).trim() == "1")
    })
}

/// Block or unblock the M.2 slot's radio switch.
///
/// The switch's `soft` file in sysfs, found by name since the numbers depend on probe
/// order, written as root through `sudo -n` as flipctl does every privileged thing:
/// nothing gives flipctl's user, and so its apps, the radios. Blocking it turns the
/// module's radio off in hardware, and NetworkManager then has ModemManager disable
/// the modem; unblocking brings it back in a few seconds.
pub fn set_m2_blocked(blocked: bool) -> std::io::Result<()> {
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    let switch = std::fs::read_dir("/sys/class/rfkill")?
        .flatten()
        .map(|e| e.path())
        .find(|p| read(p.join("name")).trim() == M2_SWITCH)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, M2_SWITCH))?;
    let out = std::process::Command::new("sudo")
        .args(["-n", "sh", "-c", "echo \"$1\" > \"$2/soft\"", "sh"])
        .arg(if blocked { "1" } else { "0" })
        .arg(&switch)
        .stdin(std::process::Stdio::null())
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(std::io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()))
}

#[cfg(feature = "modem")]
mod watch {
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
    use std::sync::{Mutex, OnceLock};
    use std::thread;
    use std::time::{Duration, Instant};

    use zbus::blocking::{Connection, MessageIterator, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    use super::{api, Antennas, Bearer, Cell, Lte, Modem, Nr, Rat, Sim, Umts};

    #[cfg(test)]
    mod tests {
        use super::*;

        /// `busctl --json=short call .. GetCellInfo` as it answers, cut to two cells.
        #[test]
        fn cells_come_out_of_busctl_json() {
            let reply: serde_json::Value = serde_json::from_str(
                r#"{"type":"aa{sv}","data":[[
                    {"cell-type":{"type":"u","data":5},"serving":{"type":"b","data":true},
                     "earfcn":{"type":"u","data":6300},"physical-ci":{"type":"s","data":"14C"},
                     "ci":{"type":"s","data":"1A2B3C"},"tac":{"type":"s","data":"7D"},
                     "rsrp":{"type":"d","data":-101.5},"rsrq":{"type":"d","data":-3276.8}},
                    {"cell-type":{"type":"u","data":6},"serving":{"type":"b","data":false},
                     "nrarfcn":{"type":"u","data":632628}}
                ]]}"#,
            )
            .unwrap();
            let got = cells(&reply);
            assert_eq!(got.len(), 2);
            assert_eq!(got[0].rat, Rat::Lte);
            assert!(got[0].serving);
            assert_eq!(got[0].channel, Some(6300));
            assert_eq!(got[0].pci, Some(332));
            assert_eq!(got[0].tac, "7D");
            assert_eq!(got[0].rsrp, Some(-101.5));
            assert_eq!(got[0].rsrq, None, "MM's -3276.8 is no reading");
            assert_eq!((got[1].rat, got[1].channel), (Rat::Nr, Some(632628)));
            assert!(cells(&serde_json::Value::Null).is_empty());
        }
    }

    const BUS: &str = "org.freedesktop.ModemManager1";
    const ROOT: &str = "/org/freedesktop/ModemManager1";
    const MODEM: &str = "org.freedesktop.ModemManager1.Modem";
    const GPP: &str = "org.freedesktop.ModemManager1.Modem.Modem3gpp";
    const SIGNAL: &str = "org.freedesktop.ModemManager1.Modem.Signal";

    /// `Signal.Setup` while nobody is looking, and while a screen is.
    const RATE_IDLE: u32 = 10;
    const RATE_FOCUSED: u32 = 2;
    /// How often a focused screen's cells are asked for.
    const CELLS_EVERY: Duration = Duration::from_secs(5);
    /// How often the per-antenna readings are asked for while the Signal page is open.
    const ANTENNAS_EVERY: Duration = Duration::from_secs(2);
    /// How long to wait for a burst of signals to finish before reading. A modem
    /// registering changes a dozen properties within a few milliseconds.
    const SETTLE: Duration = Duration::from_millis(200);
    /// Between attempts when there is no system bus at all.
    const RETRY: Duration = Duration::from_secs(10);

    enum Wake {
        /// ModemManager said something.
        Told,
        /// A screen took or dropped its `Focus`.
        Focus,
        /// The bus connection's signal stream ended.
        Ended,
    }

    struct Shared {
        modems: Mutex<Vec<Modem>>,
        generation: AtomicU64,
        focused: AtomicUsize,
        antennas: AtomicUsize,
        poke: Mutex<Sender<Wake>>,
    }

    fn shared() -> &'static Shared {
        static SHARED: OnceLock<Shared> = OnceLock::new();
        SHARED.get_or_init(|| {
            let (poke, wakes) = mpsc::channel();
            let told = poke.clone();
            thread::Builder::new()
                .name("mm-watch".into())
                .spawn(move || run(told, wakes))
                .expect("spawn mm watcher");
            Shared {
                modems: Mutex::new(Vec::new()),
                generation: AtomicU64::new(0),
                focused: AtomicUsize::new(0),
                antennas: AtomicUsize::new(0),
                poke: Mutex::new(poke),
            }
        })
    }

    /// Every modem ModemManager has, newest reading. A lock and a clone: cheap
    /// enough for the status bar, which reads it on the render loop.
    pub fn modems() -> Vec<Modem> {
        shared().modems.lock().map(|m| m.clone()).unwrap_or_default()
    }

    /// Changes each time `modems()` would answer differently, so each reader can
    /// keep its own last-seen value rather than sharing one dirty flag.
    pub fn generation() -> u64 {
        shared().generation.load(Ordering::Relaxed)
    }

    /// Held by a screen that shows the modem in detail: faster signal, and cells.
    /// Dropping it is what turns both back down, so it goes with the screen.
    pub struct Focus(());

    pub fn focus() -> Focus {
        let s = shared();
        s.focused.fetch_add(1, Ordering::Relaxed);
        let _ = s.poke.lock().map(|p| p.send(Wake::Focus));
        Focus(())
    }

    impl Drop for Focus {
        fn drop(&mut self) {
            let s = shared();
            s.focused.fetch_sub(1, Ordering::Relaxed);
            let _ = s.poke.lock().map(|p| p.send(Wake::Focus));
        }
    }

    /// Held by the Signal page: per-antenna readings every 2 s, through MM's
    /// `Command()`, on a Quectel modem. Three AT commands a time, and only these, so
    /// they stop the moment the page closes.
    pub struct AntennaFocus(());

    pub fn antenna_focus() -> AntennaFocus {
        let s = shared();
        s.antennas.fetch_add(1, Ordering::Relaxed);
        let _ = s.poke.lock().map(|p| p.send(Wake::Focus));
        AntennaFocus(())
    }

    impl Drop for AntennaFocus {
        fn drop(&mut self) {
            let s = shared();
            s.antennas.fetch_sub(1, Ordering::Relaxed);
            let _ = s.poke.lock().map(|p| p.send(Wake::Focus));
        }
    }

    fn antennas_wanted() -> bool {
        shared().antennas.load(Ordering::Relaxed) > 0
    }

    /// Restart the modem in `physdev` through ModemManager's `Reset()`, which is
    /// what makes it read its SIM again after the board's selector has moved.
    ///
    /// On a thread of its own: the call returns once the modem has been told, but
    /// that takes a moment, and the modem then leaves the bus for about a minute.
    /// The watcher sees it go and come back as a new object in the same port.
    ///
    /// A modem ModemManager could not bring up has no object to ask: one switched to
    /// a card that is not there fails its unlock check and is never exported. That
    /// one is restarted over QMI instead, or it would stay on the missing card.
    pub fn reset(physdev: &str) {
        reset_after(physdev, Duration::ZERO);
    }

    /// `reset`, once `after` has passed.
    pub fn reset_after(physdev: &str, after: Duration) {
        let physdev = physdev.to_string();
        let started = thread::Builder::new().name("mm-reset".into()).spawn(move || {
            thread::sleep(after);
            let asked = Connection::system().and_then(|conn| {
                let managed: Managed =
                    Proxy::new(&conn, BUS, ROOT, "org.freedesktop.DBus.ObjectManager")?
                        .call("GetManagedObjects", &())?;
                let path = managed
                    .iter()
                    .find(|(_, ifaces)| {
                        ifaces.get(MODEM).and_then(|p| str_of(p, "Physdev")).as_deref()
                            == Some(&physdev)
                    })
                    .map(|(path, _)| path.to_string());
                Ok(path)
            });
            let asked = match asked.map_err(|e| e.to_string()) {
                Ok(Some(path)) => as_root(&path, MODEM, "Reset", &[]).map(|_| "reset"),
                Ok(None) => qmi_restart(&physdev).map(|()| "reset over QMI"),
                Err(e) => Err(e),
            };
            match asked {
                Ok(how) => flipper_log::logline!("modem          {how}"),
                Err(e) => flipper_log::logline!("modem          reset refused: {e}"),
            }
        });
        if let Err(e) = started {
            flipper_log::logline!("modem          cannot start a reset: {e}");
        }
    }

    /// Restart the module in `physdev` over QMI, as root, through its own control
    /// node: offline, then reset, as `qmicli` does it. For a modem ModemManager has no
    /// object for; `libqmi-utils` is in the image.
    fn qmi_restart(physdev: &str) -> Result<(), String> {
        let node = std::fs::read_dir("/sys/class/usbmisc")
            .map_err(|e| e.to_string())?
            .flatten()
            .find(|e| {
                std::fs::canonicalize(e.path().join("device"))
                    .is_ok_and(|dev| dev.starts_with(physdev))
            })
            .map(|e| format!("/dev/{}", e.file_name().to_string_lossy()))
            .ok_or("no QMI port in that slot")?;
        let out = std::process::Command::new("sudo")
            .args(["-n", "sh", "-c"])
            .arg(
                "qmicli -p -d \"$1\" --dms-set-operating-mode=offline && \
                 qmicli -p -d \"$1\" --dms-set-operating-mode=reset",
            )
            .args(["sh", &node])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("sudo: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&out.stderr);
        Err(said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("failed").trim().into())
    }

    fn focused() -> bool {
        shared().focused.load(Ordering::Relaxed) > 0
    }

    fn publish(fresh: Vec<Modem>) {
        let s = shared();
        if let Ok(mut cur) = s.modems.lock() {
            if *cur != fresh {
                *cur = fresh;
                s.generation.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// What the watcher remembers between readings.
    #[derive(Default)]
    struct Memory {
        /// The last cells read for each modem, by object path.
        cells: HashMap<String, Vec<Cell>>,
        cells_at: Option<Instant>,
        /// Set once the bus policy has refused `GetCellInfo`: asking again every five
        /// seconds would only fill the log. Cleared when a screen takes focus.
        cells_refused: bool,
        /// Modems whose `Signal.Setup` was refused at this rate, for the same reason.
        setup_refused: HashSet<(String, u32)>,
        /// The last per-antenna readings for each modem, or why there are none.
        antennas: HashMap<String, Result<Vec<Antennas>, String>>,
        antennas_at: Option<Instant>,
    }

    fn run(told: Sender<Wake>, wakes: Receiver<Wake>) {
        let mut memory = Memory::default();
        loop {
            let conn = match Connection::system() {
                Ok(conn) => conn,
                Err(e) => {
                    flipper_log::logline!("modem          no system bus: {e}");
                    publish(Vec::new());
                    thread::sleep(RETRY);
                    continue;
                }
            };
            if let Err(e) = listen(&conn, told.clone()) {
                flipper_log::logline!("modem          cannot follow ModemManager: {e}");
            }
            publish(read(&conn, &mut memory));
            loop {
                // Only a focused screen has a reason to wake on a timer: the cells, and
                // on the Signal page the antennas.
                let wake = if focused() {
                    let left = |at: Option<Instant>, every: Duration| {
                        at.map_or(Duration::ZERO, |at| every.saturating_sub(at.elapsed()))
                    };
                    let mut due = left(memory.cells_at, CELLS_EVERY);
                    if antennas_wanted() {
                        due = due.min(left(memory.antennas_at, ANTENNAS_EVERY));
                    }
                    match wakes.recv_timeout(due) {
                        Ok(wake) => Some(wake),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                } else {
                    match wakes.recv() {
                        Ok(wake) => Some(wake),
                        Err(_) => return,
                    }
                };
                let mut ended = false;
                match wake {
                    Some(Wake::Told) => {
                        while let Ok(next) = wakes.recv_timeout(SETTLE) {
                            ended |= matches!(next, Wake::Ended);
                        }
                    }
                    Some(Wake::Focus) => {
                        // Ask straight away, and again even if it was refused before:
                        // the policy file may have been installed since.
                        memory.cells_at = None;
                        memory.antennas_at = None;
                        memory.cells_refused = false;
                        memory.setup_refused.clear();
                    }
                    Some(Wake::Ended) => ended = true,
                    None => {}
                }
                if !focused() {
                    memory.cells.clear();
                    memory.cells_at = None;
                }
                if !antennas_wanted() {
                    memory.antennas.clear();
                }
                publish(read(&conn, &mut memory));
                if ended {
                    break;
                }
            }
            thread::sleep(RETRY);
        }
    }

    /// Forward every signal ModemManager sends, and its name changing hands, to the
    /// watcher. Matched on ModemManager's object paths rather than its bus name: a
    /// signal carries the sender's unique name, which is new after every restart.
    fn listen(conn: &Connection, told: Sender<Wake>) -> zbus::Result<()> {
        let ours = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path_namespace(ROOT)?
            .build();
        let owner = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .add_arg(BUS)?
            .build();
        for rule in [ours, owner] {
            let messages = MessageIterator::for_match_rule(rule, conn, Some(64))?;
            let told = told.clone();
            thread::Builder::new()
                .name("mm-signals".into())
                .spawn(move || {
                    for message in messages {
                        if message.is_err() || told.send(Wake::Told).is_err() {
                            break;
                        }
                    }
                    let _ = told.send(Wake::Ended);
                })
                .map_err(|e| zbus::Error::Failure(e.to_string()))?;
        }
        Ok(())
    }

    type Props = HashMap<String, OwnedValue>;
    type Managed = HashMap<OwnedObjectPath, HashMap<String, Props>>;

    /// Every modem, from one call. ModemManager not running is no modems.
    fn read(conn: &Connection, memory: &mut Memory) -> Vec<Modem> {
        // The clocks move whenever their time comes, asked or not: `run` sleeps until
        // the next one, and one left behind by a refusal or a missing ModemManager
        // would wake it at once, forever.
        let cells_time = focused() && memory.cells_at.is_none_or(|at| at.elapsed() >= CELLS_EVERY);
        if cells_time {
            memory.cells_at = Some(Instant::now());
        }
        let cells_due = cells_time && !memory.cells_refused;
        let antennas_due =
            antennas_wanted() && memory.antennas_at.is_none_or(|at| at.elapsed() >= ANTENNAS_EVERY);
        if antennas_due {
            memory.antennas_at = Some(Instant::now());
        }
        let managed: Managed =
            match Proxy::new(conn, BUS, ROOT, "org.freedesktop.DBus.ObjectManager")
                .and_then(|om| om.call("GetManagedObjects", &()))
            {
                Ok(managed) => managed,
                Err(_) => return Vec::new(),
            };
        let rate = if focused() { RATE_FOCUSED } else { RATE_IDLE };
        let version = version(conn);
        let mut out = Vec::new();
        for (path, ifaces) in &managed {
            let Some(props) = ifaces.get(MODEM) else { continue };
            let path = path.as_str();
            let signal = ifaces.get(SIGNAL);
            if signal.is_some() && signal.and_then(|s| u32_of(s, "Rate")) != Some(rate) {
                set_rate(path, rate, memory);
            }
            if cells_due {
                match cell_info(path) {
                    Ok(cells) => {
                        memory.cells.insert(path.to_string(), cells);
                    }
                    Err(e) => {
                        memory.cells_refused = true;
                        flipper_log::logline!("modem          no cell info: {e}");
                    }
                }
            }
            if antennas_due && str_of(props, "Plugin").as_deref() == Some("quectel") {
                memory.antennas.insert(path.to_string(), antennas_of(path));
            }
            let mut m = modem(props, ifaces.get(GPP), signal, memory.cells.get(path), version);
            match memory.antennas.get(path) {
                Some(Ok(sets)) => m.antennas = sets.clone(),
                Some(Err(why)) => m.antennas_note = why.clone(),
                None if antennas_wanted() && m.plugin != "quectel" => {
                    m.antennas_note = "Not on this modem".into()
                }
                None => {}
            }
            // The SIM and the bearer are objects of their own, outside the managed
            // set, so each is one more call: made only while a screen shows them.
            if focused() {
                m.sim = object_of(props, "Sim").and_then(|sim| sim_of(conn, &sim));
                m.bearer = bearer_of(conn, props);
            }
            out.push(m);
        }
        // Forget the cells of modems that have gone: a modem that comes back is a new
        // object, and its old path will not be used again.
        memory.cells.retain(|path, _| managed.keys().any(|p| p.as_str() == path));
        out
    }

    /// One ModemManager method as root, through `sudo -n busctl`, and its reply.
    ///
    /// For what MM leaves to polkit's Device.Control: `Reset`, `Signal.Setup`,
    /// `GetCellInfo` and `Command`. Its defaults allow those to root and an active
    /// local session, and flipctl has no session. Granting them to flipctl's user
    /// would grant them to every app it starts, which runs as that user, so flipctl
    /// asks as root, as it does every privileged thing, and its user gets nothing.
    /// `args` is busctl's: the signature, then each argument.
    fn as_root(
        path: &str,
        iface: &str,
        method: &str,
        args: &[&str],
    ) -> Result<serde_json::Value, String> {
        let out = std::process::Command::new("sudo")
            .args(["-n", "busctl", "--system", "--json=short", "--timeout=10", "call", BUS])
            .args([path, iface, method])
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("sudo: {e}"))?;
        if !out.status.success() {
            let said = String::from_utf8_lossy(&out.stderr);
            return Err(said
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("failed")
                .trim()
                .into());
        }
        if out.stdout.iter().all(u8::is_ascii_whitespace) {
            return Ok(serde_json::Value::Null);
        }
        serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
    }

    /// The per-antenna readings, from the three Quectel commands through MM's own
    /// AT port queue. MM refuses `Command()` unless it runs with `--debug`.
    fn antennas_of(path: &str) -> Result<Vec<Antennas>, String> {
        let ask = |cmd: &str| -> Result<String, String> {
            match as_root(path, MODEM, "Command", &["su", cmd, "3"]) {
                Ok(reply) => Ok(reply["data"][0].as_str().unwrap_or_default().to_string()),
                Err(said) if said.contains("debug mode") => {
                    Err("Needs ModemManager debug mode".into())
                }
                Err(said) => Err(said),
            }
        };
        let sets = super::antennas(&ask("AT+QRSRP")?, &ask("AT+QRSRQ")?, &ask("AT+QSINR")?);
        if sets.is_empty() {
            return Err("No reading: LTE and 5G only".into());
        }
        Ok(sets)
    }

    fn set_rate(path: &str, rate: u32, memory: &mut Memory) {
        if memory.setup_refused.contains(&(path.to_string(), rate)) {
            return;
        }
        if let Err(e) = as_root(path, SIGNAL, "Setup", &["u", &rate.to_string()]) {
            flipper_log::logline!("modem          signal setup {rate}s refused: {e}");
            memory.setup_refused.insert((path.to_string(), rate));
        }
    }

    fn cell_info(path: &str) -> Result<Vec<Cell>, String> {
        as_root(path, MODEM, "GetCellInfo", &[]).map(|reply| cells(&reply))
    }

    /// `GetCellInfo`'s reply as busctl writes it in JSON: one `aa{sv}`, each value a
    /// variant spelled `{"type": .., "data": ..}`.
    pub(super) fn cells(reply: &serde_json::Value) -> Vec<Cell> {
        let none = Vec::new();
        let list = reply["data"][0].as_array().unwrap_or(&none);
        list.iter()
            .map(|c| {
                let v = |k: &str| &c[k]["data"];
                let u32_of = |k: &str| v(k).as_u64().and_then(|n| u32::try_from(n).ok());
                let str_of = |k: &str| v(k).as_str().map(str::to_string);
                // MM reports a missing value as -3276.8, unfiltered.
                let f64_of = |k: &str| v(k).as_f64().filter(|n| n.is_finite() && *n > -1000.0);
                let rat = match u32_of("cell-type") {
                    Some(api::CELL_UMTS) => Rat::Umts,
                    Some(api::CELL_LTE) => Rat::Lte,
                    Some(api::CELL_5GNR) => Rat::Nr,
                    _ => Rat::Other,
                };
                let channel = match rat {
                    Rat::Umts => u32_of("uarfcn"),
                    Rat::Lte => u32_of("earfcn"),
                    Rat::Nr => u32_of("nrarfcn"),
                    Rat::Other => None,
                };
                Cell {
                    rat,
                    serving: v("serving").as_bool().unwrap_or(false),
                    channel,
                    // Hex, as MM gives it: "14C" is PCI 332.
                    pci: str_of("physical-ci").and_then(|h| u32::from_str_radix(&h, 16).ok()),
                    ci: str_of("ci").unwrap_or_default(),
                    tac: str_of("tac").unwrap_or_default(),
                    rsrp: f64_of("rsrp"),
                    rsrq: f64_of("rsrq"),
                    sinr: f64_of("sinr"),
                }
            })
            .collect()
    }

    fn modem(
        props: &Props,
        gpp: Option<&Props>,
        signal: Option<&Props>,
        cells: Option<&Vec<Cell>>,
        version: (u32, u32, u32),
    ) -> Modem {
        let gpp_str = |k: &str| gpp.and_then(|g| str_of(g, k)).unwrap_or_default();
        let sig = |iface: &str| signal.and_then(|s| dict_of(s, iface)).unwrap_or_default();
        let (lte, nr, umts) = (sig("Lte"), sig("Nr5g"), sig("Umts"));
        Modem {
            physdev: str_of(props, "Physdev").unwrap_or_default(),
            model: str_of(props, "Model").unwrap_or_default(),
            imei: str_of(props, "EquipmentIdentifier").unwrap_or_default(),
            state: props.get("State").and_then(|v| i32::try_from(&**v).ok()).unwrap_or(0),
            failed_reason: u32_of(props, "StateFailedReason").unwrap_or(0),
            access_tech: u32_of(props, "AccessTechnologies").unwrap_or(0),
            quality: props
                .get("SignalQuality")
                .and_then(|v| <(u32, bool)>::try_from(v.try_clone().ok()?).ok())
                .map(|(q, _recent)| q),
            operator_name: gpp_str("OperatorName"),
            operator_code: gpp_str("OperatorCode"),
            registration: gpp.and_then(|g| u32_of(g, "RegistrationState")).unwrap_or(0),
            lte: Lte {
                rssi: f64_of(&lte, "rssi"),
                rsrp: f64_of(&lte, "rsrp"),
                rsrq: f64_of(&lte, "rsrq"),
                snr: f64_of(&lte, "snr"),
            },
            nr: Nr {
                rsrp: f64_of(&nr, "rsrp"),
                rsrq: f64_of(&nr, "rsrq"),
                snr: f64_of(&nr, "snr"),
            },
            umts: Umts {
                rssi: f64_of(&umts, "rssi"),
                rscp: f64_of(&umts, "rscp"),
                ecio: f64_of(&umts, "ecio"),
            },
            cells: cells.cloned().unwrap_or_default(),
            manufacturer: str_of(props, "Manufacturer").unwrap_or_default(),
            revision: str_of(props, "Revision").unwrap_or_default(),
            hardware_revision: str_of(props, "HardwareRevision").unwrap_or_default(),
            carrier_config: str_of(props, "CarrierConfiguration").unwrap_or_default(),
            carrier_revision: str_of(props, "CarrierConfigurationRevision").unwrap_or_default(),
            plugin: str_of(props, "Plugin").unwrap_or_default(),
            primary_port: str_of(props, "PrimaryPort").unwrap_or_default(),
            ports: props
                .get("Ports")
                .and_then(|v| Vec::<(String, u32)>::try_from(v.try_clone().ok()?).ok())
                .unwrap_or_default()
                .into_iter()
                .map(|(name, kind)| format!("{name} ({})", api::port_type(kind)))
                .collect(),
            drivers: strs_of(props, "Drivers"),
            usb_speed: str_of(props, "Physdev").and_then(|dev| {
                std::fs::read_to_string(format!("{dev}/speed")).ok()?.trim().parse().ok()
            }),
            own_numbers: strs_of(props, "OwnNumbers"),
            unlock_required: u32_of(props, "UnlockRequired").unwrap_or(0),
            unlock_retries: props
                .get("UnlockRetries")
                .and_then(|v| HashMap::<u32, u32>::try_from(v.try_clone().ok()?).ok())
                .map(|m| {
                    let mut v: Vec<(u32, u32)> = m.into_iter().collect();
                    v.sort();
                    v
                })
                .unwrap_or_default(),
            sim: None,
            bearer: None,
            antennas: Vec::new(),
            antennas_note: String::new(),
            mm_version: version,
        }
    }

    /// ModemManager's `Version`, as numbers: `1.24.0` is `(1, 24, 0)`, and one it
    /// will not give is `(0, 0, 0)`. Asked each read, so an upgrade under a running
    /// flipctl is noticed; one property, read without privilege.
    fn version(conn: &Connection) -> (u32, u32, u32) {
        let said: Option<String> =
            Proxy::new(conn, BUS, ROOT, BUS).and_then(|p| p.get_property::<String>("Version")).ok();
        said.as_deref().map_or((0, 0, 0), super::parse_version)
    }

    fn all(conn: &Connection, path: &str, iface: &str) -> Option<Props> {
        Proxy::new(conn, BUS, path, "org.freedesktop.DBus.Properties")
            .and_then(|p| p.call("GetAll", &(iface,)))
            .ok()
    }

    fn sim_of(conn: &Connection, path: &str) -> Option<Sim> {
        let p = all(conn, path, "org.freedesktop.ModemManager1.Sim")?;
        let s = |k: &str| str_of(&p, k).unwrap_or_default();
        Some(Sim {
            iccid: s("SimIdentifier"),
            imsi: s("Imsi"),
            operator_id: s("OperatorIdentifier"),
            operator_name: s("OperatorName"),
            eid: s("Eid"),
        })
    }

    /// The modem's connected bearer, or its first when none is connected.
    fn bearer_of(conn: &Connection, props: &Props) -> Option<Bearer> {
        let paths = props
            .get("Bearers")
            .and_then(|v| Vec::<OwnedObjectPath>::try_from(v.try_clone().ok()?).ok())
            .unwrap_or_default();
        let bearers: Vec<Props> = paths
            .iter()
            .filter_map(|p| all(conn, p.as_str(), "org.freedesktop.ModemManager1.Bearer"))
            .collect();
        let b =
            bearers.iter().find(|b| bool_of(b, "Connected") == Some(true)).or(bearers.first())?;
        let ip4 = dict_of(b, "Ip4Config").unwrap_or_default();
        let ip6 = dict_of(b, "Ip6Config").unwrap_or_default();
        let with_prefix = |ip: &Props| match (str_of(ip, "address"), u32_of(ip, "prefix")) {
            (Some(a), Some(p)) if !a.is_empty() => format!("{a}/{p}"),
            (Some(a), _) => a,
            _ => String::new(),
        };
        let stats = dict_of(b, "Stats").unwrap_or_default();
        // The interface's own counters: MM's stay at zero unless something has turned
        // its statistics polling on.
        let iface = str_of(b, "Interface").unwrap_or_default();
        let u64_of = |k: &str| {
            let sysfs = if k == "rx-bytes" { "rx_bytes" } else { "tx_bytes" };
            let counted =
                std::fs::read_to_string(format!("/sys/class/net/{iface}/statistics/{sysfs}"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
            stats.get(k).and_then(|v| u64::try_from(&**v).ok()).unwrap_or(0).max(counted)
        };
        Some(Bearer {
            connected: bool_of(b, "Connected").unwrap_or(false),
            iface: str_of(b, "Interface").unwrap_or_default(),
            apn: dict_of(b, "Properties").and_then(|p| str_of(&p, "apn")).unwrap_or_default(),
            ipv4: with_prefix(&ip4),
            ipv4_gateway: str_of(&ip4, "gateway").unwrap_or_default(),
            ipv6: with_prefix(&ip6),
            dns: ["dns1", "dns2", "dns3"]
                .iter()
                .flat_map(|k| [str_of(&ip4, k), str_of(&ip6, k)])
                .flatten()
                .filter(|d| !d.is_empty())
                .collect(),
            mtu: u32_of(&ip4, "mtu"),
            rx_bytes: u64_of("rx-bytes"),
            tx_bytes: u64_of("tx-bytes"),
            duration: stats.get("duration").and_then(|v| u32::try_from(&**v).ok()).unwrap_or(0),
        })
    }

    fn object_of(p: &Props, k: &str) -> Option<String> {
        match p.get(k).map(|v| &**v) {
            Some(Value::ObjectPath(o)) if o.as_str() != "/" => Some(o.to_string()),
            _ => None,
        }
    }

    fn strs_of(p: &Props, k: &str) -> Vec<String> {
        p.get(k).and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok()).unwrap_or_default()
    }

    fn str_of(p: &Props, k: &str) -> Option<String> {
        match p.get(k).map(|v| &**v) {
            Some(Value::Str(s)) => Some(s.to_string()),
            _ => None,
        }
    }

    fn u32_of(p: &Props, k: &str) -> Option<u32> {
        p.get(k).and_then(|v| u32::try_from(&**v).ok())
    }

    fn bool_of(p: &Props, k: &str) -> Option<bool> {
        p.get(k).and_then(|v| bool::try_from(&**v).ok())
    }

    /// A value ModemManager has, or `None`: it reports a missing one as -3276.8,
    /// unfiltered, so anything that low is treated as not there.
    fn f64_of(p: &Props, k: &str) -> Option<f64> {
        p.get(k).and_then(|v| f64::try_from(&**v).ok()).filter(|v| v.is_finite() && *v > -1000.0)
    }

    fn dict_of(p: &Props, k: &str) -> Option<Props> {
        Props::try_from(p.get(k)?.try_clone().ok()?).ok()
    }
}

/// The modems the tests read, as ModemManager reported them: this crate's and
/// the pages' in flipper-ui.
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures {
    use super::*;

    pub const M2: &str = "/sys/devices/platform/soc/23400000.usb/xhci-hcd.0.auto/usb2/2-1/2-1.4";

    /// The RM520N-GL on the test unit, connected on Vodafone UK in NSA, with the
    /// values ModemManager reported on 2026-10-21.
    pub fn rm520() -> Modem {
        Modem {
            physdev: M2.into(),
            model: "RM520N-GL".into(),
            imei: "867922072001297".into(),
            state: api::STATE_CONNECTED,
            access_tech: api::TECH_LTE | api::TECH_5GNR,
            quality: Some(44),
            operator_name: "vodafone UK".into(),
            operator_code: "23415".into(),
            registration: 1,
            lte: Lte { rssi: Some(-87.0), rsrp: Some(-120.0), rsrq: Some(-15.0), snr: Some(-5.8) },
            nr: Nr { rsrp: Some(-115.0), rsrq: Some(-20.0), snr: None },
            cells: vec![
                Cell { rat: Rat::Lte, serving: true, channel: Some(223), ..Cell::default() },
                Cell { rat: Rat::Lte, serving: false, channel: Some(6300), ..Cell::default() },
                Cell { rat: Rat::Lte, serving: false, channel: Some(2850), ..Cell::default() },
            ],
            ..Modem::default()
        }
    }

    pub fn at(physdev: &str, imei: &str) -> Modem {
        Modem { physdev: physdev.into(), imei: imei.into(), ..rm520() }
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    #[test]
    fn ports_are_named_by_socket_not_by_bus() {
        assert_eq!(port(M2).name, "M.2");
        // The same slot at USB 2 speed.
        assert_eq!(
            port("/sys/devices/platform/soc/23400000.usb/xhci-hcd.0.auto/usb1/1-1/1-1.4").name,
            "M.2"
        );
        assert_eq!(
            port("/sys/devices/platform/soc/23400000.usb/xhci-hcd.0.auto/usb2/2-1/2-1.2").name,
            "USB-A"
        );
        assert_eq!(
            port("/sys/devices/platform/soc/23400000.usb/xhci-hcd.0.auto/usb2/2-1/2-1.3").name,
            "USB-C2"
        );
        assert_eq!(
            port("/sys/devices/platform/soc/23000000.usb/xhci-hcd.1.auto/usb4/4-1").name,
            "USB-C1"
        );
        assert_eq!(
            port("/sys/devices/platform/soc/22000000.pcie/pci0000:00/0000:00:00.0/0000:01:00.0")
                .name,
            "M.2"
        );
        // Behind a hub on USB-A: the socket, and the hub's port for later.
        let hubbed =
            port("/sys/devices/platform/soc/23400000.usb/xhci-hcd.0.auto/usb2/2-1/2-1.2/2-1.2.3");
        assert_eq!((hubbed.name.as_str(), hubbed.sub), ("USB-A", Some(3)));
    }

    #[test]
    fn two_modems_on_one_hub_get_their_hub_port() {
        let hub = "/sys/devices/platform/soc/23400000.usb/xhci-hcd.0.auto/usb2/2-1/2-1.2/2-1.2.";
        let names: Vec<String> =
            ordered(&[at(&format!("{hub}4"), "4"), at(&format!("{hub}1"), "1")])
                .into_iter()
                .map(|(n, _)| n)
                .collect();
        assert_eq!(names, ["USB-A 1", "USB-A 4"]);
    }

    /// PCIe mode: MM lists the same module twice, and it is one entry.
    #[test]
    fn one_imei_is_one_modem() {
        let usb_side = Modem { state: api::STATE_ENABLED, ..rm520() };
        let pcie = Modem {
            physdev: "/sys/devices/platform/soc/22000000.pcie/pci0000:00/0000:00:00.0/0000:01:00.0"
                .into(),
            ..rm520()
        };
        let both = [usb_side, pcie];
        let kept = ordered(&both);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].1.physdev.contains("pcie"));
    }

    /// Off by its switch or by ModemManager, which Airplane Mode does: no badge.
    #[test]
    fn a_modem_switched_off_is_off() {
        let m = rm520();
        assert!(!off(&m, false));
        assert!(off(&m, true));
        assert!(off(&Modem { state: api::STATE_DISABLED, ..m.clone() }, false));
        assert!(off(&Modem { state: api::STATE_DISABLING, ..m.clone() }, false));
        assert!(!off(&Modem { state: api::STATE_FAILED, ..m }, false));
    }

    #[test]
    fn technology_is_worded_as_agreed() {
        assert_eq!(Tech::from_bits(49152), Some(Tech::Nsa));
        assert_eq!(Tech::from_bits(16384), Some(Tech::Lte));
        assert_eq!(Tech::from_bits(api::TECH_5GNR).map(Tech::long), Some("5G SA (Standalone 5G+)"));
        assert_eq!(Tech::from_bits(api::TECH_HSPA_PLUS | api::TECH_UMTS), Some(Tech::HspaPlus));
        assert_eq!(Tech::from_bits(api::TECH_EDGE).map(short), Some("2G"));
        assert_eq!(Tech::from_bits(0), None);
    }

    /// Bars and percentage come from RSRP, 5 dB a bar; in NSA from the 4G anchor.
    #[test]
    fn signal_follows_rsrp() {
        let m = rm520();
        assert_eq!(percent(&m), Some(10));
        assert_eq!(bars(percent(&m), 10), 1);
        let strong = Modem { lte: Lte { rsrp: Some(-80.0), ..m.lte }, ..m.clone() };
        assert_eq!((percent(&strong), bars(percent(&strong), 10)), (Some(90), 9));
        let dead = Modem { lte: Lte { rsrp: Some(-140.0), ..m.lte }, ..m.clone() };
        assert_eq!(bars(percent(&dead), 10), 0);
        // No Signal.Setup yet: MM's own number stands in.
        let unset = Modem { lte: Lte::default(), ..m.clone() };
        assert_eq!(percent(&unset), Some(44));
        // Not registered: nothing to show.
        assert_eq!(percent(&Modem { access_tech: 0, ..m }), None);
        // The status bar's five.
        assert_eq!(bars(Some(44), 5), 3);
    }

    /// With a ModemManager that has the shared helper, its rule: the worked examples
    /// from upstream !1518 (35%) and !1523 (31%).
    #[test]
    fn a_new_modemmanager_brings_its_rsrp_snr_rule() {
        let new = |rsrp: f64, snr: f64| Modem {
            mm_version: MM_RSRP_SNR_QUALITY,
            lte: Lte { rsrp: Some(rsrp), snr: Some(snr), ..Lte::default() },
            ..rm520()
        };
        assert_eq!(percent(&new(-106.0, 9.0)), Some(35));
        assert_eq!(percent(&new(-101.0, -3.0)), Some(31));
        // The better radio wins in NSA.
        let nsa = Modem {
            access_tech: api::TECH_LTE | api::TECH_5GNR,
            nr: Nr { rsrp: Some(-80.0), snr: Some(20.0), ..Nr::default() },
            ..new(-106.0, 9.0)
        };
        assert_eq!(percent(&nsa), Some(62));
        assert_eq!(parse_version("1.25.95-dev"), (1, 25, 95));
        assert_eq!(parse_version("1.26.0"), MM_RSRP_SNR_QUALITY);
        assert_eq!(parse_version(""), (0, 0, 0));
        // An older one keeps this module's RSRP window.
        let old = Modem { mm_version: (1, 24, 0), ..new(-104.0, -1.0) };
        assert_eq!(percent(&old), Some(42));
    }

    #[test]
    fn channels_name_their_bands() {
        let lte = |ch| {
            band(&Cell { rat: Rat::Lte, serving: true, channel: Some(ch), ..Cell::default() })
                .map(|b| b.label())
        };
        assert_eq!(lte(223).as_deref(), Some("B1 2100 MHz"));
        assert_eq!(lte(6300).as_deref(), Some("B20 800 MHz"));
        assert_eq!(lte(2850).as_deref(), Some("B7 2600 MHz"));
        assert_eq!(lte(3501).as_deref(), Some("B8 900 MHz"));
        let nr = |ch| {
            band(&Cell { rat: Rat::Nr, serving: true, channel: Some(ch), ..Cell::default() })
                .map(|b| b.label())
        };
        // 3500 MHz and 3840 MHz.
        assert_eq!(nr(633_334).as_deref(), Some("n78 3500 MHz"));
        assert_eq!(nr(656_000).as_deref(), Some("n77 3700 MHz"));
        // 632.5 MHz.
        assert_eq!(nr(126_500).as_deref(), Some("n71 600 MHz"));
        let umts =
            band(&Cell { rat: Rat::Umts, serving: true, channel: Some(10700), ..Cell::default() });
        assert_eq!(umts.map(|b| b.label()).as_deref(), Some("B1 2100 MHz"));
    }

    /// The serving 4G cell only: B20 and B7 were aggregated, and MM listed them as
    /// neighbours, so they are not shown as bands in use.
    #[test]
    fn only_serving_cells_are_bands_in_use() {
        assert_eq!(bands(&rm520()).as_deref(), Some("B1 2100 MHz"));
        let mut nsa = rm520();
        nsa.cells.push(Cell {
            rat: Rat::Nr,
            serving: true,
            channel: Some(633_334),
            ..Cell::default()
        });
        assert_eq!(bands(&nsa).as_deref(), Some("B1 2100 MHz + n78 3500 MHz"));
        assert_eq!(bands(&Modem { cells: vec![], ..nsa }), None);
    }

    /// The replies the RM520N-GL gave on 2026-10-24, on B20: two paths only.
    #[test]
    fn antenna_replies_parse() {
        let sets = antennas(
            "+QRSRP: -114,-115,-32768,-32768,LTE",
            "+QRSRQ: -12,-13,-32768,-32768,LTE",
            "+QSINR: 2,0,-32768,-32768,LTE",
        );
        assert_eq!(
            sets,
            [Antennas {
                rat: "LTE".into(),
                rsrp: [Some(-114), Some(-115), None, None],
                rsrq: [Some(-12), Some(-13), None, None],
                sinr: [Some(2), Some(0), None, None],
            }]
        );
        // Two radios in NSA, one line each; and noise around the reply.
        let nsa = parse_paths(
            "\r\n+QRSRP: -100,-101,-102,-103,LTE\r\n+QRSRP: -90,-91,-92,-93,NR5G\r\nOK",
            "+QRSRP:",
        );
        assert_eq!(nsa.len(), 2);
        assert_eq!(nsa[1].0, "NR5G");
        assert!(parse_paths("ERROR", "+QRSRP:").is_empty());
        assert!(parse_paths("+QRSRP: LTE", "+QRSRP:").is_empty());
    }

    /// The RM520N-GL's ports as `busctl` showed the numbers and `mmcli` the names.
    #[test]
    fn port_types_are_mms() {
        let named: Vec<&str> = [6, 9, 5, 3, 3, 2].map(api::port_type).to_vec();
        assert_eq!(named, ["qmi", "ignored", "gps", "at", "at", "net"]);
    }
}

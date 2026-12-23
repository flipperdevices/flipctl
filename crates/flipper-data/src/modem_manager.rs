//! A modem as ModemManager describes it, and what the pages work out from that:
//! its port, its connection type, its signal and its bands.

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

/// The modems the tests read, as ModemManager reported them: this crate's and
/// the modem pages' in flipper-vmodel.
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

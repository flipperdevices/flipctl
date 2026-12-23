//! The 5G Modem pages, as plain data: what the Network menu and the modem's own
//! screen make of the modems `modem_manager` reports.
//!
//! Nothing here talks to ModemManager or reads what it says; `modem_manager` does
//! both, from which modem is which to which band a channel is in. Nothing here draws
//! either: the binary maps `Line` onto the detail screen's rows. What is left is
//! every decision the pages make -- what state to say, where each run of text goes,
//! which connector a receive path is on -- and those are tested here against what
//! the RM520N-GL on the test unit reported.
//!
//! The plan these follow is the docs site's `cpu-software/flipctl/5g-modem-app`.

use flipper_data::modem_manager::{
    api, band, bands, bars, ordered, percent, port, short, Antennas, Band, Cell, Lte, Modem, Nr,
    Rat, Tech, Umts, PATHS,
};
use flipper_data::simsel::Card;
use flipper_gfx::font;
use flipper_gfx::theme::{count, metric, PANEL_W};

// ── The Network menu ──────────────────────────────────────────────────────────

/// One `5G Modem` entry in the Network menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// What the entry opens: the port name, or empty when there is no modem.
    pub key: String,
    /// The port, drawn after the label. Empty unless there is more than one modem.
    pub tag: String,
    pub status: String,
}

/// The Network menu's `5G Modem` entries: one when there is no modem or one modem,
/// with no port name, and one per modem with its port name when there are more.
///
/// `blocked` says whether the M.2 slot's rfkill switch is on; it belongs to that
/// slot alone.
pub fn entries(modems: &[Modem], blocked: bool) -> Vec<Entry> {
    let ordered = ordered(modems);
    if ordered.is_empty() {
        return vec![Entry { key: String::new(), tag: String::new(), status: "No modem".into() }];
    }
    let several = ordered.len() > 1;
    ordered
        .into_iter()
        .map(|(name, m)| Entry {
            tag: if several { name.clone() } else { String::new() },
            status: status(m, blocked && name == "M.2"),
            key: name,
        })
        .collect()
}

/// What the menu entry says on its right.
pub fn status(m: &Modem, blocked: bool) -> String {
    use api::*;
    if blocked {
        return "Disabled".into();
    }
    let registered = !matches!(m.registration, REG_IDLE | REG_DENIED | REG_UNKNOWN);
    match m.state {
        STATE_FAILED => match m.failed_reason {
            FAILED_SIM_MISSING | FAILED_ESIM_WITHOUT_PROFILES => "No SIM".into(),
            FAILED_SIM_ERROR => "SIM error".into(),
            _ => "Modem failed".into(),
        },
        STATE_LOCKED => "SIM locked".into(),
        // MM's own off, without the switch: NetworkManager's WWAN radio, or mmcli.
        STATE_DISABLED | STATE_DISABLING => "Off".into(),
        STATE_CONNECTED => operator(m).unwrap_or_else(|| "Connected".into()),
        // On a network and staying there: nothing is bringing data up, which is
        // NetworkManager's to do with a profile that fits the SIM.
        STATE_REGISTERED if registered => "Connected, no data".into(),
        STATE_ENABLED if !registered => "No service".into(),
        _ if m.registration == REG_DENIED => "No service".into(),
        _ => "Connecting...".into(),
    }
}

/// The operator's name as the network sends it, or its MCC/MNC when it sends none.
fn operator(m: &Modem) -> Option<String> {
    let name = font::ascii(m.operator_name.trim());
    if !name.is_empty() {
        return Some(name);
    }
    let code = m.operator_code.trim();
    (code.len() > 3).then(|| format!("{}/{}", &code[..3], &code[3..]))
}

fn roaming(m: &Modem) -> bool {
    use api::*;
    matches!(m.registration, REG_ROAMING | REG_ROAMING_SMS_ONLY | REG_ROAMING_CSFB_NOT_PREFERRED)
}

// ── The main screen ───────────────────────────────────────────────────────────

/// How a run of text is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ink,
    /// The dim tone: the modem's name on the first item.
    Dim,
}

/// A run of text on the main screen, placed here and only drawn by the component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// The left edge, or the right edge when `right` is set.
    pub x: i32,
    /// The top of the 12px row it sits in.
    pub y: i32,
    pub text: String,
    /// The item it belongs to, so it can invert with that item's press.
    pub item: usize,
    pub tone: Tone,
    pub right: bool,
}

/// One selectable item: the band the selector frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub y: i32,
    pub h: i32,
    pub what: What,
}

/// What an item is, which decides what Ok, Info and the soft keys do on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// `5G Modem .... model .... ON/OFF`: Ok flips the switch, Info opens the device page.
    Radio,
    /// `SIM Card .... Physical`: Ok and Info open the SIM page.
    Sim,
    /// The operator and signal block: Ok opens the signal page.
    Signal,
    /// The data connection block: Ok opens the network page.
    Network,
}

impl What {
    /// Whether the Info soft key does anything here.
    pub fn has_info(self) -> bool {
        matches!(self, What::Radio | What::Sim)
    }
}

/// Where the signal bars go and how many are lit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarsAt {
    pub x: i32,
    /// The top of their row; they stand on its bottom edge.
    pub y: i32,
    pub lit: u8,
}

/// The main screen, laid out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MainView {
    pub items: Vec<Item>,
    pub runs: Vec<Run>,
    /// 1px rules between the blocks, by y.
    pub dividers: Vec<i32>,
    pub bars: Option<BarsAt>,
    /// A message alone on the screen: no modem, or one restarting.
    pub message: String,
}

/// Bars in the signal block, and their geometry.
pub const BARS: u8 = count::MODEM_BARS as u8;
const BARS_W: i32 =
    count::MODEM_BARS * metric::MODEM_BAR_W + (count::MODEM_BARS - 1) * metric::MODEM_BAR_GAP;

/// The two speeds of the data connection, bytes a second, when known.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rates {
    pub down: Option<f64>,
    pub up: Option<f64>,
}

/// The three steps the signal block names RSRP with.
pub fn rsrp_word(dbm: f64) -> &'static str {
    match dbm {
        v if v >= -90.0 => "excellent",
        v if v >= -105.0 => "good",
        _ => "weak",
    }
}

/// The three steps the signal block names SNR with.
pub fn snr_word(db: f64) -> &'static str {
    match db {
        v if v >= 20.0 => "excellent",
        v if v >= 10.0 => "good",
        _ => "poor",
    }
}

/// A speed for the network block: `980 B/s`, `13 KB/s`, `1.4 MB/s`.
pub fn rate(bytes_per_s: f64) -> String {
    match bytes_per_s.max(0.0) {
        v if v < 1000.0 => format!("{v:.0} B/s"),
        v if v < 100_000.0 => format!("{:.0} KB/s", v / 1000.0),
        v if v < 10_000_000.0 => format!("{:.1} MB/s", v / 1_000_000.0),
        v => format!("{:.0} MB/s", v / 1_000_000.0),
    }
}

/// An amount of data: `980 B`, `27 KB`, `14.2 MB`, `3.1 GB`.
pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..=999 => format!("{bytes} B"),
        1_000..=99_999 => format!("{:.1} KB", b / 1e3),
        100_000..=999_999 => format!("{:.0} KB", b / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} MB", b / 1e6),
        _ => format!("{:.1} GB", b / 1e9),
    }
}

fn width(text: &str) -> i32 {
    i32::from(font::ROW.text_width(text))
}

/// Cut `text` to `room` pixels in the row face, ending in `..` when it had to.
fn cut(text: &str, room: i32) -> String {
    if width(text) <= room {
        return text.to_string();
    }
    let mut out = String::new();
    for c in text.chars() {
        let mut probe = out.clone();
        probe.push(c);
        if width(&probe) + width("..") > room {
            break;
        }
        out = probe;
    }
    out + ".."
}

/// The main screen for `m`, top to bottom: the radio switch, the SIM, the operator
/// and signal block, and the data connection block. Every position is worked out
/// here, so the component draws and measures nothing.
///
/// `m2` is whether this is the M.2 slot, the only one with an rfkill switch;
/// `blocked` whether that switch is on, which leaves the first two items only.
/// `seen` is whether this screen has shown its modem before: one that goes away
/// from under an open screen is being reset or switched to the other SIM. `card` is
/// which card the board's selector is on: `None` off the M.2 slot, which is the only
/// one behind it.
pub fn main_view(
    m: Option<&Modem>,
    m2: bool,
    blocked: bool,
    seen: bool,
    card: Option<Card>,
    rates: Rates,
) -> MainView {
    let Some(m) = m else {
        let say = if seen { "Restarting modem" } else { "No modem found" };
        return MainView { message: say.into(), ..MainView::default() };
    };
    let row = metric::ITEM_H;
    let left = metric::MARGIN_H;
    let right = PANEL_W as i32 - metric::MARGIN_H;
    let gap = metric::MARGIN_H;
    let mut v = MainView::default();
    let mut y = metric::SUBMENU_CONTAINER_Y;
    let put =
        |v: &mut MainView, x: i32, y: i32, text: &str, item: usize, tone: Tone, at_right: bool| {
            v.runs.push(Run { x, y, text: text.into(), item, tone, right: at_right });
        };

    // 1: the radio. The switch only where there is one to throw.
    let label = "5G Modem";
    put(&mut v, left, y, label, 0, Tone::Ink, false);
    let switch = if !m2 {
        ""
    } else if blocked {
        "OFF"
    } else {
        "ON"
    };
    put(&mut v, right, y, switch, 0, Tone::Ink, true);
    let name = format!("{} {}", m.manufacturer.trim(), m.model.trim()).trim().to_string();
    let name_x = left + width(label) + gap;
    let room = right - width(switch) - gap - name_x;
    put(&mut v, name_x, y, &cut(&font::ascii(&name), room), 0, Tone::Dim, false);
    v.items.push(Item { y, h: row, what: What::Radio });
    y += row;

    // 2: the SIM, by which card the board's selector is on.
    put(&mut v, left, y, "SIM Card", 1, Tone::Ink, false);
    put(&mut v, right, y, &format!("{} >", card.map_or("SIM", Card::name)), 1, Tone::Ink, true);
    v.items.push(Item { y, h: row, what: What::Sim });
    y += row;
    if blocked {
        return v;
    }

    // 3: operator and signal.
    v.dividers.push(y);
    y += 1;
    let tech = Tech::from_bits(m.access_tech);
    let p = percent(m);
    let pct = p.map_or("--%".to_string(), |p| format!("{p}%"));
    put(&mut v, right, y, &pct, 2, Tone::Ink, true);
    let bars_x = right - width(&pct) - gap / 2 - BARS_W;
    v.bars = Some(BarsAt { x: bars_x, y, lit: bars(p, BARS) });
    put(&mut v, bars_x - gap / 2, y, tech.map_or("--", short), 2, Tone::Ink, true);
    let (strength, quality) = match tech {
        Some(Tech::Sa) => (signal_line("RSRP", m.nr.rsrp, true), snr_line(m.nr.snr)),
        Some(Tech::HspaPlus | Tech::Hspa | Tech::Umts) => (
            signal_line("RSCP", m.umts.rscp, false),
            format!("Ec/Io {}", m.umts.ecio.map_or("--".into(), |v| format!("{v:.1} dB"))),
        ),
        _ => (signal_line("RSRP", m.lte.rsrp, true), snr_line(m.lte.snr)),
    };
    put(&mut v, right, y + row, &strength, 2, Tone::Ink, true);
    put(&mut v, right, y + 2 * row, &quality, 2, Tone::Ink, true);
    let who = match (m.state, operator(m)) {
        (api::STATE_CONNECTED, Some(name)) => name,
        _ if tech.is_some() => operator(m).unwrap_or_else(|| status(m, false)),
        _ => status(m, false),
    };
    let who = if roaming(m) { format!("{who} (roaming)") } else { who };
    let wide = width(&strength).max(width(&quality));
    put(
        &mut v,
        left,
        y,
        &cut(&who, bars_x - width(tech.map_or("--", short)) - gap - left),
        2,
        Tone::Ink,
        false,
    );
    if let Some(number) = m.own_numbers.first() {
        put(&mut v, left, y + row, &cut(number, right - wide - gap - left), 2, Tone::Ink, false);
    }
    v.items.push(Item { y, h: 3 * row, what: What::Signal });
    y += 3 * row;

    // 4: the data connection.
    v.dividers.push(y);
    y += 1;
    let lines = match m.bearer.as_ref().filter(|b| b.connected) {
        Some(b) => {
            let speeds = [("Down", rates.down), ("Up", rates.up)]
                .map(|(dir, r)| r.map(|r| format!("{dir} {}", rate(r))));
            let wide = speeds.iter().flatten().map(|s| width(s)).max().unwrap_or(0);
            for (i, s) in speeds.iter().enumerate() {
                if let Some(s) = s {
                    put(&mut v, right, y + i as i32 * row, s, 3, Tone::Ink, true);
                }
            }
            let room = right - wide - gap - left;
            let mut lines = Vec::new();
            if !b.ipv4.is_empty() {
                lines.push(format!("IPv4 {}", b.ipv4.split('/').next().unwrap_or_default()));
            }
            if !b.ipv6.is_empty() {
                lines.push(format!("IPv6 {}", b.ipv6.split('/').next().unwrap_or_default()));
            }
            if !b.apn.is_empty() {
                lines.push(format!("APN {}", b.apn));
            }
            lines.into_iter().take(3).map(|l| cut(&l, room)).collect::<Vec<_>>()
        }
        None => vec!["Not connected".to_string()],
    };
    let n = (lines.len() as i32).max(2);
    for (i, l) in lines.iter().enumerate() {
        put(&mut v, left, y + i as i32 * row, l, 3, Tone::Ink, false);
    }
    v.items.push(Item { y, h: n * row, what: What::Network });
    v
}

fn signal_line(name: &str, v: Option<f64>, words: bool) -> String {
    match v {
        Some(v) if words => format!("{name} {v:.0} dBm ({})", rsrp_word(v)),
        Some(v) => format!("{name} {v:.0} dBm"),
        None => format!("{name} --"),
    }
}

fn snr_line(v: Option<f64>) -> String {
    v.map_or("SNR --".into(), |v| format!("SNR {v:.1} dB ({})", snr_word(v)))
}

// ── The pages behind it ───────────────────────────────────────────────────────

/// One line of a page opened from the main screen, drawn on the detail screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// A label in the bold face, heading what follows.
    Head(String),
    /// A label on the left and a value on the right.
    Pair { label: String, value: String },
    /// One line of text across the screen.
    Text(String),
    /// A message alone in the middle of an otherwise empty screen.
    Centered(String),
    /// A line the cursor sits on and Ok acts on: switching the SIM.
    Action(String),
}

/// The pages the main screen opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    /// Info on the radio item.
    Device,
    /// Ok or Info on the SIM item.
    Sim,
    /// Ok on the signal block.
    Signal,
    /// Ok on the data connection block.
    Network,
    /// The Config soft key. A placeholder for now.
    Config,
}

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Page::Main => "",
            Page::Device => "Device",
            Page::Sim => "SIM Card",
            Page::Signal => "Signal",
            Page::Network => "Network",
            Page::Config => "Config",
        }
    }
}

fn pair(label: &str, value: &str) -> Line {
    Line::Pair {
        label: label.into(),
        value: if value.is_empty() { "-".into() } else { value.into() },
    }
}

fn dbm(v: Option<f64>) -> String {
    v.map_or("-".into(), |v| format!("{v:.0} dBm"))
}

fn db(v: Option<f64>) -> String {
    v.map_or("-".into(), |v| format!("{v:.1} dB"))
}

/// A page's lines. `card` is the card the board's selector is on, for the SIM page,
/// and `rates` the data connection's speed, for the network page.
pub fn page(page: Page, m: Option<&Modem>, card: Option<Card>, rates: Rates) -> Vec<Line> {
    let Some(m) = m else {
        return vec![Line::Centered("No modem found".into())];
    };
    match page {
        Page::Main => Vec::new(),
        Page::Device => device(m),
        Page::Sim => sim_page(m, card),
        Page::Signal => signal(m),
        Page::Network => network(m, rates),
        Page::Config => vec![Line::Centered("No settings yet".into())],
    }
}

fn device(m: &Modem) -> Vec<Line> {
    let link = match (m.physdev.contains("/pci"), m.usb_speed) {
        (true, _) => "PCIe".to_string(),
        (false, Some(s)) if s >= 5000 => format!("USB 3, {}", port(&m.physdev).name),
        (false, Some(_)) => format!("USB 2, {}", port(&m.physdev).name),
        (false, None) => port(&m.physdev).name,
    };
    let mut out = vec![
        pair("Manufacturer", &m.manufacturer),
        pair("Model", &m.model),
        pair("Firmware", &m.revision),
        pair("Hardware", &m.hardware_revision),
        pair("IMEI", &m.imei),
        pair("Connected", &link),
        pair("Carrier config", &m.carrier_config),
        pair("Config version", &m.carrier_revision),
        pair("MM plugin", &m.plugin),
        pair("Primary port", &m.primary_port),
        pair("Drivers", &m.drivers.join(", ")),
        Line::Head("Ports".into()),
    ];
    out.extend(m.ports.iter().map(|p| Line::Text(p.clone())));
    out
}

/// The words on the SIM page's first line, which moves the modem to the other card.
pub fn switch_label(card: Card) -> &'static str {
    match card {
        Card::Physical => "Switch to eSIM",
        Card::Esim => "Switch to physical SIM",
    }
}

fn sim_page(m: &Modem, card: Option<Card>) -> Vec<Line> {
    let pin = match m.unlock_required {
        api::LOCK_NONE => "Not required".to_string(),
        api::LOCK_SIM_PIN => "PIN required".to_string(),
        api::LOCK_SIM_PUK => "PUK required".to_string(),
        0 => "-".to_string(),
        other => format!("Locked ({other})"),
    };
    let tries =
        |lock: u32| m.unlock_retries.iter().find(|(l, _)| *l == lock).map(|(_, n)| n.to_string());
    // The switch first, where there is one: the line the cursor is on.
    let mut out: Vec<Line> =
        card.map(|c| Line::Action(switch_label(c).into())).into_iter().collect();
    out.push(pair("In use", card.map_or("SIM", Card::name)));
    out.push(pair("PIN", &pin));
    if let Some(n) = tries(api::LOCK_SIM_PIN) {
        out.push(pair("PIN tries left", &n));
    }
    if let Some(n) = tries(api::LOCK_SIM_PUK) {
        out.push(pair("PUK tries left", &n));
    }
    match &m.sim {
        Some(s) => {
            out.push(pair("ICCID", &s.iccid));
            out.push(pair("IMSI", &s.imsi));
            out.push(pair("Operator", &s.operator_id));
            if !s.operator_name.is_empty() {
                out.push(pair("SIM name", &s.operator_name));
            }
            if !s.eid.is_empty() {
                out.push(pair("EID", &s.eid));
            }
        }
        None if m.state == api::STATE_FAILED => out.push(Line::Text("No SIM card".into())),
        None => out.push(Line::Text("Reading the SIM..".into())),
    }
    out.push(pair("Phone number", m.own_numbers.first().map_or("", |s| s.as_str())));
    out
}

fn signal(m: &Modem) -> Vec<Line> {
    let tech = Tech::from_bits(m.access_tech);
    let mut out = vec![
        pair("Network", tech.map_or("Not registered", Tech::long)),
        pair("Operator", &operator(m).unwrap_or_default()),
        pair("Bands", &bands(m).unwrap_or_default()),
    ];
    if let Some(c) = m.cells.iter().find(|c| c.serving && c.rat != Rat::Nr) {
        out.push(Line::Head("Serving cell".into()));
        out.push(pair("Band", &band(c).map(|b| b.label()).unwrap_or_default()));
        out.push(pair("Channel", &c.channel.map(|ch| ch.to_string()).unwrap_or_default()));
        out.push(pair("PCI", &c.pci.map(|p| p.to_string()).unwrap_or_default()));
        out.push(pair("Cell ID", &c.ci));
        out.push(pair("TAC", &c.tac));
    }
    if m.lte != Lte::default() {
        out.push(Line::Head("4G".into()));
        out.push(pair("RSRP", &dbm(m.lte.rsrp)));
        out.push(pair("RSRQ", &db(m.lte.rsrq)));
        out.push(pair("RSSI", &dbm(m.lte.rssi)));
        out.push(pair("SNR", &db(m.lte.snr)));
    }
    if m.nr != Nr::default() {
        out.push(Line::Head("5G".into()));
        out.push(pair("RSRP", &dbm(m.nr.rsrp)));
        out.push(pair("RSRQ", &db(m.nr.rsrq)));
        out.push(pair("SNR", &db(m.nr.snr)));
    }
    if m.umts != Umts::default() {
        out.push(Line::Head("3G".into()));
        out.push(pair("RSCP", &dbm(m.umts.rscp)));
        out.push(pair("Ec/Io", &db(m.umts.ecio)));
        out.push(pair("RSSI", &dbm(m.umts.rssi)));
    }
    out.extend(antenna_lines(m));
    // Last, because it is the one list whose length changes between readings: above
    // the antennas it moved them, and whatever was being read, a line at a time.
    let neighbours: Vec<&Cell> = m.cells.iter().filter(|c| !c.serving).collect();
    if !neighbours.is_empty() {
        out.push(Line::Head("Neighbour cells".into()));
        for c in neighbours {
            let b = band(c).map_or("-".into(), |b| b.name);
            let pci = c.pci.map_or("-".into(), |p| p.to_string());
            out.push(pair(&format!("{b} PCI {pci}"), &dbm(c.rsrp)));
        }
    }
    out
}

/// Which connector each receive path is on, in the band `b`, in the order the
/// modem reports the paths (PRX, DRX, RX2, RX3): `Some(n)` for ANTn, `None` for a
/// path that has no connector in that band. From the RM520N-GL's connector table,
/// Table 32 of Quectel's RM520N Series Hardware Design V1.3, as written up in
/// docs/testing/RM520N-GL.md. RX2 and RX3 are taken to be its third and fourth
/// receive paths.
///
/// - Low bands, under 1 GHz: two paths only, primary on ANT0, diversity on ANT3.
/// - 5G n77, n78, n79 and LTE B42, B43, B48 (3.3-5 GHz): primary on ANT2, diversity
///   on ANT0, MIMO on ANT1 and ANT3.
/// - Every other band: primary on ANT0, diversity on ANT3, MIMO on ANT1 and ANT2.
pub fn connectors(b: &Band) -> [Option<u8>; 4] {
    match b.name.as_str() {
        "n77" | "n78" | "n79" | "B42" | "B43" | "B48" => [Some(2), Some(0), Some(1), Some(3)],
        _ if b.mhz < 1000 => [Some(0), Some(3), None, None],
        _ => [Some(0), Some(3), Some(1), Some(2)],
    }
}

/// The Signal page's per-antenna section: by connector, ANT0 to ANT3 in the order
/// they sit on the module, each with the receive path it carries in the band in use,
/// so a reading leads to the antenna to look at.
fn antenna_lines(m: &Modem) -> Vec<Line> {
    let mut out = vec![Line::Head("Antennas".into())];
    if m.antennas.is_empty() {
        let why = if m.antennas_note.is_empty() { "Reading.." } else { m.antennas_note.as_str() };
        out.push(Line::Text(why.into()));
        return out;
    }
    let numbers = |set: &Antennas, i: usize| match (set.rsrp[i], set.rsrq[i], set.sinr[i]) {
        (None, None, None) => "no reading".to_string(),
        (p, q, s) => {
            let n = |v: Option<i32>| v.map_or("-".into(), |v| v.to_string());
            format!("{} / {} / {}", n(p), n(q), n(s))
        }
    };
    for set in &m.antennas {
        let (rat, cell_rat) = match set.rat.as_str() {
            "NR5G" => ("5G", Rat::Nr),
            "LTE" => ("4G", Rat::Lte),
            other => (other, Rat::Other),
        };
        let b = m.cells.iter().find(|c| c.serving && c.rat == cell_rat).and_then(band);
        let head = b.as_ref().map_or(rat.to_string(), |b| format!("{rat} {}", b.name));
        out.push(pair(&head, "RSRP / RSRQ / SINR"));
        // The connector table is the RM520N-GL's; another module's paths are named
        // as the modem names them.
        match b.as_ref().filter(|_| m.model.starts_with("RM520N")).map(connectors) {
            Some(on) => {
                for ant in 0..4u8 {
                    match on.iter().position(|&c| c == Some(ant)) {
                        Some(i) => {
                            out.push(pair(&format!("ANT{ant} {}", PATHS[i]), &numbers(set, i)))
                        }
                        None => out.push(pair(&format!("ANT{ant}"), "not used on this band")),
                    }
                }
            }
            // No band or no table to go on: the paths as the modem names them, less
            // those past the last it reported on, which a two-path module lacks.
            None => {
                let has = |i: usize| set.rsrp[i].or(set.rsrq[i]).or(set.sinr[i]).is_some();
                let last = (0..PATHS.len()).rev().find(|&i| has(i)).map_or(0, |i| i + 1);
                for (i, name) in PATHS.iter().enumerate().take(last) {
                    out.push(pair(name, &numbers(set, i)));
                }
            }
        }
    }
    out
}

fn network(m: &Modem, rates: Rates) -> Vec<Line> {
    let Some(b) = m.bearer.as_ref().filter(|b| b.connected) else {
        return vec![Line::Centered("Not connected".into())];
    };
    let up = format!("{}h {:02}m", b.duration / 3600, b.duration / 60 % 60);
    vec![
        pair("Interface", &b.iface),
        pair("APN", &b.apn),
        pair("IPv4", &b.ipv4),
        pair("Gateway", &b.ipv4_gateway),
        pair("IPv6", &b.ipv6),
        pair("DNS", &b.dns.join(", ")),
        pair("MTU", &b.mtu.map(|v| v.to_string()).unwrap_or_default()),
        pair("Download", &rates.down.map(rate).unwrap_or_default()),
        pair("Upload", &rates.up.map(rate).unwrap_or_default()),
        pair("Received", &size(b.rx_bytes)),
        pair("Sent", &size(b.tx_bytes)),
        pair("Connected for", &up),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_data::modem_manager::fixtures::{at, rm520};
    use flipper_data::modem_manager::{antennas, Bearer};

    #[test]
    fn one_modem_or_none_is_one_entry_without_a_port() {
        assert_eq!(
            entries(&[], false),
            [Entry { key: "".into(), tag: "".into(), status: "No modem".into() }]
        );
        assert_eq!(
            entries(&[rm520()], false),
            [Entry { key: "M.2".into(), tag: "".into(), status: "vodafone UK".into() }]
        );
    }

    #[test]
    fn several_modems_are_named_in_socket_order() {
        let usb_a = Modem {
            state: api::STATE_FAILED,
            failed_reason: api::FAILED_SIM_MISSING,
            ..at("/sys/devices/platform/soc/23400000.usb/xhci-hcd.0.auto/usb2/2-1/2-1.2", "2")
        };
        let c2 = Modem {
            state: api::STATE_FAILED,
            failed_reason: api::FAILED_SIM_MISSING,
            ..at("/sys/devices/platform/soc/23400000.usb/xhci-hcd.0.auto/usb2/2-1/2-1.3", "3")
        };
        let shown: Vec<(String, String)> =
            entries(&[c2, usb_a, rm520()], false).into_iter().map(|e| (e.tag, e.status)).collect();
        assert_eq!(
            shown,
            [
                ("M.2".into(), "vodafone UK".into()),
                ("USB-A".into(), "No SIM".into()),
                ("USB-C2".into(), "No SIM".into()),
            ]
        );
    }

    #[test]
    fn the_entry_says_what_is_wrong_first() {
        let m = rm520();
        assert_eq!(status(&m, true), "Disabled");
        let no_sim =
            Modem { state: api::STATE_FAILED, failed_reason: api::FAILED_SIM_MISSING, ..m.clone() };
        assert_eq!(status(&no_sim, false), "No SIM");
        assert_eq!(status(&Modem { state: api::STATE_LOCKED, ..m.clone() }, false), "SIM locked");
        assert_eq!(
            status(&Modem { state: 7, registration: 2, ..m.clone() }, false),
            "Connecting..."
        );
        assert_eq!(status(&Modem { state: 8, ..m.clone() }, false), "Connected, no data");
        assert_eq!(status(&Modem { state: 10, ..m.clone() }, false), "Connecting...");
        assert_eq!(
            status(
                &Modem { state: api::STATE_ENABLED, registration: api::REG_IDLE, ..m.clone() },
                false
            ),
            "No service"
        );
        assert_eq!(status(&Modem { operator_name: "".into(), ..m }, false), "234/15");
    }

    /// The test unit as the full screen sees it: connected, with a bearer.
    fn connected() -> Modem {
        Modem {
            manufacturer: "Quectel".into(),
            own_numbers: vec!["+447253012346".into()],
            bearer: Some(Bearer {
                connected: true,
                iface: "wwu1u4i4".into(),
                apn: "wap.vodafone.co.uk".into(),
                ipv4: "10.38.112.9/30".into(),
                ipv6: "2a01:4c8:1a3:9f02:5c3e:21ff:fe47:9a10/64".into(),
                ..Bearer::default()
            }),
            ..rm520()
        }
    }

    fn texts(v: &MainView, item: usize) -> Vec<&str> {
        v.runs
            .iter()
            .filter(|r| r.item == item && !r.text.is_empty())
            .map(|r| r.text.as_str())
            .collect()
    }

    #[test]
    fn the_main_screen_reads_top_to_bottom() {
        let rates = Rates { down: Some(13_400.0), up: Some(1_400_000.0) };
        let v = main_view(Some(&connected()), true, false, true, Some(Card::Physical), rates);
        let what: Vec<What> = v.items.iter().map(|i| i.what).collect();
        assert_eq!(what, [What::Radio, What::Sim, What::Signal, What::Network]);
        assert_eq!(texts(&v, 0), ["5G Modem", "ON", "Quectel RM520N-GL"]);
        assert_eq!(texts(&v, 1), ["SIM Card", "Physical >"]);
        assert_eq!(
            texts(&v, 2),
            [
                "10%",
                "5G",
                "RSRP -120 dBm (weak)",
                "SNR -5.8 dB (poor)",
                "vodafone UK",
                "+447253012346"
            ]
        );
        let net = texts(&v, 3);
        assert_eq!(net[..3], ["Down 13 KB/s", "Up 1.4 MB/s", "IPv4 10.38.112.9"]);
        // Too long for the room beside the speeds, so cut.
        assert!(net[3].starts_with("IPv6 2a01:4c8:") && net[3].ends_with(".."), "{}", net[3]);
        assert_eq!(net[4], "APN wap.vodafone.co.uk");
        // 10% is the first of six bars.
        assert_eq!(v.bars.map(|b| b.lit), Some(1));
    }

    /// Everything clears the soft keys, and on every row the left text stops short
    /// of the right text.
    #[test]
    fn the_main_screen_fits_the_panel() {
        let v = main_view(
            Some(&connected()),
            true,
            false,
            true,
            Some(Card::Esim),
            Rates { down: Some(9e6), up: Some(9e6) },
        );
        let soft_keys = flipper_gfx::theme::PANEL_H as i32 - 14;
        let last = v.items.last().expect("items");
        assert!(last.y + last.h <= soft_keys, "the last item ends at {}", last.y + last.h);
        for r in v.runs.iter().filter(|r| !r.right) {
            let end = r.x + width(&r.text);
            for o in v.runs.iter().filter(|o| o.right && o.y == r.y) {
                assert!(end < o.x - width(&o.text), "{:?} runs into {:?}", r.text, o.text);
            }
            assert!(end <= PANEL_W as i32 - metric::MARGIN_H, "{:?} is too wide", r.text);
        }
        let bars = v.bars.expect("bars");
        let label = v.runs.iter().find(|r| r.text == "5G").expect("the network");
        assert!(label.x < bars.x, "the network label overlaps the bars");
    }

    #[test]
    fn a_blocked_modem_keeps_its_switch_and_sim_only() {
        let v =
            main_view(Some(&connected()), true, true, true, Some(Card::Physical), Rates::default());
        assert_eq!(v.items.len(), 2);
        assert_eq!(texts(&v, 0)[1], "OFF");
    }

    #[test]
    fn a_missing_modem_is_restarting_once_it_has_been_seen() {
        assert_eq!(
            main_view(None, true, false, false, Some(Card::Physical), Rates::default()).message,
            "No modem found"
        );
        assert_eq!(
            main_view(None, true, false, true, Some(Card::Physical), Rates::default()).message,
            "Restarting modem"
        );
    }

    #[test]
    fn no_data_connection_says_so() {
        let v =
            main_view(Some(&rm520()), true, false, true, Some(Card::Physical), Rates::default());
        assert_eq!(texts(&v, 3), ["Not connected"]);
    }

    #[test]
    fn signal_words_have_three_steps() {
        assert_eq!(
            [-80.0, -90.0, -100.0, -105.0, -117.0].map(rsrp_word),
            ["excellent", "excellent", "good", "good", "weak"]
        );
        assert_eq!(
            [25.0, 20.0, 12.0, 10.0, 2.4].map(snr_word),
            ["excellent", "excellent", "good", "good", "poor"]
        );
    }

    #[test]
    fn totals_read_in_their_own_unit() {
        assert_eq!(
            [980, 27_060, 450_000, 14_200_000, 3_100_000_000].map(size),
            ["980 B", "27.1 KB", "450 KB", "14.2 MB", "3.1 GB"]
        );
    }

    #[test]
    fn speeds_read_in_their_own_unit() {
        assert_eq!(
            [980.0, 13_400.0, 1_400_000.0, 87_000_000.0].map(rate),
            ["980 B/s", "13 KB/s", "1.4 MB/s", "87 MB/s"]
        );
    }

    #[test]
    fn the_signal_page_names_the_serving_cell() {
        let mut m = connected();
        m.cells[0].pci = Some(332);
        let lines = page(Page::Signal, Some(&m), Some(Card::Physical), Rates::default());
        assert!(lines.contains(&pair("Band", "B1 2100 MHz")), "{lines:?}");
        assert!(lines.contains(&pair("PCI", "332")), "{lines:?}");
        assert!(lines.contains(&Line::Head("Neighbour cells".into())));
    }

    /// On the M.2 slot the SIM page opens on the switch; off it there is none.
    #[test]
    fn the_sim_page_leads_with_the_switch() {
        let on_m2 = page(Page::Sim, Some(&connected()), Some(Card::Physical), Rates::default());
        assert_eq!(on_m2[0], Line::Action("Switch to eSIM".into()));
        let on_esim = page(Page::Sim, Some(&connected()), Some(Card::Esim), Rates::default());
        assert_eq!(on_esim[0], Line::Action("Switch to physical SIM".into()));
        let usb = page(Page::Sim, Some(&connected()), None, Rates::default());
        assert!(!usb.iter().any(|l| matches!(l, Line::Action(_))));
    }

    /// The RG255C-GL's replies on 2026-12-02, on B3: it has two receive paths, and
    /// the RM520N-GL's connector table is not its.
    #[test]
    fn a_two_path_module_shows_its_two_paths() {
        let mut m = connected();
        m.model = "RG255C-GL".into();
        m.cells =
            vec![Cell { rat: Rat::Lte, serving: true, channel: Some(1300), ..Cell::default() }];
        m.antennas = antennas("+QRSRP: -100,-120,LTE", "+QRSRQ: -13,-17,LTE", "+QSINR: 1,-3,LTE");
        let lines = page(Page::Signal, Some(&m), Some(Card::Physical), Rates::default());
        let ants: Vec<&Line> =
            lines.iter().skip_while(|l| **l != Line::Head("Antennas".into())).collect();
        assert_eq!(
            ants[1..],
            [
                &pair("4G B3", "RSRP / RSRQ / SINR"),
                &pair("PRX", "-100 / -13 / 1"),
                &pair("DRX", "-120 / -17 / -3"),
            ]
        );
    }

    /// By connector, in the order they sit on the module. On a low band the two
    /// connectors without a path say so, rather than looking like broken antennas.
    #[test]
    fn unused_paths_on_a_low_band_say_so() {
        let mut m = connected();
        m.cells =
            vec![Cell { rat: Rat::Lte, serving: true, channel: Some(6300), ..Cell::default() }];
        m.antennas = antennas(
            "+QRSRP: -114,-115,-32768,-32768,LTE",
            "+QRSRQ: -12,-13,-32768,-32768,LTE",
            "+QSINR: 2,0,-32768,-32768,LTE",
        );
        let lines = page(Page::Signal, Some(&m), Some(Card::Physical), Rates::default());
        let ants: Vec<&Line> =
            lines.iter().skip_while(|l| **l != Line::Head("Antennas".into())).collect();
        assert_eq!(
            ants[1..],
            [
                &pair("4G B20", "RSRP / RSRQ / SINR"),
                &pair("ANT0 PRX", "-114 / -12 / 2"),
                &pair("ANT1", "not used on this band"),
                &pair("ANT2", "not used on this band"),
                &pair("ANT3 DRX", "-115 / -13 / 0"),
            ]
        );
    }

    /// Each band group puts the paths on its own connectors.
    #[test]
    fn paths_map_to_connectors_by_band() {
        let b = |name: &str, mhz| Band { name: name.into(), mhz };
        assert_eq!(connectors(&b("B20", 800)), [Some(0), Some(3), None, None]);
        assert_eq!(connectors(&b("B1", 2100)), [Some(0), Some(3), Some(1), Some(2)]);
        assert_eq!(connectors(&b("n41", 2500)), [Some(0), Some(3), Some(1), Some(2)]);
        assert_eq!(connectors(&b("n78", 3500)), [Some(2), Some(0), Some(1), Some(3)]);
        assert_eq!(connectors(&b("B42", 3500)), [Some(2), Some(0), Some(1), Some(3)]);
    }

    #[test]
    fn every_page_has_something_to_say() {
        for p in [Page::Device, Page::Sim, Page::Signal, Page::Network, Page::Config] {
            assert!(
                !page(p, Some(&connected()), Some(Card::Physical), Rates::default()).is_empty(),
                "{p:?}"
            );
        }
        assert_eq!(
            page(Page::Network, Some(&rm520()), Some(Card::Physical), Rates::default()),
            [Line::Centered("Not connected".into())]
        );
    }
}

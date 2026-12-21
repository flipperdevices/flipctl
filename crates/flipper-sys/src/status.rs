//! Live system status for the status bar.
//!
//! Read straight from sysfs and procfs. The prototype gets these values by
//! polling its Node server's `/api/power`, `/api/wifi` and `/api/ethernet`, which
//! shell out to `nmcli` and friends; a native flipctl has no reason to spawn a
//! process to learn its own battery level.
//!
//! flipctl reads, and its apps ask it. A hosted app draws a bar of its own, but its
//! `StatusSource` takes the reading flipctl's bar last took, with `GET /status` on
//! flipctl's socket (`ipc`), so the two bars agree and an app reads nothing of the
//! system itself. It reads locally only when no flipctl answers.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What the ethernet indicator should show.
///
/// The prototype distinguishes a real link from the USB gadget so the bar can
/// signal "back-channel only" rather than implying a network.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum Ethernet {
    #[default]
    Down,
    Real,
    Usb,
}

#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Status {
    /// Battery charge 0..=100, or -1 while unknown. The bar shows `--%` for -1,
    /// which is what the prototype does before its first poll answers.
    pub battery: i32,
    pub charging: bool,
    pub wifi_connected: bool,
    /// Signal quality 0..=100.
    pub wifi_quality: i32,
    pub ethernet: Ethernet,
    /// No modem present means the whole signal-bars-and-tech block is hidden,
    /// rather than drawn empty.
    pub modem_available: bool,
    pub access_tech: &'static str,
    pub modem_quality: i32,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            battery: -1,
            charging: false,
            wifi_connected: false,
            wifi_quality: 0,
            ethernet: Ethernet::Down,
            modem_available: false,
            access_tech: "--",
            modem_quality: 0,
        }
    }
}

/// Polls sysfs on an interval and caches the result.
pub struct StatusSource {
    interval: Duration,
    last: Instant,
    current: Status,
    /// Whether `poll` has handed a reading over yet: the first is always handed over.
    reported: bool,
    /// Whether it reads at all, or only ever hands over `current`, as in a test.
    live: bool,
}

/// Set when this process serves the status, which is flipctl once its socket is
/// bound: it reads for itself rather than asking itself.
static SERVING: AtomicBool = AtomicBool::new(false);

/// The reading served to apps, the last this process took.
static SERVED: Mutex<Option<Status>> = Mutex::new(None);

/// This process answers `GET /status`: its readings are kept for it.
pub fn serve() {
    SERVING.store(true, Ordering::Relaxed);
}

/// What `GET /status` answers with, or `None` before the first reading.
pub fn served() -> Option<Status> {
    SERVED.lock().ok().and_then(|held| *held)
}

/// Keep `reading` as what `GET /status` answers with.
pub fn keep(reading: Status) {
    if let Ok(mut held) = SERVED.lock() {
        *held = Some(reading);
    }
}

impl StatusSource {
    /// Read once straight away, so `current` is the real bar for a first frame rather
    /// than an empty one until the caller's timer first fires. Asking flipctl costs a
    /// request; reading locally, a pass over sysfs.
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            // Force a read on the first poll rather than waiting out one interval.
            last: Instant::now() - interval,
            current: take(),
            reported: false,
            live: true,
        }
    }

    /// A source that never reads: `status` once, then nothing.
    pub fn fixed(status: Status) -> Self {
        Self {
            interval: Duration::MAX,
            last: Instant::now(),
            current: status,
            reported: false,
            live: false,
        }
    }

    /// Returns `Some` only when something changed, so a caller can avoid marking
    /// the screen dirty for an unchanged battery reading.
    pub fn poll(&mut self) -> Option<Status> {
        if !self.live {
            return (!std::mem::replace(&mut self.reported, true)).then_some(self.current);
        }
        if self.last.elapsed() < self.interval {
            return None;
        }
        self.last = Instant::now();

        let fresh = take();
        if fresh == self.current && self.reported {
            return None;
        }
        self.current = fresh;
        self.reported = true;
        Some(fresh)
    }

    pub fn current(&self) -> Status {
        self.current
    }
}

/// A reading: flipctl reads, and keeps it for its apps; an app asks flipctl.
fn take() -> Status {
    if SERVING.load(Ordering::Relaxed) {
        let fresh = read_status();
        keep(fresh);
        fresh
    } else {
        from_flipctl().unwrap_or_else(read_status)
    }
}

/// The reading flipctl's bar last took, or `None` when no flipctl answers. A hosted
/// app is told the socket in `FLIPCTL_SOCKET`, since its runtime directory is its
/// own compositor's.
fn from_flipctl() -> Option<Status> {
    let socket = std::env::var_os("FLIPCTL_SOCKET")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::rundir::socket_path);
    ask(&socket)
}

/// `GET /status` on the socket at `path`.
pub fn ask(path: &Path) -> Option<Status> {
    use std::io::{Read, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(path).ok()?;
    let wait = Some(Duration::from_millis(300));
    stream.set_read_timeout(wait).ok()?;
    stream.set_write_timeout(wait).ok()?;
    stream.write_all(b"GET /status HTTP/1.1\r\n\r\n").ok()?;
    let mut said = String::new();
    stream.take(4096).read_to_string(&mut said).ok()?;
    let (head, body) = said.split_once("\r\n\r\n")?;
    head.starts_with("HTTP/1.1 200").then_some(())?;
    Status::from_json(body)
}

impl Status {
    /// The reading as `GET /status` answers it: one flat JSON object.
    pub fn to_json(self) -> String {
        let ethernet = match self.ethernet {
            Ethernet::Down => "down",
            Ethernet::Real => "real",
            Ethernet::Usb => "usb",
        };
        format!(
            "{{\"battery\":{},\"charging\":{},\"wifi_connected\":{},\"wifi_quality\":{},\
             \"ethernet\":\"{ethernet}\",\"modem_available\":{},\"access_tech\":\"{}\",\
             \"modem_quality\":{}}}",
            self.battery,
            self.charging,
            self.wifi_connected,
            self.wifi_quality,
            self.modem_available,
            self.access_tech,
            self.modem_quality,
        )
    }

    /// `to_json`'s object back, or `None` when it is not one. A field it does not
    /// carry keeps its default, so a newer flipctl can add fields.
    fn from_json(body: &str) -> Option<Self> {
        let body = body.trim().strip_prefix('{')?.strip_suffix('}')?;
        let mut s = Status::default();
        for field in body.split(',') {
            let (key, value) = field.split_once(':')?;
            let (key, value) = (key.trim().trim_matches('"'), value.trim());
            let text = value.trim_matches('"');
            match key {
                "battery" => s.battery = value.parse().ok()?,
                "charging" => s.charging = value.parse().ok()?,
                "wifi_connected" => s.wifi_connected = value.parse().ok()?,
                "wifi_quality" => s.wifi_quality = value.parse().ok()?,
                "ethernet" => {
                    s.ethernet = match text {
                        "real" => Ethernet::Real,
                        "usb" => Ethernet::Usb,
                        _ => Ethernet::Down,
                    }
                }
                "modem_available" => s.modem_available = value.parse().ok()?,
                // The bar's words, which it draws from a fixed set; one it does not
                // know reads as none.
                "access_tech" => {
                    s.access_tech = ["5G+", "5G", "4G", "LTE", "3G", "2G"]
                        .into_iter()
                        .find(|w| *w == text)
                        .unwrap_or("--")
                }
                "modem_quality" => s.modem_quality = value.parse().ok()?,
                _ => {}
            }
        }
        Some(s)
    }
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_status() -> Status {
    let (battery, charging) = read_battery();
    let (wifi_connected, wifi_quality) = read_wifi();
    let (modem_available, access_tech, modem_quality) = read_modem();
    Status {
        battery,
        charging,
        wifi_connected,
        wifi_quality,
        ethernet: read_ethernet(),
        modem_available,
        access_tech,
        modem_quality,
    }
}

/// Charge level and whether it is charging.
///
/// `status` is the authority on charging: this device reports `Not charging` when
/// a charger is attached but the pack is full enough to stop, which is not the
/// same as `Charging`.
fn read_battery() -> (i32, bool) {
    let Some(pack) = crate::battery::latest() else {
        return (-1, false);
    };
    let level = pack
        .get("capacity")
        .and_then(|s| s.parse::<i32>().ok())
        .map(|v| v.clamp(0, 100))
        .unwrap_or(-1);
    let charging = matches!(pack.get("status").map(String::as_str), Some("Charging" | "Full"));
    (level, charging)
}

/// A wireless interface counts as connected only with a carrier, not merely up:
/// an associated-but-not-linked radio should not claim a connection.
fn read_wifi() -> (bool, i32) {
    let Ok(entries) = std::fs::read_dir("/sys/class/net") else {
        return (false, 0);
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.join("wireless").is_dir() {
            continue;
        }
        let up = read(dir.join("carrier")).as_deref() == Some("1")
            && read(dir.join("operstate")).as_deref() == Some("up");
        if !up {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        return (true, wifi_quality(&name));
    }
    (false, 0)
}

/// Link quality, from `/proc/net/wireless` where there is one and from the kernel
/// itself where there is not.
///
/// The file is the cheap source and the one to prefer: a read of a few hundred
/// bytes, no socket, and it works for any driver. It comes from the
/// wireless-extensions compat layer, which this board's kernel does not build
/// (`CONFIG_CFG80211_WEXT` is off), so the file is absent and the answer used to
/// be 0 -- which the status bar drew as an empty signal icon on a full-strength
/// link. Turning WEXT on later is a one-line kernel change and this path picks it
/// up with nothing to unpick, since the file is tried first.
///
/// Most drivers report the file's value out of 70, which is what wireless-tools
/// assumes, so it is scaled on that basis. The icon has five buckets, so a driver
/// with a different ceiling shifts the picture by at most one step.
fn wifi_quality(iface: &str) -> i32 {
    let Some(text) = read("/proc/net/wireless") else {
        return crate::nl80211::signal_percent(iface).unwrap_or(0);
    };
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if name.trim() != iface {
            continue;
        }
        if let Some(link) = rest.split_whitespace().nth(1) {
            let link: f32 = link.trim_end_matches('.').parse().unwrap_or(0.0);
            return ((link / 70.0) * 100.0).clamp(0.0, 100.0) as i32;
        }
    }
    // The file exists but says nothing about this interface, which is the same
    // gap as its not being there at all.
    crate::nl80211::signal_percent(iface).unwrap_or(0)
}

/// A real link wins over the USB gadget: if both are up the bar should say there
/// is a network, not just a back channel.
/// What the Ethernet ports are doing now, as the bar shows it.
pub fn ethernet() -> Ethernet {
    read_ethernet()
}

fn read_ethernet() -> Ethernet {
    let mut usb = false;
    // Hardware only, the same test the Ethernet page and the idle screen use: a docker
    // bridge, a VPN tun or a wireguard interface all carry, and none of them is a cable
    // in a socket.
    for name in crate::sysinfo::hardware_ifaces() {
        let dir = std::path::Path::new("/sys/class/net").join(&name);
        // A modem has carrier while it is connected, and is no cable either.
        if dir.join("wireless").is_dir() || crate::sysinfo::is_wwan(&name) {
            continue;
        }
        if read(dir.join("carrier")).as_deref() != Some("1") {
            continue;
        }
        // A gadget rather than a port: this machine is the USB device, so the link
        // goes to whatever it is plugged into. Asked of the interface rather than
        // guessed from its name, which read a PC's USB dongle as a gadget.
        if is_gadget(&name) {
            usb = true;
        } else {
            return Ethernet::Real;
        }
    }
    if usb {
        Ethernet::Usb
    } else {
        Ethernet::Down
    }
}

/// Whether `name` is a USB gadget interface: this machine acting as a USB device.
///
/// The gadget's netdev hangs off the UDC's gadget device, so the resolved
/// `/sys/class/net/<name>/device` path passes through a gadget node. A USB ethernet
/// adapter plugged into a host resolves under a usb device instead, which is why the
/// name is no help: both are called `usb0` about half the time.
fn is_gadget(name: &str) -> bool {
    std::fs::canonicalize(format!("/sys/class/net/{name}/device"))
        .map(|path| path.to_string_lossy().contains("/gadget"))
        .unwrap_or(false)
}

/// The badge: whether there is a modem, what it is connected over, and how strong.
///
/// The first modem in the Network menu's order, so the M.2 slot when it has one. A
/// lock and a clone of what `modem_manager`'s thread last read, so nothing here touches the
/// modem or the bus: ModemManager announces its changes and that thread listens.
/// The strength is the 5G Modem screen's own, from RSRP, so the badge's five bars
/// and the screen's ten agree. A modem switched off, by its switch or by Airplane
/// Mode, has no badge: the next one in that order does, or none.
fn read_modem() -> (bool, &'static str, i32) {
    let modems = crate::modem_manager::modems();
    let ordered = crate::modem_manager::ordered(&modems);
    let blocked = crate::modem_manager::m2_blocked();
    let on =
        ordered.iter().find(|(name, m)| !crate::modem_manager::off(m, blocked && name == "M.2"));
    let Some((_, m)) = on else {
        return (false, "--", 0);
    };
    let tech = crate::modem_manager::Tech::from_bits(m.access_tech)
        .map_or("--", crate::modem_manager::Tech::badge);
    (true, tech, crate::modem_manager::percent(m).map_or(0, i32::from))
}

/// One network interface worth showing on the idle screen, with every address it has.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Link {
    pub name: String,
    pub v4: Vec<String>,
    pub v6: Vec<String>,
}

/// Everything the idle screen shows beyond the status bar.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Idle {
    /// Tenths of a degree C, or None while unknown.
    pub battery_temp: Option<i32>,
    pub cpu_temp: Option<i32>,
    /// Milliwatts. Positive is flowing into the battery.
    pub power_mw: Option<i32>,
    pub hostname: String,
    /// Booted btrfs subvolume with its leading `@` dropped, as the prototype
    /// displays it.
    pub profile: String,
    pub links: Vec<Link>,
}

impl Idle {
    /// Everything at once, for a first paint.
    pub fn read_all() -> Self {
        let mut idle = Self::default();
        idle.read_identity();
        idle.refresh_sensors();
        idle.power_mw = charger_power_mw();
        idle.refresh_links();
        idle
    }

    /// The two temperatures on the idle screen: the pack's, as the gauge last
    /// announced it, and the SoC package's. Power is not here: it is a charger
    /// read, which the loop makes only while the idle screen is up.
    ///
    /// Reports a change only when a value actually moved, so the screen redraws
    /// when a temperature does rather than on the clock.
    pub fn refresh_sensors(&mut self) -> bool {
        let before = (self.battery_temp, self.cpu_temp);
        self.battery_temp = battery_temp();
        self.cpu_temp = cpu_temp();
        before != (self.battery_temp, self.cpu_temp)
    }

    /// Interface addresses, every few seconds: a cable or a DHCP renewal changes
    /// them and the panel showing a stale address is worse than the reading is
    /// expensive. Measured at a few hundred microseconds on the device, which is
    /// under a tenth of a percent of a core at this cadence, and it repaints only
    /// when the set actually differs.
    ///
    /// One /sys/class/net walk, one getifaddrs, one /proc/net/if_inet6 parse and one
    /// rtnetlink link dump for the dummies. The kernel could say all of this over
    /// rtnetlink instead, which `route_watch.rs` already has the socket for.
    pub fn refresh_links(&mut self) -> bool {
        let fresh = links();
        let changed = fresh != self.links;
        self.links = fresh;
        changed
    }

    /// Hostname and booted profile, read once.
    ///
    /// The profile is the subvolume `/` is mounted from, and it cannot change under a
    /// running flipctl: entering another profile restarts userspace even when it does not
    /// restart the kernel, so this process is replaced either way. The hostname can change
    /// in principle, but not without something restarting anyway, and polling either on a
    /// timer is pure waste.
    pub fn read_identity(&mut self) {
        self.hostname = read("/proc/sys/kernel/hostname").unwrap_or_default();
        self.profile = crate::sysinfo::booted_profile();
    }
}

/// Millidegrees to tenths, rounded rather than truncated.
///
/// The prototype formats with `toFixed(1)`, so 60999 millidegrees reads 61.0.
/// Integer division gives 60.9, which is a visible disagreement with the device
/// for a reading that changes constantly.
fn tenths_from_milli(milli: i32) -> i32 {
    let sign = if milli < 0 { -1 } else { 1 };
    sign * ((milli.abs() + 50) / 100)
}

/// Temperature of the thermal zone whose type is `name`, in tenths.
fn zone_temp(name: &str) -> Option<i32> {
    let entries = std::fs::read_dir("/sys/class/thermal").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if read(dir.join("type")).as_deref() != Some(name) {
            continue;
        }
        return Some(tenths_from_milli(read(dir.join("temp"))?.parse().ok()?));
    }
    None
}

/// The pack's temperature, in tenths of a degree, as the gauge last announced it.
/// Not through the thermal zone the gauge registers, as the prototype does: reading
/// that asks the chip.
fn battery_temp() -> Option<i32> {
    crate::battery::num("temp").map(|t| t as i32)
}

/// SoC package temperature, in tenths of a degree.
///
/// `package-thermal` is the one to report: this board also exposes bigcore,
/// littlecore, gpu, npu and ddr zones, plus a `bq28x610-0` zone that duplicates
/// the battery.
fn cpu_temp() -> Option<i32> {
    zone_temp("package-thermal").or_else(|| {
        // Any zone whose type mentions the package, as the prototype falls back
        // to: zone indices move between kernels but the type does not.
        let entries = std::fs::read_dir("/sys/class/thermal").ok()?;
        for entry in entries.flatten() {
            let dir = entry.path();
            if !read(dir.join("type"))?.contains("package") {
                continue;
            }
            return Some(tenths_from_milli(read(dir.join("temp"))?.parse().ok()?));
        }
        None
    })
}

/// Power into or out of the battery, in milliwatts, from the charger's ADCs.
///
/// Not from the gauge, whose numbers arrive only with its uevents, minutes apart.
/// The charger announces nothing about current either, so this is a read: two I2C
/// transactions on the bus the Type-C controller shares. Only the idle screen's
/// own poller makes it, and only while that screen is up.
///
/// `current_now` is the battery current, positive into the pack, which is the
/// prototype's convention. No averaging, unlike the gauge's `power_avg`.
pub fn charger_power_mw() -> Option<i32> {
    let num = |field: &str| read(format!("{CHARGER}/{field}"))?.parse::<i64>().ok();
    // uA * uV = pW; /1_000_000_000 gives mW.
    Some(((num("current_now")? * num("voltage_now")?) / 1_000_000_000) as i32)
}

/// The bq257xx driver's fixed supply name.
const CHARGER: &str = "/sys/class/power_supply/bq257xx-charger";

/// Every interface that has an address, each with all of them.
///
/// Everything but loopback and dummies: a bridge, a VPN tunnel or a container's veth
/// is an address the machine answers on, and this screen exists to show those. The
/// physical ports come first, so the cards a person is looking for lead the list.
///
/// IPv6 comes from `/proc/net/if_inet6`, which is plain text. There is no
/// equivalent for IPv4, so that side uses `getifaddrs`; the alternative was
/// shelling out to `ip`, which a UI process has no business doing.
fn links() -> Vec<Link> {
    let mut v4 = crate::sysinfo::ipv4_by_interface();
    let mut v6 = crate::sysinfo::ipv6_by_interface();
    let dummies = dummies();
    let Ok(entries) = std::fs::read_dir("/sys/class/net") else {
        return Vec::new();
    };
    let mut names: Vec<(bool, String)> = entries
        .flatten()
        .filter(|e| read(e.path().join("type")).as_deref() != Some(ARPHRD_LOOPBACK))
        .map(|e| (!e.path().join("device").exists(), e.file_name().to_string_lossy().to_string()))
        .filter(|(_, name)| !dummies.contains(name))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|(_, name)| {
            let link_v4 = v4.remove(&name).unwrap_or_default();
            let link_v6 = v6.remove(&name).unwrap_or_default();
            if link_v4.is_empty() && link_v6.is_empty() {
                return None;
            }
            // Labelled from the port's own name, by the same function the Ethernet
            // page uses, so the two screens agree about which port is which: end0 is
            // ETH0 on both and the gadget is USB ETH on both.
            //
            // Wireless is the exception, because its name carries nothing a person can
            // use: wlxb06b11673af2 is one card, and what matters is that it is the wifi.
            // A modem's is the same, wwu1u4i3 being where udev found it.
            let dir = Path::new("/sys/class/net").join(&name);
            let label = if dir.join("wireless").is_dir() {
                "WIFI".to_string()
            } else if crate::sysinfo::is_wwan(&name) {
                "WWAN".to_string()
            } else {
                crate::sysinfo::iface_display_name(&name)
            };
            Some(Link { name: label, v4: link_v4, v6: link_v6 })
        })
        .collect()
}

/// `/sys/class/net/<if>/type` for loopback, `ARPHRD_LOOPBACK`.
const ARPHRD_LOOPBACK: &str = "772";

/// The interfaces whose link kind is `dummy`.
///
/// sysfs has no word for what kind of virtual interface something is, so this asks
/// rtnetlink for every link and reads `IFLA_LINKINFO`. One dump, answered at once;
/// the timeout is only there so a kernel that never answers cannot hold the render
/// loop this runs on.
fn dummies() -> std::collections::HashSet<String> {
    use crate::netlink::{self, each_attr, each_message, Socket, NLM_F_DUMP};
    const RTM_NEWLINK: u16 = 16;
    const RTM_GETLINK: u16 = 18;
    const IFINFOMSG: usize = 16;
    const IFLA_IFNAME: u16 = 3;
    const IFLA_LINKINFO: u16 = 18;
    const IFLA_INFO_KIND: u16 = 1;

    let mut out = std::collections::HashSet::new();
    let Ok(socket) = Socket::open(netlink::ROUTE) else { return out };
    if socket.set_timeout(Duration::from_millis(100)).is_err()
        || socket.send(&netlink::message(RTM_GETLINK, NLM_F_DUMP, &[0; IFINFOMSG], &[])).is_err()
    {
        return out;
    }
    let mut buf = vec![0u8; 32 * 1024];
    // A dump can take more than one read, and `each_message` stops at DONE without
    // saying so, so the end is looked for here.
    while let Ok(got @ 1..) = socket.recv(&mut buf) {
        let mut done = false;
        let ok = each_message(&buf[..got], |kind, body| {
            if kind != RTM_NEWLINK || body.len() < IFINFOMSG {
                return;
            }
            let (mut name, mut dummy) = (None, false);
            each_attr(&body[IFINFOMSG..], |attr, value| match attr {
                IFLA_IFNAME => {
                    name = Some(String::from_utf8_lossy(value).trim_end_matches('\0').to_string())
                }
                IFLA_LINKINFO => each_attr(value, |info, kind| {
                    dummy |= info == IFLA_INFO_KIND
                        && kind.strip_suffix(b"\0").unwrap_or(kind) == b"dummy";
                }),
                _ => {}
            });
            if let Some(name) = name.filter(|_| dummy) {
                out.insert(name);
            }
        });
        let mut at = 0;
        while at + netlink::NLMSG_HDR <= got {
            let len = u32::from_ne_bytes(buf[at..at + 4].try_into().expect("4 bytes")) as usize;
            done |= u16::from_ne_bytes([buf[at + 4], buf[at + 5]]) == netlink::NLMSG_DONE;
            if len < netlink::NLMSG_HDR {
                break;
            }
            at += netlink::align4(len);
        }
        if done || !ok {
            break;
        }
    }
    out
}

#[cfg(test)]
mod served_tests {
    use super::*;

    #[test]
    fn a_fixed_source_hands_its_reading_over_once() {
        let mut source = StatusSource::fixed(sample());
        assert_eq!(source.poll(), Some(sample()));
        assert_eq!(source.poll(), None);
        assert_eq!(source.current(), sample());
    }

    fn sample() -> Status {
        Status {
            battery: 83,
            charging: true,
            wifi_connected: true,
            wifi_quality: 61,
            ethernet: Ethernet::Usb,
            modem_available: true,
            access_tech: "4G",
            modem_quality: 42,
        }
    }

    #[test]
    fn a_reading_survives_the_socket_format() {
        assert_eq!(Status::from_json(&sample().to_json()), Some(sample()));
        assert_eq!(Status::from_json(&Status::default().to_json()), Some(Status::default()));
        // A word the bar does not draw, and a field from a newer flipctl.
        let odd = sample().to_json().replace("\"4G\"", "\"6G\"").replace('}', ",\"x\":1}");
        assert_eq!(Status::from_json(&odd).map(|s| s.access_tech), Some("--"));
        assert_eq!(Status::from_json("not json"), None);
    }
}

//! What the Wi-Fi page reads and writes, all through nmcli.
//!
//! `net` already carries the radio state the status bar and the Network menu need:
//! whether the radio is on, whether it is associated and to what. This is the rest
//! of it, and the reason it is a separate module is that none of it is ambient.
//! Nothing here is read unless the page is open: a scan list, the saved profiles
//! and one profile's settings are three sets of subprocesses, and the prototype
//! starts them in `enter()` and stops them in `exit()`.
//!
//! The same division as `net`: reads happen on a `Watch` thread at the cadence
//! server.js polls at, and writes are one-shot commands a caller runs on a thread
//! of its own because `nmcli device wifi connect` can take twenty-five seconds.

pub use flipper_data::wifi::*;

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::cmd::output;
use crate::watch::Watch;

/// How often the scan list is re-read, from server.js's `wifi-scan` loop.
const SCAN_EVERY: Duration = Duration::from_secs(5);
/// How often a fresh scan is asked for, from its `wifi-rescan` loop. Longer than
/// the read because the driver refuses one that follows too closely, and because
/// it blocks for the two or three seconds the radio spends sweeping.
const RESCAN_EVERY: Duration = Duration::from_secs(20);
/// How often the saved profiles are re-read. wifi.js polls at 10s so a network
/// saved by the connect flow shows up in the list without reopening it.
const SAVED_EVERY: Duration = Duration::from_secs(10);
/// How long an empty list is taken for "still warming up" rather than "nothing in
/// range", when no rescan has managed to finish. server.js's own grace window.
const SCAN_GRACE: Duration = Duration::from_secs(30);

// ── Parsing nmcli's terse output ───────────────────────────────────────────

/// Split a terse line on its unescaped colons.
///
/// nmcli escapes a colon inside a value as `\:` and a backslash as `\\`, so a
/// naive split shreds an SSID that contains either. Values come back unescaped.
fn terse_fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut escaped = false;
    for c in line.chars() {
        if escaped {
            out.last_mut().unwrap().push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == ':' {
            out.push(String::new());
        } else {
            out.last_mut().unwrap().push(c);
        }
    }
    out
}

/// Split a terse line at its last unescaped colon.
///
/// For `NAME:TYPE`, where NAME is the field that can contain a colon and TYPE
/// cannot: walking back from the end is the only way to tell them apart.
fn terse_split_last(line: &str) -> Option<(String, String)> {
    let fields = terse_fields(line);
    if fields.len() < 2 {
        return None;
    }
    let tail = fields.last().unwrap().clone();
    Some((fields[..fields.len() - 1].join(":"), tail))
}

/// `key:value` per line, as `nmcli -t connection show <name>` prints it.
///
/// A Vec rather than a map because order matters: the assigned addresses are
/// `IP4.ADDRESS[1]`, `IP4.ADDRESS[2]` and so on, and they are collected in the
/// order nmcli listed them.
fn field_lines(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            Some((key.to_string(), value.replace("\\:", ":")))
        })
        .collect()
}

fn field(fields: &[(String, String)], key: &str) -> String {
    fields.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default()
}

fn is_yes(value: &str) -> bool {
    value.eq_ignore_ascii_case("yes")
}

/// Every value whose key starts with `prefix`, in output order.
fn addresses(fields: &[(String, String)], prefix: &str) -> Vec<String> {
    fields.iter().filter(|(k, _)| k.starts_with(prefix)).map(|(_, v)| v.clone()).collect()
}

// ── Reads ──────────────────────────────────────────────────────────────────

/// Parse one `nmcli -t -f SSID,SIGNAL,SECURITY device wifi list` dump.
///
/// Hidden networks are dropped, an SSID seen on several BSSIDs is kept once at its
/// strongest, and the list is ordered by signal as the prototype's is.
fn parse_scan(text: &str) -> Vec<Network> {
    let mut nets: Vec<Network> = Vec::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        let fields = terse_fields(line);
        let ssid = fields.first().cloned().unwrap_or_default();
        if ssid.is_empty() {
            continue;
        }
        let signal = fields.get(1).and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(0);
        let security = fields.get(2).cloned().unwrap_or_default();
        match nets.iter_mut().find(|n| n.ssid == ssid) {
            // Same network on a stronger BSSID: promote it, and take that BSSID's
            // security with it, exactly as refreshWifiScan does.
            Some(seen) => {
                if signal > seen.signal {
                    seen.signal = signal;
                    seen.security = security;
                }
            }
            None => nets.push(Network { ssid, signal, security }),
        }
    }
    nets.sort_by_key(|net| std::cmp::Reverse(net.signal));
    nets
}

/// The saved wireless profiles, newest first.
///
/// Two passes, as server.js does: one listing to find the wireless connections,
/// then one `connection show` each for the fields the list needs. Serial rather
/// than parallel, because there are a handful of these and each is a process.
pub fn saved() -> Vec<Saved> {
    let Some(list) = output(&["nmcli", "-t", "-f", "NAME,TYPE", "connection", "show"]) else {
        return Vec::new();
    };
    let mut out: Vec<Saved> = list
        .lines()
        .filter(|l| !l.is_empty())
        .filter_map(terse_split_last)
        .filter(|(_, kind)| kind == "802-11-wireless")
        .map(|(name, _)| name)
        // The profiles this device makes for its own networking, not networks a
        // person joined: the router mode's own APs.
        .filter(|name| !is_internal(name))
        .map(|name| {
            let fields = output(&["nmcli", "-t", "connection", "show", &name])
                .map(|text| field_lines(&text))
                .unwrap_or_default();
            let ssid = field(&fields, "802-11-wireless.ssid");
            Saved {
                ssid: if ssid.is_empty() { name.clone() } else { ssid },
                security: field(&fields, "802-11-wireless-security.key-mgmt"),
                autoconnect: is_yes(&field(&fields, "connection.autoconnect")),
                last_connected: field(&fields, "connection.timestamp").parse().unwrap_or(0),
                name,
            }
        })
        .collect();
    // Most recently used at the top; never-connected profiles sink to the bottom
    // in name order.
    out.sort_by(|a, b| match (a.last_connected, b.last_connected) {
        (0, 0) => a.name.cmp(&b.name),
        (0, _) => std::cmp::Ordering::Greater,
        (_, 0) => std::cmp::Ordering::Less,
        (x, y) => y.cmp(&x),
    });
    out
}

/// Whether a connection is one the firmware made rather than one a person saved.
fn is_internal(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("wifi-router") || lower.starts_with("flipper-")
}

/// One profile's settings, with its passphrase.
///
/// `--show-secrets` is what puts the PSK in the dump; it works because this runs
/// as root. A profile that is not active still answers with its configured method,
/// DNS and gateway, which is what makes the page worth opening on a saved network.
pub fn details(name: &str) -> Details {
    let Some(text) = output(&["nmcli", "--show-secrets", "-t", "connection", "show", name]) else {
        return Details { name: name.to_string(), ..Details::default() };
    };
    let fields = field_lines(&text);
    Details {
        name: name.to_string(),
        autoconnect: is_yes(&field(&fields, "connection.autoconnect")),
        password: field(&fields, "802-11-wireless-security.psk"),
        ipv4: Family {
            method: field(&fields, "ipv4.method"),
            gateway: field(&fields, "ipv4.gateway"),
            dns: field(&fields, "ipv4.dns"),
            addresses: addresses(&fields, "IP4.ADDRESS"),
        },
        ipv6: Family {
            method: field(&fields, "ipv6.method"),
            gateway: field(&fields, "ipv6.gateway"),
            dns: field(&fields, "ipv6.dns"),
            addresses: addresses(&fields, "IP6.ADDRESS"),
        },
        known: true,
    }
}

/// The scan poller, running for as long as it is held.
///
/// Wraps a `Watch` rather than being one because the rescan is on its own clock:
/// the list is read every five seconds and a fresh sweep is asked for every twenty,
/// so the fetch has to remember when it last asked.
pub struct ScanSource {
    watch: Watch<Scan>,
}

impl ScanSource {
    pub fn spawn() -> Self {
        let started = Instant::now();
        // Milliseconds since `started`, or 0 for "never". An atomic rather than a
        // mutex because the fetch closure has to be `Fn`.
        let last_rescan = Arc::new(AtomicU64::new(0));
        let rescanned = Arc::new(AtomicU64::new(0));
        // The last list that arrived. A read that fails is not news that the air
        // went quiet, so the previous list is what the page keeps showing.
        let last = Arc::new(std::sync::Mutex::new(Scan::default()));
        let watch = Watch::spawn("watch-wifi-scan", SCAN_EVERY, Scan::default(), move || {
            let since = started.elapsed().as_millis() as u64;
            let asked = last_rescan.load(Ordering::Relaxed);
            if asked == 0 || since.saturating_sub(asked) >= RESCAN_EVERY.as_millis() as u64 {
                last_rescan.store(since.max(1), Ordering::Relaxed);
                // Blocking, so the first read of the list is of a fresh sweep
                // rather than of whatever was cached from before the page opened.
                // A driver that refuses the request fails here and the cached list
                // is read anyway.
                if output(&["nmcli", "device", "wifi", "rescan"]).is_some() {
                    rescanned.store(1, Ordering::Relaxed);
                }
            }
            let Some(text) =
                output(&["nmcli", "-t", "-f", "SSID,SIGNAL,SECURITY", "device", "wifi", "list"])
            else {
                return last.lock().unwrap().clone();
            };
            let networks = parse_scan(&text);
            // An empty list is the genuine state once a sweep has completed, or
            // once the grace window has passed on a machine where none ever will.
            let ready = !networks.is_empty()
                || rescanned.load(Ordering::Relaxed) == 1
                || started.elapsed() >= SCAN_GRACE;
            let fresh = Scan { ready, networks };
            *last.lock().unwrap() = fresh.clone();
            fresh
        });
        Self { watch }
    }

    pub fn get(&self) -> Scan {
        self.watch.get()
    }

    pub fn take_dirty(&self) -> bool {
        self.watch.take_dirty()
    }
}

/// The saved-profile poller, running for as long as it is held.
///
/// `None` until the first read lands, because an empty list has two meanings: the
/// device has never joined a network, or nobody has looked yet. The modal shows a
/// placeholder for one and a different one for the other.
pub fn saved_watch() -> Watch<Option<Vec<Saved>>> {
    Watch::spawn("watch-wifi-saved", SAVED_EVERY, None, || Some(saved()))
}

// ── Writes ─────────────────────────────────────────────────────────────────

/// Run a command and report what it said if it failed.
///
/// nmcli writes the reason a join failed to stderr ("Secrets were required, but
/// not provided", "No network with SSID 'x' found"), and that sentence is what the
/// screen shows, so it is passed through rather than replaced with our own words.
fn run(args: &[&str]) -> Result<(), String> {
    let out = Command::new(args[0])
        .args(&args[1..])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if stderr.is_empty() { format!("nmcli exited {}", out.status) } else { stderr })
}

/// How long a join may take, as nmcli's `--wait` in seconds. Association and DHCP
/// finish well inside it; a wrong password is caught sooner, by `refused`.
const JOIN_WAIT: &str = "30";

/// How often a join looks at the radio. NetworkManager passes through need-auth for
/// a moment at the start of every join, and stays there after a refused handshake,
/// waiting for a new password nobody is there to give: two looks in a row tell the two
/// apart.
const AUTH_POLL: Duration = Duration::from_millis(500);

/// Run an nmcli join, `args` after `nmcli --wait`, with a wrong password reported
/// in words a person can act on as soon as the network refuses it.
fn join(args: &[&str]) -> Result<(), String> {
    let mut child = Command::new("nmcli")
        .args(["--wait", JOIN_WAIT])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut waiting = false;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if status.success() {
                return Ok(());
            }
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            let stderr = stderr.trim();
            return Err(if stderr.is_empty() {
                format!("nmcli exited {status}")
            } else {
                join_error(stderr)
            });
        }
        std::thread::sleep(AUTH_POLL);
        let now = output(&["nmcli", "-t", "-f", "GENERAL.TYPE,GENERAL.STATE", "device", "show"])
            .is_some_and(|text| refused(&text));
        if waiting && now {
            let _ = child.kill();
            let _ = child.wait();
            return Err(WRONG_PASSWORD.to_string());
        }
        waiting = now;
    }
}

const WRONG_PASSWORD: &str = "Wrong password";

/// Whether a Wi-Fi device is waiting for a password, in `nmcli -t -f
/// GENERAL.TYPE,GENERAL.STATE device show`: state 60, need-auth, by number, which
/// unlike the words after it is not translated.
fn refused(text: &str) -> bool {
    let mut wifi = false;
    text.lines().any(|line| {
        if let Some(kind) = line.strip_prefix("GENERAL.TYPE:") {
            wifi = kind == "wifi";
        }
        wifi && line.strip_prefix("GENERAL.STATE:").is_some_and(|s| s.starts_with("60 "))
    })
}

/// What a failed join says. A refused passphrase reaches nmcli as NetworkManager
/// asking for new secrets: "password for '802-11-wireless-security.psk' not given"
/// from its own agent, or "Secrets were required, but not provided".
fn join_error(stderr: &str) -> String {
    if stderr.contains("802-11-wireless-security.psk") || stderr.contains("Secrets were required") {
        WRONG_PASSWORD.to_string()
    } else {
        stderr.to_string()
    }
}

/// Join a network, creating a profile for it if there is none.
///
/// An empty password joins an open network, and also reuses a saved profile's own
/// passphrase: `nmcli device wifi connect` takes the stored secret when it is not
/// given one, which is what lets the visible-networks list connect to a network it
/// already knows without asking again.
///
/// A new password for a saved profile goes into that profile, which is then
/// brought up. `device wifi connect` with a password would rewrite it instead, and
/// nmcli before 1.58 drops its key-mgmt doing so (NetworkManager MR 2323).
///
/// A join that fails leaves the saved profiles as they were: a profile it created
/// is deleted, and a saved one gets its old password back.
pub fn connect(ssid: &str, password: &str) -> Result<(), String> {
    if password.is_empty() {
        return join_new(&["device", "wifi", "connect", ssid]);
    }
    match saved_match(&saved(), ssid) {
        Some(name) => {
            let old = details(&name).password;
            set_psk(&name, password)?;
            join(&["connection", "up", &name]).inspect_err(|_| {
                let _ = run(&["nmcli", "connection", "down", &name]);
                if !old.is_empty() {
                    let _ = set_psk(&name, &old);
                }
            })
        }
        None => join_new(&["device", "wifi", "connect", ssid, "password", password]),
    }
}

fn set_psk(name: &str, psk: &str) -> Result<(), String> {
    run(&["nmcli", "connection", "modify", name, "802-11-wireless-security.psk", psk])
}

/// A join that may create a profile, which is deleted again if the join fails.
fn join_new(args: &[&str]) -> Result<(), String> {
    let before = uuids();
    join(args).inspect_err(|_| {
        for uuid in uuids().iter().filter(|u| !before.contains(u)) {
            let _ = run(&["nmcli", "connection", "delete", "uuid", uuid]);
        }
    })
}

/// Every profile's UUID, which unlike its name nothing else can share.
fn uuids() -> Vec<String> {
    output(&["nmcli", "-t", "-f", "UUID", "connection", "show"])
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// Drop the link but keep the profile.
pub fn disconnect(name: &str) -> Result<(), String> {
    run(&["nmcli", "connection", "down", name])
}

/// Delete the profile.
pub fn forget(name: &str) -> Result<(), String> {
    run(&["nmcli", "connection", "delete", name])
}

/// Whether this profile comes up on its own.
///
/// Detached and unwaited, like the radio toggles in `net`: the row it belongs to
/// flips optimistically and must not wait on a process. A refusal here is a
/// profile that has gone, which the next read of it reports anyway.
pub fn set_autoconnect(name: &str, on: bool) {
    crate::system::spawn_detached(&[
        "nmcli",
        "connection",
        "modify",
        name,
        "connection.autoconnect",
        if on { "yes" } else { "no" },
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_wifi_device_waiting_for_a_password_is_refused() {
        let waiting = "GENERAL.TYPE:ethernet\nGENERAL.STATE:100 (connected)\n\n\
                       GENERAL.TYPE:wifi\nGENERAL.STATE:60 (need-auth)\n";
        assert!(refused(waiting));
        let joining = "GENERAL.TYPE:wifi\nGENERAL.STATE:50 (configuring)\n";
        assert!(!refused(joining));
        let other = "GENERAL.TYPE:gsm\nGENERAL.STATE:60 (need-auth)\n\
                     GENERAL.TYPE:wifi\nGENERAL.STATE:30 (disconnected)\n";
        assert!(!refused(other));
    }

    #[test]
    fn a_refused_passphrase_reads_as_a_wrong_password() {
        let agent = "Warning: password for '802-11-wireless-security.psk' not given in \
                     'passwd-file' and nmcli cannot ask without '--ask' option.\n\
                     Error: Timeout 30 sec expired.";
        assert_eq!(join_error(agent), "Wrong password");
        let secrets =
            "Error: Connection activation failed: Secrets were required, but not provided.";
        assert_eq!(join_error(secrets), "Wrong password");
        let gone = "Error: No network with SSID 'x' found.";
        assert_eq!(join_error(gone), gone);
    }

    /// A profile's settings as nmcli reports them for a live connection.
    #[test]
    fn terse_split_keeps_escaped_colons() {
        assert_eq!(terse_fields(r"a\:b:70:WPA2"), ["a:b", "70", "WPA2"]);
        assert_eq!(
            terse_split_last(r"my\:net:802-11-wireless"),
            Some(("my:net".into(), "802-11-wireless".into()))
        );
    }

    #[test]
    fn scan_dedupes_by_ssid_and_sorts_by_signal() {
        let nets = parse_scan("weak:20:WPA2\nhome:40:WPA1 WPA2\nhome:80:WPA2\n:99:\n");
        assert_eq!(nets.len(), 2);
        assert_eq!(nets[0].ssid, "home");
        assert_eq!(nets[0].signal, 80);
        // The stronger BSSID's security wins with it.
        assert_eq!(nets[0].security, "WPA2");
        assert_eq!(nets[1].ssid, "weak");
    }

    #[test]
    fn addresses_come_back_in_order() {
        let fields = field_lines(
            "ipv4.method:auto\nIP4.ADDRESS[1]:10.0.0.2/24\nIP4.ADDRESS[2]:10.0.0.3/24\n",
        );
        assert_eq!(field(&fields, "ipv4.method"), "auto");
        assert_eq!(addresses(&fields, "IP4.ADDRESS"), ["10.0.0.2/24", "10.0.0.3/24"]);
    }

    #[test]
    fn internal_profiles_are_not_saved_networks() {
        assert!(is_internal("wifi-router-5g"));
        assert!(is_internal("flipper-gadget"));
        assert!(!is_internal("Home WiFi"));
    }

    #[test]
    fn a_known_network_is_matched_by_either_of_its_names() {
        let saved = vec![
            Saved { name: "Home".into(), ssid: "Home".into(), ..Saved::default() },
            Saved { name: "office-profile".into(), ssid: "Office WiFi".into(), ..Saved::default() },
        ];
        assert_eq!(saved_match(&saved, "Home").as_deref(), Some("Home"));
        // Matched on the air name, joined by the profile's own: that is what
        // reuses the stored passphrase.
        assert_eq!(saved_match(&saved, "Office WiFi").as_deref(), Some("office-profile"));
        assert_eq!(saved_match(&saved, "Cafe"), None);
    }
}

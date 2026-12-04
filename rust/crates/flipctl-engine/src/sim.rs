//! Simulated radios. Each scenario prints JSON lines like a real tool would,
//! so example apps run in the browser (and on a laptop) without hardware.
//! `flipctl-sim <scenario>` runs one on stdout.

use std::collections::BTreeSet;

use serde_json::json;

/// A small deterministic PRNG (xorshift).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    /// Uniform in [a, b).
    pub fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (self.next() % 10_000) as f64 / 10_000.0 * (b - a)
    }
    pub fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[(self.next() % xs.len() as u64) as usize]
    }
}

pub const SCENARIOS: &[&str] = &["weather", "wifi", "ble", "ping", "nmap-hosts", "nmap-ports", "fridge", "dns", "rf433"];

/// A running scenario. Call [`Sim::step`] every [`Sim::interval_ms`].
pub struct Sim {
    kind: String,
    args: Vec<String>,
    rng: Rng,
    t: u32,
    state: Vec<f64>,
    /// Names the scenario treats specially (`dns`: blocked domains).
    flags: BTreeSet<String>,
}

impl Sim {
    pub fn new(args: &[String], seed: u64) -> Option<Self> {
        let kind = args.first()?.clone();
        if !SCENARIOS.contains(&kind.as_str()) {
            return None;
        }
        Some(Self { kind, args: args[1..].to_vec(), rng: Rng::new(seed), t: 0, state: vec![], flags: BTreeSet::new() })
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// Turns a flag on or off (for `dns`, whether a domain is blocked).
    pub fn set_flag(&mut self, name: &str, on: bool) {
        if on {
            self.flags.insert(name.to_string());
        } else {
            self.flags.remove(name);
        }
    }

    pub fn interval_ms(&self) -> u32 {
        match self.kind.as_str() {
            "wifi" => 180,
            "ble" => 250,
            "ping" => 500,
            "nmap-hosts" => 350,
            "nmap-ports" => 300,
            "fridge" => 260,
            "dns" => 1100,
            "rf433" => 650,
            _ => 600,
        }
    }

    fn arg(&self, name: &str) -> Option<&str> {
        self.args.iter().position(|a| a == name).and_then(|i| self.args.get(i + 1)).map(|s| s.as_str())
    }

    /// The next lines, or `None` when the scenario is finished.
    pub fn step(&mut self) -> Option<Vec<String>> {
        self.t += 1;
        let freq = self.arg("--freq").unwrap_or("433.92").to_string();
        let host = self.arg("--host").unwrap_or("10.0.0.1").to_string();
        let r = &mut self.rng;
        let line = match self.kind.as_str() {
            "weather" => {
                const ST: [(&str, &str, f64, f64); 3] = [("ws-07", "Garden", 6.4, 64.0), ("ws-12", "Balcony", 5.9, 67.0), ("ws-31", "Shed", 3.1, 80.0)];
                if self.state.is_empty() {
                    self.state = ST.iter().map(|s| s.2).collect();
                }
                let i = (r.next() % 3) as usize;
                self.state[i] += r.range(-0.3, 0.3);
                let (id, name, _, hum) = ST[i];
                json!({"station": id, "name": name, "temp_c": (self.state[i] * 10.0).round() / 10.0,
                       "humidity": (hum + r.range(-2.0, 2.0)).round(), "rssi": -60 - (r.next() % 25) as i64, "freq": freq})
            }
            "wifi" => {
                if self.t > 14 {
                    return None;
                }
                const NETS: [(&str, &str, u8); 7] = [
                    ("HomeMesh", "wpa3", 36),
                    ("HomeMesh-IoT", "wpa2", 6),
                    ("CoffeeBar", "open", 1),
                    ("DIRECT-printer", "wpa2", 11),
                    ("Neighbor5G", "wpa2", 149),
                    ("Library-Guest", "open", 44),
                    ("Flipper-AP", "wpa2", 11),
                ];
                let (ssid, sec, ch) = NETS[(self.t as usize - 1) % NETS.len()];
                json!({"ssid": ssid, "security": sec, "channel": ch, "rssi": -35 - (r.next() % 55) as i64,
                       "bssid": format!("a4:{:02x}:{:02x}:{:02x}:7e:01", r.next() % 256, r.next() % 256, r.next() % 256)})
            }
            "ble" => {
                const DEV: [(&str, &str, &str); 6] = [
                    ("c1:22:9a:10:04:7f", "Pixel Buds", "audio"),
                    ("e4:01:7b:22:91:aa", "Tile", "tracker"),
                    ("d0:5f:aa:31:00:12", "Mi Band 8", "wearable"),
                    ("f2:44:12:9c:3e:01", "Govee H5075", "sensor"),
                    ("c8:90:13:77:aa:5b", "", "unknown"),
                    ("e9:12:6c:43:20:0d", "Keyboard K3", "hid"),
                ];
                let (addr, name, kind) = *r.pick(&DEV);
                json!({"addr": addr, "name": if name.is_empty() { "(unnamed)" } else { name }, "kind": kind, "rssi": -40 - (r.next() % 50) as i64})
            }
            "ping" => {
                if self.t > 30 {
                    return None;
                }
                json!({"seq": self.t, "host": host, "ms": (r.range(8.0, 30.0) * 10.0).round() / 10.0})
            }
            // What examples/apps/nmap.yaml's pipelines print.
            "nmap-hosts" => {
                const HOSTS: [(&str, &str); 6] = [
                    ("192.168.1.1", "router.lan"),
                    ("192.168.1.10", "nas.lan"),
                    ("192.168.1.23", "printer.lan"),
                    ("192.168.1.42", "-"),
                    ("192.168.1.57", "tv.lan"),
                    ("192.168.1.88", "pi.lan"),
                ];
                let (ip, name) = *HOSTS.get(self.t as usize - 1)?;
                json!({"ip": ip, "name": name})
            }
            "nmap-ports" => {
                const PORTS: [(u16, &str); 9] = [(22, "ssh"), (53, "domain"), (80, "http"), (139, "netbios-ssn"), (443, "https"), (445, "microsoft-ds"), (631, "ipp"), (8080, "http-proxy"), (9100, "jetdirect")];
                // A stable, host-dependent subset.
                let h = host.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
                let open: Vec<_> = PORTS.iter().enumerate().filter(|(i, _)| (h >> i) & 1 == 1 || *i == 0).map(|(_, p)| *p).collect();
                let (port, service) = *open.get(self.t as usize - 1)?;
                json!({"port": port, "state": "open", "proto": "tcp", "service": service})
            }
            // What examples/apps/fridge.yaml's pipeline prints: one stat per
            // MQTT message. The door opens now and then; the fridge warms
            // while it is open and the compressor works it back down.
            "fridge" => {
                const STATS: [&str; 10] =
                    ["fridge_c", "freezer_c", "door", "power_w", "compressor", "humidity_pct", "door_opens_today", "ice_maker", "water_filter_pct", "defrost"];
                if self.state.is_empty() {
                    // fridge, freezer, door open (steps left), compressor on, opens today
                    self.state = vec![3.6, -18.4, 0.0, 1.0, 11.0];
                }
                let st = &mut self.state;
                if st[2] > 0.0 {
                    st[2] -= 1.0;
                    st[0] += 0.12;
                } else if r.next().is_multiple_of(90) {
                    st[2] = 14.0;
                    st[4] += 1.0;
                }
                st[3] = if st[0] > 4.0 || st[1] > -17.5 { 1.0 } else if st[0] < 3.2 && st[1] < -18.8 { 0.0 } else { st[3] };
                let cool = if st[3] > 0.0 { -0.025 } else { 0.012 };
                st[0] += cool + r.range(-0.01, 0.01);
                st[1] += cool * 1.5 + r.range(-0.015, 0.015);
                let stat = STATS[(self.t as usize - 1) % STATS.len()];
                let value = match stat {
                    "fridge_c" => format!("{:.1}", st[0]),
                    "freezer_c" => format!("{:.1}", st[1]),
                    "door" => (if st[2] > 0.0 { "open" } else { "closed" }).to_string(),
                    "power_w" => format!("{:.0}", if st[3] > 0.0 { r.range(104.0, 118.0) } else { r.range(3.0, 5.0) }),
                    "compressor" => (if st[3] > 0.0 { "on" } else { "off" }).to_string(),
                    "humidity_pct" => format!("{:.0}", 38.0 + st[2].min(1.0) * 9.0 + r.range(0.0, 2.0)),
                    "door_opens_today" => format!("{}", st[4]),
                    "ice_maker" => "full".to_string(),
                    "water_filter_pct" => "62".to_string(),
                    _ => "idle".to_string(),
                };
                // jq's readable name and unit, as the manifest adds them.
                let (base, unit) = match stat.rsplit_once('_') {
                    Some((b, "c")) => (b, "°C"),
                    Some((b, "w")) => (b, " W"),
                    Some((b, "pct")) => (b, "%"),
                    _ => (stat, ""),
                };
                json!({"stat": stat, "value": value, "name": base.replace('_', " "), "text": format!("{value}{unit}")})
            }
            // What examples/apps/dns-block.yaml's poll prints: every domain
            // the client has looked up, with a running count, once per poll.
            "dns" => {
                const DOMAINS: [(&str, u32); 14] = [
                    ("www.youtube.com", 9),
                    ("i.ytimg.com", 14),
                    ("discord.com", 5),
                    ("gateway.discord.gg", 3),
                    ("www.roblox.com", 6),
                    ("apis.roblox.com", 8),
                    ("www.google.com", 4),
                    ("fonts.gstatic.com", 3),
                    ("store.steampowered.com", 2),
                    ("www.tiktok.com", 7),
                    ("docs.google.com", 2),
                    ("clients4.google.com", 2),
                    ("ads.doubleclick.net", 3),
                    ("www.khanacademy.org", 1),
                ];
                if self.state.is_empty() {
                    self.state = vec![0.0; DOMAINS.len()];
                }
                // Domains show up over the first polls, then keep counting.
                let seen = (2 + self.t as usize * 2).min(DOMAINS.len());
                let mut lines = vec![];
                for (i, (domain, weight)) in DOMAINS.iter().enumerate().take(seen) {
                    // Pi-hole answers blocked lookups with nothing, so they
                    // are not counted as connections.
                    let blocked = self.flags.contains(*domain);
                    if !blocked {
                        self.state[i] += (r.next() % (*weight as u64 + 1)) as f64;
                    }
                    let count = self.state[i].max(1.0);
                    let seen = if blocked { "blocked".to_string() } else { format!("{count}×") };
                    lines.push(json!({"domain": domain, "count": count, "blocked": blocked, "seen": seen}).to_string());
                }
                return Some(lines);
            }
            // What examples/apps/rf433.yaml's pipeline prints: rtl_433's JSON
            // plus a `key` per transmitter and a one-line `reading`.
            "rf433" => {
                // A car's tire sensors pass by for a while, then leave.
                let car = (40..90).contains(&(self.t % 160));
                let roll = r.next() % 100;
                let (model, id, extra, reading) = match roll {
                    0..=24 => {
                        let t = 4.1 + r.range(-0.2, 0.2);
                        ("Acurite-Tower", 11841, json!({"channel": "A", "temperature_C": (t * 10.0).round() / 10.0, "humidity": 71}), format!("{t:.1}°C 71%"))
                    }
                    25..=42 => {
                        let t = 19.6 + r.range(-0.1, 0.1);
                        ("LaCrosse-TX141THBv2", 52, json!({"temperature_C": (t * 10.0).round() / 10.0, "humidity": 44}), format!("{t:.1}°C 44%"))
                    }
                    43..=55 => {
                        let w = r.range(380.0, 460.0).round();
                        ("Efergy-e2CT", 30217, json!({"power_W": w}), format!("{w}W"))
                    }
                    56..=64 => ("Fineoffset-WH51", 3302, json!({"moisture": 37}), "37% soil".to_string()),
                    65..=72 => {
                        let open = r.next().is_multiple_of(2);
                        let state = if open { "open" } else { "closed" };
                        ("Honeywell-Security", 618003, json!({"state": state, "event": 128}), state.to_string())
                    }
                    73..=76 => ("Byron-BY", 41, json!({"event": "ring"}), "ring".to_string()),
                    77..=99 if car => {
                        let wheel = r.next() % 4;
                        let kpa = 228.0 + wheel as f64 * 3.0 + r.range(-1.0, 1.0);
                        ("Schrader", 0x1A2B30 + wheel as i64, json!({"type": "TPMS", "pressure_kPa": kpa.round(), "temperature_C": 14}), format!("{}kPa 14°C", kpa.round()))
                    }
                    _ => {
                        let t = 2.7 + r.range(-0.1, 0.1);
                        ("Oregon-THGR810", 159, json!({"channel": 2, "temperature_C": (t * 10.0).round() / 10.0, "humidity": 80}), format!("{t:.1}°C 80%"))
                    }
                };
                let rssi = -(r.range(2.0, 22.0) * 10.0).round() / 10.0;
                let mut rec = json!({"key": format!("{model} {id}"), "model": model, "id": id, "rssi": rssi, "reading": reading});
                if let (Some(o), serde_json::Value::Object(x)) = (rec.as_object_mut(), extra) {
                    o.extend(x);
                }
                rec
            }
            _ => return None,
        };
        Some(vec![line.to_string()])
    }
}

//! Simulated radios. Each scenario prints JSON lines like a real tool would,
//! so example apps run in the browser (and on a laptop) without hardware.
//! `flipctl-sim <scenario>` runs one on stdout.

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

pub const SCENARIOS: &[&str] = &["weather", "wifi", "ble", "ping", "nmap-hosts", "nmap-ports"];

/// A running scenario. Call [`Sim::step`] every [`Sim::interval_ms`].
pub struct Sim {
    kind: String,
    args: Vec<String>,
    rng: Rng,
    t: u32,
    state: Vec<f64>,
}

impl Sim {
    pub fn new(args: &[String], seed: u64) -> Option<Self> {
        let kind = args.first()?.clone();
        if !SCENARIOS.contains(&kind.as_str()) {
            return None;
        }
        Some(Self { kind, args: args[1..].to_vec(), rng: Rng::new(seed), t: 0, state: vec![] })
    }

    pub fn interval_ms(&self) -> u32 {
        match self.kind.as_str() {
            "wifi" => 180,
            "ble" => 250,
            "ping" => 500,
            "nmap-hosts" => 350,
            "nmap-ports" => 300,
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
            _ => return None,
        };
        Some(vec![line.to_string()])
    }
}

// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Flipper FZCO

//! Charging policy for the USB-C port: the source voltage the charger loses
//! least at, through PPS where the source offers it and capability sets that
//! cap the fixed supply otherwise.
//!
//! Acts only while the port sinks from a USB PD source. The port goes back to
//! fixed supplies and the capability set it had on detach, `pause()`, drop and
//! system sleep.

pub mod policy;
#[cfg(feature = "logind")]
mod sleep;
pub mod sysfs;

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use policy::{Fixed, Pps, Tuning};
use sysfs::{Offer, Paths, Port, Sensors};

const TICK: Duration = Duration::from_secs(1);
/// Well within the 10s a source waits for the next PPS request.
const KEEPALIVE_MS: u64 = 5000;
/// Before trying PPS again after the source dropped it.
const PPS_RETRY_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Idle,
    Pps {
        mv: i32,
    },
    Fixed {
        mv: i32,
    },
}

#[derive(Default)]
struct Control {
    stop: bool,
    /// Pauses not yet resumed, as more than one user may pause at once.
    pauses: u32,
    /// The port is handed back while paused.
    released: bool,
}

#[derive(Default)]
struct Shared {
    control: Mutex<Control>,
    wake: Condvar,
    /// Whether a policy thread holds the port, so a pause has something to wait for.
    running: bool,
}

/// The policy thread. Lives as long as the program.
pub struct Charging {
    handle: Handle,
    thread: Option<thread::JoinHandle<()>>,
}

impl Charging {
    /// No policy: the port is left alone and a pause has nothing to wait for.
    pub fn inert() -> Self {
        Self { handle: Handle { shared: Arc::new(Shared::default()) }, thread: None }
    }

    pub fn spawn() -> Self {
        let shared = Arc::new(Shared { running: true, ..Shared::default() });
        let s = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("charging".into())
            .spawn(move || run(&s))
            .map_err(|e| flipper_log::logline!("charging       no thread: {e}"))
            .ok();
        let handle = Handle { shared };
        #[cfg(feature = "logind")]
        sleep::follow(handle.clone());
        Self { handle, thread }
    }

    /// For other threads to pause and resume the policy.
    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }
}

#[derive(Clone)]
pub struct Handle {
    shared: Arc<Shared>,
}

impl Handle {
    /// Hand the port back and leave it alone until the matching `resume()`.
    /// False if that took longer than `timeout`, as a PD request may block for
    /// up to 10s: the port is then still the policy's for now.
    pub fn pause(&self, timeout: Duration) -> bool {
        if !self.shared.running {
            return true;
        }
        let mut c = self.shared.control.lock().unwrap();
        c.pauses += 1;
        if c.pauses == 1 {
            c.released = false;
        }
        self.shared.wake.notify_all();
        let (c, _) = self.shared.wake.wait_timeout_while(c, timeout, |c| !c.released).unwrap();
        c.released
    }

    pub fn resume(&self) {
        let mut c = self.shared.control.lock().unwrap();
        c.pauses = c.pauses.saturating_sub(1);
        self.shared.wake.notify_all();
    }
}

impl Drop for Charging {
    fn drop(&mut self) {
        let shared = &self.handle.shared;
        shared.control.lock().unwrap().stop = true;
        shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(shared: &Shared) {
    let mut engine = Engine::new();
    let mut mode = Mode::Idle;
    loop {
        let (paused, released) = {
            let c = shared.control.lock().unwrap();
            let (c, _) = shared.wake.wait_timeout(c, TICK).unwrap();
            if c.stop {
                break;
            }
            (c.pauses > 0, c.released)
        };
        let now = if paused {
            if !released {
                engine.release();
                shared.control.lock().unwrap().released = true;
                shared.wake.notify_all();
            }
            Mode::Idle
        } else {
            engine.tick()
        };
        if now != mode {
            flipper_log::logline!("charging       {now:?}");
            mode = now;
        }
    }
    engine.release();
}

struct Engine {
    paths: Option<Paths>,
    sensors: Option<Sensors>,
    t: Tuning,
    pps: Pps,
    fixed: Fixed,
    start: Instant,
    /// The capability set to return to, taken when a source attaches.
    base: Option<String>,
    pps_written_ms: u64,
    pps_retry_ms: u64,
    /// What the source offered while PPS last held.
    pps_offer: Option<Offer>,
    /// The source refused PPS: fixed supplies until it detaches.
    pps_refused: bool,
    fixed_contract_mv: i32,
    /// A new voltage may allow more current, to request on a later tick.
    current_pending: bool,
    /// Errors already logged, by what failed.
    reported: Vec<String>,
}

impl Engine {
    fn new() -> Self {
        let t = Tuning::default();
        Self {
            paths: None,
            sensors: None,
            t,
            pps: Pps::new(t),
            fixed: Fixed::new(t),
            start: Instant::now(),
            base: None,
            pps_written_ms: 0,
            pps_retry_ms: 0,
            pps_offer: None,
            pps_refused: false,
            fixed_contract_mv: 0,
            current_pending: false,
            reported: Vec::new(),
        }
    }

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn report(&mut self, what: &str, e: impl std::fmt::Display) {
        if !self.reported.iter().any(|r| r == what) {
            flipper_log::logline!("charging       {what}: {e}");
            self.reported.push(what.to_string());
        }
    }

    fn write(&mut self, path: PathBuf, value: &str) -> io::Result<()> {
        let r = crate::system::write_attr(&path, value);
        if let Err(e) = &r {
            self.report(&format!("{}", path.display()), e);
        }
        r
    }

    fn tick(&mut self) -> Mode {
        // Again each time, in case the port was registered anew.
        if let Some(paths) = Paths::find() {
            self.paths = Some(paths);
        }
        let Some(port) = self.paths.as_ref().and_then(Paths::read_port) else {
            return Mode::Idle;
        };
        if !(port.sink && port.pd_partner && port.contract.online >= 1) {
            self.release_port(&port);
            return Mode::Idle;
        }
        if !port.contract.settled(&port.offer) {
            return Mode::Idle;
        }
        if self.sensors.is_none() {
            self.sensors = Sensors::find();
            if self.sensors.is_none() {
                self.report("sensors", "not found");
                return Mode::Idle;
            }
        }
        if self.base.is_none() {
            self.base = Some(base_set(&port));
        }
        let now = self.now_ms();
        let pps = port.offer.pps_max_mv().filter(|_| !self.pps_refused && now >= self.pps_retry_ms);
        match pps {
            Some(max_mv) => self.tick_pps(&port, max_mv, now),
            None => self.tick_fixed(&port, now),
        }
    }

    fn tick_pps(&mut self, port: &Port, max_mv: i32, now: u64) -> Mode {
        let paths = self.paths.clone().unwrap();
        let selected = port.sets.get(port.selected).map(|s| s.name.clone());
        if port.contract.online != 2 {
            if self.pps.requested_mv().is_some() {
                self.pps = Pps::new(self.t);
                // A source that shares its power among ports re-advertises when
                // the share changes, which ends PPS but is no reason to wait.
                if self.pps_offer.take().is_some_and(|o| o != port.offer) {
                    flipper_log::logline!("charging       PPS lost to a new offer, retrying");
                } else {
                    flipper_log::logline!(
                        "charging       PPS lost, retrying in {}s",
                        PPS_RETRY_MS / 1000
                    );
                    self.pps_retry_ms = now + PPS_RETRY_MS;
                }
                return Mode::Fixed { mv: port.contract.mv };
            }
            // PPS starts at the present voltage, which must be inside an APDO.
            if port.contract.mv > max_mv {
                match set_below(port, max_mv) {
                    Some(set) if Some(&set) != selected.as_ref() => {
                        let _ = self.write(paths.select(), &set);
                    }
                    Some(_) => {}
                    None => self.pps_refused = true,
                }
                return Mode::Fixed { mv: port.contract.mv };
            }
            match crate::system::write_attr(&paths.tcpm("online"), "2") {
                Ok(()) => {}
                Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => {}
                Err(e) if e.raw_os_error() == Some(libc::EOPNOTSUPP) => self.pps_refused = true,
                Err(e) => {
                    self.report("PPS on", e);
                    self.pps_retry_ms = now + PPS_RETRY_MS;
                }
            }
            return Mode::Fixed { mv: port.contract.mv };
        }
        // Fixed fallbacks after a lapse should reach the full set.
        if let Some(base) = self.base.clone().filter(|b| Some(b) != selected.as_ref()) {
            let _ = self.write(paths.select(), &base);
        }

        if self.pps.requested_mv().is_none() {
            self.pps.set_requested(port.contract.mv, now);
            self.pps_written_ms = now;
        }
        self.pps_offer = Some(port.offer.clone());
        let sample = self.sensors.as_ref().and_then(|s| s.sample(port.contract.max_ma));
        let step = sample.and_then(|s| self.pps.step(&s, &port.offer.pps, now));
        let keepalive = now.saturating_sub(self.pps_written_ms) >= KEEPALIVE_MS;
        // Any request renews the contract, so a keepalive repeats the voltage alone.
        if let Some(mv) = step.or(keepalive.then(|| self.pps.requested_mv()).flatten()) {
            self.pps_written_ms = now;
            if self.write(paths.tcpm("voltage_now"), &(mv as i64 * 1000).to_string()).is_err() {
                // Refused: carry on from what the contract holds.
                self.pps.set_requested(port.contract.mv, now);
            } else if step.is_some() {
                self.current_pending = true;
            }
        } else if self.current_pending {
            // A tick after the voltage, so that a request right on the heels of
            // the last does not collide with a message the source has to send.
            self.current_pending = false;
            // The most current the APDO now in use allows, which a new voltage may change.
            if port.contract.ma < port.contract.max_ma {
                let ua = port.contract.max_ma as i64 * 1000;
                let _ = self.write(paths.tcpm("current_now"), &ua.to_string());
            }
        }
        Mode::Pps { mv: self.pps.requested_mv().unwrap_or(port.contract.mv) }
    }

    fn tick_fixed(&mut self, port: &Port, now: u64) -> Mode {
        let Some(sample) = self.sensors.as_ref().and_then(|s| s.sample(port.contract.max_ma))
        else {
            return Mode::Fixed { mv: port.contract.mv };
        };
        if port.contract.mv != self.fixed_contract_mv {
            self.fixed_contract_mv = port.contract.mv;
            self.fixed.set_current(port.offer.fixed_at(port.contract.mv));
        }
        if let Some(pdo) = self.fixed.step(&port.offer.fixed, &sample, now) {
            if let Some(set) = set_for(port, pdo.mv, self.base.as_deref()) {
                if port.sets.get(port.selected).map(|s| &s.name) != Some(&set) {
                    flipper_log::logline!("charging       {}V via {set}", pdo.mv as f32 / 1000.0);
                    let paths = self.paths.clone().unwrap();
                    let _ = self.write(paths.select(), &set);
                }
            }
        }
        Mode::Fixed { mv: port.contract.mv }
    }

    /// Back to fixed supplies and the set the port had, if this ever changed them.
    fn release(&mut self) {
        if let Some(port) = self.paths.as_ref().and_then(Paths::read_port) {
            self.release_port(&port);
        }
    }

    fn release_port(&mut self, port: &Port) {
        let Some(paths) = self.paths.clone() else {
            return;
        };
        if port.contract.online == 2 && self.pps.requested_mv().is_some() {
            let _ = self.write(paths.tcpm("online"), "1");
        }
        if let Some(base) = self.base.take() {
            if port.sets.get(port.selected).map(|s| &s.name) != Some(&base) {
                let _ = self.write(paths.select(), &base);
            }
        }
        self.pps = Pps::new(self.t);
        self.fixed = Fixed::new(self.t);
        self.pps_refused = false;
        self.pps_retry_ms = 0;
        self.pps_offer = None;
        self.fixed_contract_mv = 0;
        self.current_pending = false;
        // Whatever failed may fail again with the next source.
        self.reported.clear();
    }
}

fn full_mv(port: &Port) -> i32 {
    port.sets.iter().map(|s| s.sink_max_mv).max().unwrap_or(0)
}

/// The selected set, or the first full one if a charging set is selected.
fn base_set(port: &Port) -> String {
    let full = full_mv(port);
    match port.sets.get(port.selected) {
        Some(s) if s.sink_max_mv >= full => s.name.clone(),
        _ => port
            .sets
            .iter()
            .find(|s| s.sink_max_mv >= full)
            .map_or_else(String::new, |s| s.name.clone()),
    }
}

/// The charging set with the highest cap at or below `mv`.
fn set_below(port: &Port, mv: i32) -> Option<String> {
    let full = full_mv(port);
    port.sets
        .iter()
        .filter(|s| s.sink_max_mv < full && s.sink_max_mv <= mv)
        .max_by_key(|s| s.sink_max_mv)
        .map(|s| s.name.clone())
}

/// The set that caps the source at `mv`: the tightest cap at or above it,
/// else the base set.
fn set_for(port: &Port, mv: i32, base: Option<&str>) -> Option<String> {
    let full = full_mv(port);
    port.sets
        .iter()
        .filter(|s| s.sink_max_mv < full && s.sink_max_mv >= mv)
        .min_by_key(|s| s.sink_max_mv)
        .map(|s| s.name.clone())
        .or_else(|| base.map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::sysfs::{Contract, Offer, Set};
    use super::*;

    #[test]
    fn an_inert_policy_pauses_at_once() {
        let charging = Charging::inert();
        let t = Instant::now();
        assert!(charging.handle().pause(Duration::from_secs(5)));
        assert!(t.elapsed() < Duration::from_secs(1));
        charging.handle().resume();
    }

    fn port(selected: usize) -> Port {
        let set = |name: &str, mv| Set { name: name.into(), sink_max_mv: mv };
        Port {
            sink: true,
            pd_partner: true,
            sets: vec![
                set("pd0", 24000),
                set("pd1", 24000),
                set("pd2", 24000),
                set("pd3", 15000),
                set("pd4", 12000),
                set("pd5", 9000),
            ],
            selected,
            contract: Contract::default(),
            offer: Offer::default(),
        }
    }

    #[test]
    fn the_base_is_a_full_set() {
        assert_eq!(base_set(&port(2)), "pd2");
        assert_eq!(base_set(&port(4)), "pd0");
    }

    #[test]
    fn a_supply_takes_the_tightest_cap_above_it() {
        let p = port(1);
        let set = |mv| set_for(&p, mv, Some("pd1")).unwrap();
        assert_eq!(set(9000), "pd5");
        assert_eq!(set(12000), "pd4");
        assert_eq!(set(15000), "pd3");
        assert_eq!(set(20000), "pd1");
        assert_eq!(set(5000), "pd5");
    }

    #[test]
    fn pps_starts_from_a_supply_inside_the_apdo() {
        let p = port(0);
        let below = |mv| set_below(&p, mv);
        assert_eq!(below(11000).as_deref(), Some("pd5"));
        assert_eq!(below(16000).as_deref(), Some("pd3"));
        assert_eq!(below(5900), None);
    }
}

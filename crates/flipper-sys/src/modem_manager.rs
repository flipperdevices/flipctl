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

pub use flipper_data::modem_manager::*;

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
        crate::job::detach("mm-reset", move || {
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

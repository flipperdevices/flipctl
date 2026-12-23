//! The 5G Modem app's main page.

use super::*;

/// The 5G Modem app: which modem, by the port it is in, which of its pages is
/// showing and where the cursor is on the main one.
///
/// By port rather than by ModemManager's object: a modem that resets or switches
/// SIM comes back as a new object in the same port, and the screen stays on it.
///
/// The main page draws on its own screen, `ModemBody`; the pages it opens are
/// lines on the detail screen, so they scroll and wrap like every other one.
pub struct ModemScreen {
    /// The port name, or empty when there was no modem to open: then the screen
    /// shows the first modem that turns up.
    key: String,
    pub page: crate::modem::Page,
    /// The item the cursor is on, on the main page.
    pub selected: usize,
    /// This screen's modem, newest reading.
    modem: Option<Modem>,
    /// Whether the M.2 slot's radio is blocked.
    blocked: bool,
    /// Whether the modem has been on this screen, which makes its absence a
    /// restart rather than no modem at all.
    seen: bool,
    /// The SIM selector, read for a modem behind it.
    pub(super) card: Option<Card>,
    speed: Speed,
    /// A SIM switch whose restart has not run its course: when it was asked for,
    /// and whether the modem has left the bus since.
    switching: std::cell::Cell<Option<(std::time::Instant, bool)>>,
    /// The sysfs device of the modem last shown, for restarting one ModemManager
    /// has lost: switched to a card that is not there, it has no object.
    last_physdev: String,
}

/// How long a SIM switch may hold the next one off, for a reset that never takes
/// the modem off the bus. The RG255C-GL is back in about a minute.
const SWITCH_HOLD: Duration = Duration::from_secs(120);

/// The data connection's speed, from its interface's byte counters a second
/// apart. sysfs rather than MM's bearer stats, which MM refreshes on a slower
/// schedule of its own.
#[derive(Default)]
struct Speed {
    last: Option<(std::time::Instant, u64, u64)>,
    rates: crate::modem::Rates,
}

impl ModemScreen {
    pub(super) fn new(key: String) -> Self {
        ModemScreen {
            key,
            page: crate::modem::Page::Main,
            selected: 0,
            modem: None,
            blocked: false,
            seen: false,
            card: None,
            speed: Speed::default(),
            switching: Default::default(),
            last_physdev: String::new(),
        }
    }

    /// Take ModemManager's newest reading of the modems.
    pub(super) fn modems(&mut self, all: Vec<(String, Modem)>, blocked: bool) {
        let found = all
            .into_iter()
            .find(|(name, _)| self.key.is_empty() || *name == self.key)
            .map(|(_, m)| m);
        self.seen |= found.is_some();
        if let Some(m) = &found {
            self.last_physdev.clone_from(&m.physdev);
        }
        // A switch is over once the modem has gone and come back.
        if let Some((at, gone)) = self.switching.get() {
            if found.is_none() {
                self.switching.set(Some((at, true)));
            } else if gone {
                self.switching.set(None);
            }
        }
        self.modem = found;
        self.blocked = blocked;
    }

    /// Take the data interface's counters; whether the speed changed.
    pub(super) fn counters(&mut self, at: Instant, rx: u64, tx: u64) -> bool {
        let mut moved = false;
        if let Some((then, rx0, tx0)) = self.speed.last {
            let secs = at.duration_since(then).as_secs_f64().max(0.001);
            let fresh = crate::modem::Rates {
                down: Some(rx.saturating_sub(rx0) as f64 / secs),
                up: Some(tx.saturating_sub(tx0) as f64 / secs),
            };
            moved = fresh != self.speed.rates;
            self.speed.rates = fresh;
        }
        self.speed.last = Some((at, rx, tx));
        moved
    }

    /// The interface of the modem's data connection, while it has one.
    pub fn data_iface(&self) -> Option<&str> {
        let bearer = self.modem.as_ref()?.bearer.as_ref()?;
        bearer.connected.then_some(bearer.iface.as_str())
    }

    /// A SIM switch has been made and the modem has not restarted yet: the
    /// modem stays on the bus for a while before its reset takes, and a second
    /// switch in that time only sends a reset into the first.
    pub fn switching(&self) -> bool {
        let held = self.switching.get().is_some_and(|(at, _)| at.elapsed() < SWITCH_HOLD);
        if !held {
            self.switching.set(None);
        }
        held
    }

    /// A switch has been made: hold the next one off until the modem is back.
    pub fn switched(&self) {
        self.switching.set(Some((std::time::Instant::now(), false)));
    }

    /// Whether the M.2 slot's radio is blocked.
    pub fn blocked(&self) -> bool {
        self.blocked
    }

    /// The main page, laid out.
    pub fn view(&self) -> crate::modem::MainView {
        let m2 = self.has_switch();
        // From the switch on, not from when the modem's reset takes it off the
        // bus, some fifteen seconds later: the modem shown until then is the one
        // being restarted.
        let m = self.modem.as_ref().filter(|_| !self.switching());
        crate::modem::main_view(m, m2, m2 && self.blocked, self.seen, self.card(), self.speed.rates)
    }

    /// Whether this modem has a radio switch to throw: the M.2 slot's.
    pub fn has_switch(&self) -> bool {
        self.modem.as_ref().map_or(self.key == "M.2", |m| {
            flipper_data::modem_manager::port(&m.physdev).name == "M.2"
        })
    }

    /// Which card the board's SIM selector has the modem on. Only the M.2 slot
    /// is behind it; `None` for any other modem, and on a board without one.
    pub fn card(&self) -> Option<Card> {
        self.card.filter(|_| self.has_switch())
    }

    /// The row the cursor is on, on a page that has one: the SIM page's switch,
    /// its first line. -1 elsewhere.
    pub fn selected_row(&self) -> i32 {
        if self.page == crate::modem::Page::Sim && self.card().is_some() && !self.switching() {
            0
        } else {
            -1
        }
    }

    /// This modem's sysfs device, for asking ModemManager about it by port, or
    /// the last one shown when ModemManager has none: a restart is still owed.
    pub fn physdev(&self) -> Option<String> {
        self.modem
            .as_ref()
            .map(|m| m.physdev.clone())
            .or_else(|| Some(self.last_physdev.clone()).filter(|p| !p.is_empty()))
    }

    /// What each item on the main page is, in order.
    pub fn items(&self) -> Vec<crate::modem::What> {
        self.view().items.iter().map(|i| i.what).collect()
    }

    pub fn buttons(&self) -> [&'static str; 5] {
        use crate::modem::Page;
        if self.page != Page::Main {
            return ["", "", "", "", ""];
        }
        let items = self.items();
        let info = items.get(self.selected).is_some_and(|w| w.has_info());
        // Nothing to configure while there is no modem, or one restarting.
        let config = if items.is_empty() { "" } else { "Config" };
        ["", if info { "Info" } else { "" }, "", config, ""]
    }

    /// The open page's rows, for the detail screen.
    pub(super) fn rows(&self) -> Vec<DetailRow> {
        use crate::modem::Line;
        let mut out = Vec::new();
        let lines =
            crate::modem::page(self.page, self.modem.as_ref(), self.card(), self.speed.rates);
        for line in lines {
            match line {
                Line::Head(t) => out.push(DetailRow { kind: 5, ..row(&t, "") }),
                Line::Pair { label, value } => out.extend(long(&label, &value)),
                Line::Text(t) => out.extend(wrapped(&t)),
                // Dimmed while a switch is still restarting the modem.
                Line::Action(t) => {
                    out.push(DetailRow { kind: 11, dim: self.switching(), ..row(&t, "") })
                }
                // On the middle row of an otherwise empty screen.
                Line::Centered(t) => {
                    let middle = (flipper_gfx::theme::count::DETAIL_VISIBLE_ROWS - 1) / 2;
                    out.extend((0..middle).map(|_| text("")));
                    out.push(DetailRow { kind: 10, ..row("", &t) });
                }
            }
        }
        out
    }
}

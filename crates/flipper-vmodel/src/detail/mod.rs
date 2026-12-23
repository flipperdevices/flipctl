//! The detail screens' view models: what was read for them, their state and
//! their row builders.
//!
//! The shell reads for the open screen, at the cadence its prototype scene uses,
//! and hands each reading to `Page::feed`; a screen asks for its slower reads
//! with `Outcome::Fetch`. The row builders mirror what the scenes draw, in the
//! same order, restyled onto label/value rows.

use std::time::Duration;

use crate::menu::Detail;
use crate::screen::{Ask, Effect, Fetch, Outcome};
use flipper_data::boot;
use flipper_data::component;
use flipper_data::modem_manager::Modem;
use flipper_data::profile_update::{self, Listing, Offer, Profile, Step};
use flipper_data::simsel::Card;
use flipper_data::sysinfo::{self, Battery, Disk, Route, System};
use flipper_data::update::{self, Image};
use flipper_gfx::key::{FlipperKey, KeyEvent};
use flipper_gfx::theme::{count, metric};
use std::time::Instant;

mod ethernet;
mod modem;
mod profile;
mod reinstall;
mod rows;
mod system;
mod wording;

pub use ethernet::*;
pub use modem::*;
pub use profile::*;
pub use reinstall::*;
pub use rows::*;
pub use system::*;
pub use wording::*;

/// The two disks the Disk info screen shows.
///
/// The prototype shows only the SD card. The internal storage is where the system
/// usually lives, so it is the one a person is more likely to be asking about.
#[derive(Clone, Default, PartialEq)]
pub struct Disks {
    pub internal: Disk,
    /// What the internal storage is: UFS, eMMC, or Disk when sysfs names neither.
    pub internal_kind: &'static str,
    pub sd: Disk,
}

/// Whichever screen is open, with what was last read for it.
///
/// One variant per screen rather than one struct with five options: only one
/// screen is ever open.
pub enum Live {
    System(Box<System>),
    Ethernet(Vec<sysinfo::Iface>),
    Routing(Vec<Route>),
    Disk(Disks),
    Battery(Battery),
    Modem(Box<ModemScreen>),
    /// What the update directory offers: a choice, read once rather than watched.
    Update(UpdateScreen),
    /// Like Update: what update-profile offers is read once, and a run reports
    /// as it goes.
    Profile(Box<ProfileScreen>),
    /// The installer's record, written once, at install.
    Revisions(sysinfo::Install),
}

/// What the shell read for the open screen, handed to `Page::feed`.
pub enum Reading {
    System(Box<System>),
    Ethernet(Vec<sysinfo::Iface>),
    Routing(Vec<Route>),
    Disk(Disks),
    Battery(Battery),
    Revisions(sysinfo::Install),
    /// ModemManager's modems by port, in port order, and whether the M.2 slot's
    /// radio is blocked.
    Modems(Vec<(String, Modem)>, bool),
    /// The board's SIM selector, for the modem behind it.
    Card(Option<Card>),
    /// The modem's data interface's byte counters, received and sent, and when.
    Counters(Instant, u64, u64),
    UpdateList(Answer<Vec<Image>>),
    UpdateBuilds(Answer<Vec<Image>>),
    ProfileList(Answer<Listing>),
    /// The update directory's channels; empty when it did not answer.
    ProfileChannels(Vec<component::DirChannel>),
    Part(component::Status),
    /// A report of the run the Update Flipper OS screen started.
    Step(Step),
    /// A report of the image update Reinstall started.
    Progress(update::Progress),
}

/// A read that can fail, with why.
pub type Answer<T> = Result<T, String>;

/// An update-profile run for the shell to start. Its reports come back as
/// `Reading::Step`.
pub enum Run {
    /// Every profile that goes to `offer`, or only `only`, then the parts.
    Update {
        offer: Option<Offer>,
        force: bool,
        only: Option<Profile>,
        parts: Vec<(component::Part, component::Build)>,
    },
    /// The booted profile back to its kept build.
    Rollback,
}

/// PTT taps toward an unlock: how many so far, and when the first of them was.
#[derive(Default)]
struct Taps(std::cell::Cell<(u8, Option<std::time::Instant>)>);

impl Taps {
    /// One tap. True on the FORCE_TAPS-th within FORCE_WINDOW, which starts the
    /// count again.
    fn tap(&self, now: std::time::Instant) -> bool {
        let (n, first) = match self.0.get() {
            (n, Some(first)) if now.duration_since(first) <= FORCE_WINDOW => (n + 1, first),
            _ => (1, now),
        };
        if n < FORCE_TAPS {
            self.0.set((n, Some(first)));
            return false;
        }
        self.0.set((0, None));
        true
    }

    /// Any other key starts the count again.
    fn reset(&self) {
        self.0.set((0, None));
    }
}

/// The channel the screen opens on.
const DEFAULT_CHANNEL: &str = "nightly";

/// PTT taps that unlock a forced update, and the time they must fall within.
const FORCE_TAPS: u8 = 5;
const FORCE_WINDOW: Duration = Duration::from_secs(3);

impl Live {
    /// Which screen this is.
    pub fn detail(&self) -> Detail {
        match self {
            Live::System(_) => Detail::System,
            Live::Ethernet(_) => Detail::Ethernet,
            Live::Routing(_) => Detail::Routing,
            Live::Disk(_) => Detail::Disk,
            Live::Battery(_) => Detail::Battery,
            Live::Modem(_) => Detail::Modem,
            Live::Update(_) => Detail::Update,
            Live::Profile(_) => Detail::Profile,
            Live::Revisions(_) => Detail::Revisions,
        }
    }

    /// The 5G Modem app for the modem in port `key`, on its main page.
    pub fn modem(key: String) -> Self {
        Live::Modem(Box::new(ModemScreen::new(key)))
    }

    /// The row the cursor is on, for a page that has one, or -1.
    pub fn selected_row(&self) -> i32 {
        match self {
            Live::Modem(m) => m.selected_row(),
            _ => -1,
        }
    }

    /// The 5G Modem app when it is on its main page, which draws on a screen of
    /// its own rather than as rows.
    pub fn modem_main(&self) -> Option<&ModemScreen> {
        match self {
            Live::Modem(m) if m.page == crate::modem::Page::Main => Some(m),
            _ => None,
        }
    }

    /// `which`, before anything is read for it.
    pub fn open(which: Detail) -> Self {
        match which {
            Detail::System => Live::System(Box::default()),
            Detail::Ethernet => Live::Ethernet(Vec::new()),
            Detail::Routing => Live::Routing(Vec::new()),
            Detail::Disk => Live::Disk(Disks::default()),
            Detail::Battery => Live::Battery(Battery::default()),
            // Opened from a menu row this is `Live::modem` with that row's
            // modem. Opened by name, the first modem, which an empty key means.
            Detail::Modem => Live::modem(String::new()),
            Detail::Update => Live::Update(UpdateScreen::open()),
            Detail::Profile => Live::Profile(Box::new(ProfileScreen::open())),
            Detail::Revisions => Live::Revisions(sysinfo::Install::default()),
        }
    }

    /// The screen's rows, newest data.
    pub fn rows(&self, applying: &Applying) -> Vec<DetailRow> {
        match self {
            // The Ethernet page draws cards, not rows.
            Live::Ethernet(_) => Vec::new(),
            Live::System(s) => system_rows(s),
            Live::Routing(r) => routing_rows(r),
            Live::Disk(d) => disk_rows(d),
            Live::Battery(b) => battery_rows(b),
            Live::Modem(m) => m.rows(),
            Live::Update(u) => update_rows(u, applying),
            Live::Profile(p) => profile_rows(p),
            Live::Revisions(i) => joined(revisions_sections(i)),
        }
    }

    /// The right column of the screen's table, by row, on the screen that has one.
    pub fn asides(&self) -> Vec<String> {
        match self {
            Live::Revisions(i) => revisions_asides(i),
            _ => Vec::new(),
        }
    }

    /// Soft-key labels, for the page scrolled to `offset`.
    pub fn buttons(&self, applying: &Applying, offset: i32) -> [&'static str; 5] {
        match self {
            Live::Update(u) if *applying == Applying::No && !u.loading() => {
                // The channel is a soft key rather than a second chevron row: a
                // detail screen has no cursor, so two adjustable rows would have
                // no way to say which one left and right are for.
                let update = if u.chosen().is_some() { "Run" } else { "" };
                ["", "Channel", "", "", update]
            }
            // Nothing while it runs: leaving would hide a run that cannot be
            // stopped, and powering off in the middle is what it warns about.
            Live::Profile(p) if p.busy() => ["", "", "", "", ""],
            Live::Profile(p) if p.finished().is_some() => {
                let reboot =
                    if matches!(p.finished(), Some(Step::Done(_))) { "Reboot" } else { "" };
                ["", "", "", "", reboot]
            }
            Live::Profile(p) if !p.loading() => {
                let channel = match (p.forced(), &p.only) {
                    (true, None) => "All",
                    (true, Some(_)) => "Profile",
                    (false, _) if p.updatable() => "Channel",
                    _ => "",
                };
                let rollback = if p.kept().is_some() { "Rollback" } else { "" };
                let update = if p.can_update() { "Update" } else { "" };
                ["", channel, "", rollback, update]
            }
            // A long page, read a section at a time, or taken away whole as a
            // QR code.
            Live::System(s) => {
                let revisions = if s.install.is_empty() { "" } else { "Revisions" };
                ["", revisions, "", "QR", self.next_stop(offset).map_or("", |s| s.1)]
            }
            Live::Revisions(_) => ["", "", "", "QR", self.next_stop(offset).map_or("", |s| s.1)],
            Live::Modem(m) => m.buttons(),
            _ => ["", "", "", "", ""],
        }
    }

    /// The text of the page's QR code, on the page that has one. `commit` is the
    /// one flipctl was built from: in the QR rather than on the page.
    pub fn qr_lines(&self, commit: &str) -> Option<Vec<String>> {
        match self {
            Live::System(s) => Some(system_qr(s, commit)),
            Live::Revisions(i) => Some(revisions_qr(i)),
            _ => None,
        }
    }

    /// Where the next-section key goes from `offset`, on the page that has one.
    pub fn next_stop(&self, offset: i32) -> Option<(i32, &'static str)> {
        let sections = match self {
            Live::System(s) => system_sections(s),
            Live::Revisions(i) => revisions_sections(i),
            _ => return None,
        };
        let sections: Vec<_> =
            sections.into_iter().map(|(name, rows)| (name, rows.len())).collect();
        Some(next_stop(&sections, offset))
    }

    /// Whether the chevron row, if this screen has one, is at either end.
    pub fn chevron_ends(&self) -> (bool, bool) {
        match self {
            Live::Update(u) => (u.at_start(), u.at_end()),
            Live::Profile(p) => (p.at_start(), p.at_end()),
            _ => (false, false),
        }
    }

    /// Move along the versions, if this is the screen that has any.
    pub fn step_version(&mut self, forward: bool) -> bool {
        match self {
            Live::Update(u) => u.step_version(forward),
            Live::Profile(p) if !p.busy() && p.finished().is_none() => p.step_version(forward),
            _ => false,
        }
    }

    /// Next channel, if this is the screen that has one, with the reads it
    /// asks for.
    pub fn step_channel(&mut self) -> Option<Vec<Outcome>> {
        match self {
            Live::Update(u) => u.step_channel(),
            Live::Profile(p) if !p.busy() && p.finished().is_none() => {
                if p.forced() {
                    p.step_only()
                } else {
                    return Some(p.step_channel().map(Outcome::Fetch).into_iter().collect());
                }
            }
            _ => return None,
        }
        Some(Vec::new())
    }
}

/// What a detail screen is drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Rows,
    Ethernet,
    /// The 5G Modem app's main page.
    Modem,
}

/// What an open detail screen shows, when something on it changed.
pub enum DetailView<'a> {
    Ethernet {
        links: Vec<EthLink>,
        selected: i32,
        /// The open card's dump, its height and where it is scrolled to.
        rows: Vec<EthDetailRow>,
        total: f32,
        scroll: f32,
    },
    Modem(&'a ModemScreen),
    Rows {
        rows: Vec<DetailRow>,
        /// The page's QR code text, while the code is showing.
        qr: Option<Option<Vec<String>>>,
        selected: i32,
        asides: Vec<String>,
        offset: i32,
        buttons: [&'static str; 5],
        at_start: bool,
        at_end: bool,
    },
}

/// The detail screen that is open, and where it is scrolled to.
#[derive(Default)]
pub struct Page {
    /// The open detail screen, or None on a menu.
    pub live: Option<Live>,
    pub offset: i32,
    /// Whether the detail page is showing as its QR code.
    pub qr: bool,
    /// System info while Software Revisions is open over it, with where it was
    /// scrolled to. Kept rather than reopened, so it is still read and Back lands
    /// on the same line.
    pub parked: Option<(Live, i32)>,
    /// The Ethernet page's selected card, and its open dump.
    pub eth_selected: i32,
    pub eth_open: bool,
    pub eth_scroll: f32,
    pub eth_content_h: f32,
    /// Set when a key moved the scroll, so the rows are rebuilt on the next frame
    /// even though the poller has nothing new.
    pub dirty: bool,
    pub applying: Applying,
}

impl Page {
    /// Open `live`, at its top; the reads it asks for first.
    pub fn open(&mut self, mut live: Live) -> Vec<Outcome> {
        let first = match &mut live {
            Live::Update(_) => vec![Fetch::UpdateList],
            Live::Profile(p) => p.first_reads(),
            _ => Vec::new(),
        };
        self.live = Some(live);
        self.parked = None;
        self.offset = 0;
        self.qr = false;
        // Build the rows now rather than waiting for a reading: the first can equal
        // what the screen opened with, and then none comes and the previous
        // screen's rows would stay.
        self.dirty = true;
        self.applying = Applying::No;
        first.into_iter().map(Outcome::Fetch).collect()
    }

    /// The screen the shell reads for: System info under Software Revisions.
    pub fn source(&self) -> Option<Detail> {
        self.parked.as_ref().map(|(l, _)| l).or(self.live.as_ref()).map(Live::detail)
    }

    /// The 5G Modem app, on any of its pages.
    pub fn modem(&self) -> Option<&ModemScreen> {
        match &self.live {
            Some(Live::Modem(m)) => Some(m),
            _ => None,
        }
    }

    /// Take what the shell read for the open screen.
    pub fn feed(&mut self, reading: Reading) {
        if let Reading::Progress(p) = reading {
            return self.progress(p);
        }
        // System info under Software Revisions is still read.
        let live = match (&reading, &mut self.parked) {
            (Reading::System(_), Some((l, _))) => l,
            _ => match &mut self.live {
                Some(l) => l,
                None => return,
            },
        };
        let fresh = match (live, reading) {
            (Live::System(s), Reading::System(r)) => {
                *s = r;
                true
            }
            (Live::Ethernet(s), Reading::Ethernet(r)) => {
                *s = r;
                true
            }
            (Live::Routing(s), Reading::Routing(r)) => {
                *s = r;
                true
            }
            (Live::Disk(s), Reading::Disk(r)) => {
                *s = r;
                true
            }
            (Live::Battery(s), Reading::Battery(r)) => {
                *s = r;
                true
            }
            (Live::Revisions(s), Reading::Revisions(r)) => {
                *s = r;
                true
            }
            (Live::Modem(m), Reading::Modems(all, blocked)) => {
                m.modems(all, blocked);
                true
            }
            (Live::Modem(m), Reading::Card(card)) => {
                m.card = card;
                true
            }
            (Live::Modem(m), Reading::Counters(at, rx, tx)) => m.counters(at, rx, tx),
            (Live::Update(u), Reading::UpdateList(r)) => {
                u.cdn = Some(r);
                true
            }
            (Live::Update(u), Reading::UpdateBuilds(r)) if u.builds.is_some() => {
                u.builds = Some(Some(r));
                true
            }
            (Live::Profile(p), r) => p.feed(r),
            _ => false,
        };
        self.dirty |= fresh;
    }

    /// Leave it.
    pub fn close(&mut self) {
        self.live = None;
        self.parked = None;
        self.qr = false;
        self.eth_open = false;
        self.eth_scroll = 0.0;
    }

    /// What the open screen is drawn on.
    pub fn face(&self) -> Option<Face> {
        Some(match self.live.as_ref()? {
            Live::Ethernet(_) => Face::Ethernet,
            l if l.modem_main().is_some() => Face::Modem,
            _ => Face::Rows,
        })
    }

    /// The open screen's crumb, after the menus it was opened from.
    pub fn leaf(&self) -> String {
        match &self.live {
            Some(Live::Modem(m)) if m.page != crate::modem::Page::Main => {
                format!("{} > {}", Detail::Modem.title(), m.page.title())
            }
            Some(Live::Revisions(_)) if self.parked.is_some() => {
                format!("{} > {}", Detail::System.title(), Detail::Revisions.title())
            }
            Some(live) => live.detail().title().into(),
            None => String::new(),
        }
    }

    /// The Ethernet page's keys. `None` on any other page.
    pub fn ethernet_key(&mut self, event: KeyEvent) -> Option<Vec<Outcome>> {
        let Some(Live::Ethernet(ifaces)) = self.live.as_ref() else {
            return None;
        };
        let count = ifaces.len() as i32;
        let mut out = Vec::new();
        // The dump owns every key while it is open, and scrolls a row at a time
        // rather than a pixel: landing between rows would clip the text at both
        // ends of the viewport.
        if self.eth_open {
            let step = metric::ETH_MODAL_LINE_H as f32;
            let max = (self.eth_content_h
                - (metric::ETH_MODAL_H - 2 * metric::ETH_MODAL_PAD_Y) as f32)
                .max(0.0);
            match event.key {
                FlipperKey::Down => self.eth_scroll = (self.eth_scroll + step).min(max),
                FlipperKey::Up => self.eth_scroll = (self.eth_scroll - step).max(0.0),
                FlipperKey::Escape | FlipperKey::Back => {
                    self.eth_open = false;
                    self.eth_scroll = 0.0;
                }
                _ => return Some(out),
            }
            self.dirty = true;
            return Some(out);
        }
        match event.key {
            FlipperKey::Down if count > 0 => {
                self.eth_selected = (self.eth_selected + 1).rem_euclid(count);
                self.dirty = true;
            }
            FlipperKey::Up if count > 0 => {
                self.eth_selected = (self.eth_selected - 1).rem_euclid(count);
                self.dirty = true;
            }
            // Only a connected card opens: a disconnected one has nothing to
            // show, which is also why its chevron is suppressed.
            FlipperKey::Ok | FlipperKey::Run => {
                if ifaces.get(self.eth_selected as usize).is_some_and(|i| i.connected) {
                    self.eth_open = true;
                    self.eth_scroll = 0.0;
                    self.dirty = true;
                }
            }
            FlipperKey::Escape | FlipperKey::Back => {
                out.push(Outcome::FlashSoft(FlipperKey::Escape, 0))
            }
            _ => {}
        }
        Some(out)
    }

    /// A detail screen's keys: the modem's main page, Update's unlock taps, and
    /// the rows of any page. `None` with no screen open.
    pub fn key(&mut self, event: KeyEvent) -> Option<Vec<Outcome>> {
        let mut out = Vec::new();
        // The 5G Modem app's main page: a cursor over its four items, Ok to open
        // or throw the one it is on, and its own soft keys. Its pages are rows on
        // the detail screen and take the keys below like any other.
        if let Some(Live::Modem(m)) = self.live.as_mut().filter(|l| l.modem_main().is_some()) {
            let count = m.items().len();
            let buttons = m.buttons();
            match event.key {
                FlipperKey::Down if count > 0 => {
                    m.selected = (m.selected + 1) % count;
                    self.dirty = true;
                }
                FlipperKey::Up if count > 0 => {
                    m.selected = (m.selected + count - 1) % count;
                    self.dirty = true;
                }
                FlipperKey::Ok if count > 0 => out.push(Outcome::Flash(FlipperKey::Ok)),
                FlipperKey::Escape | FlipperKey::Back => {
                    out.push(Outcome::FlashSoft(FlipperKey::Escape, 0))
                }
                FlipperKey::View if !buttons[1].is_empty() => {
                    out.push(Outcome::FlashSoft(FlipperKey::View, 1))
                }
                FlipperKey::Edit if !buttons[3].is_empty() => {
                    out.push(Outcome::FlashSoft(FlipperKey::Edit, 3))
                }
                _ => {}
            }
            return Some(out);
        }

        // Five PTT taps on Reinstall add the build server's dev builds.
        if let Some(Live::Update(u)) = self.live.as_mut().filter(|_| !self.qr) {
            if event.key != FlipperKey::Ptt {
                u.reset_taps();
            } else if event.down && self.applying == Applying::No && u.ptt(Instant::now()) {
                eprintln!("action         reinstall unlocked for build server builds");
                out.push(Outcome::Fetch(Fetch::UpdateBuilds));
                self.dirty = true;
            }
        }
        self.live.as_ref()?;
        // The code covers the page, so only the key that closes it does anything
        // while it is up.
        if self.qr {
            if matches!(event.key, FlipperKey::Escape | FlipperKey::Back) {
                out.push(Outcome::FlashSoft(FlipperKey::Escape, 0));
            }
            return Some(out);
        }
        if let Some(Live::Profile(p)) = self.live.as_mut() {
            if event.key != FlipperKey::Ptt {
                p.reset_taps();
            } else if event.down {
                let reads = p.ptt(Instant::now());
                if !reads.is_empty() {
                    eprintln!("action         profile update unlocked for --force");
                    out.extend(reads.into_iter().map(Outcome::Fetch));
                    self.dirty = true;
                }
            }
        }
        let open = self.live.as_ref()?;
        let total = open.rows(&self.applying).len() as i32;
        let max = (total - count::DETAIL_VISIBLE_ROWS).max(0);
        let buttons = open.buttons(&self.applying, self.offset);
        match event.key {
            FlipperKey::Down => {
                self.offset = (self.offset + 1).min(max);
                self.dirty = true;
            }
            FlipperKey::Up => {
                self.offset = (self.offset - 1).max(0);
                self.dirty = true;
            }
            // A page's action row, while it is on screen: the SIM switch.
            FlipperKey::Ok if open.selected_row() >= 0 && self.offset <= open.selected_row() => {
                out.push(Outcome::Flash(FlipperKey::Ok))
            }
            FlipperKey::Run | FlipperKey::Ok if !buttons[4].is_empty() => {
                out.push(Outcome::FlashSoft(FlipperKey::Run, 4))
            }
            FlipperKey::Escape | FlipperKey::Back => {
                out.push(Outcome::FlashSoft(FlipperKey::Escape, 0))
            }
            FlipperKey::View if !buttons[1].is_empty() => {
                out.push(Outcome::FlashSoft(FlipperKey::View, 1))
            }
            FlipperKey::Edit if !buttons[3].is_empty() => {
                out.push(Outcome::FlashSoft(FlipperKey::Edit, 3))
            }
            // An adjustable row, acted on here rather than after a flash: nothing
            // is being opened, so the chevron blinks and the value moves at once,
            // as the Wi-Fi page's toggle does. A detail screen has no cursor, so
            // these reach the one row that takes them wherever they are pressed.
            FlipperKey::Left | FlipperKey::Right => {
                let forward = event.key == FlipperKey::Right;
                if self.live.as_mut().is_some_and(|l| l.step_version(forward)) {
                    out.push(Outcome::Chevron(if forward { 2 } else { 1 }));
                    self.dirty = true;
                }
            }
            _ => {}
        }
        Some(out)
    }

    /// A press on the modem's main page, once it has flashed.
    pub fn modem_act(&mut self, key: FlipperKey) -> Vec<Outcome> {
        use crate::modem::{Page, What};
        let Some(Live::Modem(m)) = self.live.as_mut() else {
            return Vec::new();
        };
        let items = m.items();
        let what = items.get(m.selected).copied();
        let next = match (key, what) {
            (FlipperKey::Escape, _) => None,
            (FlipperKey::Ok | FlipperKey::View, Some(What::Sim)) => Some(Page::Sim),
            (FlipperKey::View, Some(What::Radio)) => Some(Page::Device),
            (FlipperKey::Ok, Some(What::Signal)) => Some(Page::Signal),
            (FlipperKey::Ok, Some(What::Network)) => Some(Page::Network),
            // Only with a modem on screen, as buttons() shows it.
            (FlipperKey::Edit, _) if !items.is_empty() => Some(Page::Config),
            // The radio switch: the M.2 slot's rfkill line, where there is one.
            // The screen follows from sysfs on the redraw.
            (FlipperKey::Ok, Some(What::Radio)) if m.has_switch() => {
                self.dirty = true;
                return vec![Outcome::Do(Effect::ModemRadio { block: !m.blocked() })];
            }
            _ => Some(Page::Main),
        };
        match next {
            None => {
                self.close();
                vec![Outcome::Back]
            }
            Some(Page::Main) => Vec::new(),
            Some(page) => {
                m.page = page;
                self.offset = 0;
                self.dirty = true;
                eprintln!("modem          page {}", page.title());
                vec![Outcome::Moved]
            }
        }
    }

    /// A press on a detail or Ethernet page, once it has flashed.
    pub fn act(&mut self, key: FlipperKey) -> Vec<Outcome> {
        let buttons = self.live.as_ref().map(|l| l.buttons(&self.applying, self.offset));
        let button = |slot: usize| buttons.map_or("", |b| b[slot]);
        match (key, &mut self.live) {
            // Not while a profile update runs: it cannot be stopped, and the
            // screen is the only place its progress is shown.
            (FlipperKey::Escape, Some(Live::Profile(p))) if p.busy() => {}
            (FlipperKey::Escape, _) if self.qr => {
                self.qr = false;
                self.dirty = true;
            }
            // The switch, the 5G Modem app's SIM page's first line: asks first,
            // since the modem restarts and is gone for about a minute.
            (FlipperKey::Ok, Some(Live::Modem(m)))
                if m.page == crate::modem::Page::Sim && !m.switching() =>
            {
                if let Some(card) = m.card() {
                    return vec![Outcome::Ask(Ask::SimSwitch { to: card.other().name() })];
                }
            }
            // A page of the 5G Modem app goes back to its main page.
            (FlipperKey::Escape, Some(Live::Modem(m))) if m.page != crate::modem::Page::Main => {
                m.page = crate::modem::Page::Main;
                self.dirty = true;
                return vec![Outcome::Moved];
            }
            (FlipperKey::Escape, _) if self.parked.is_some() => {
                if let Some((system, offset)) = self.parked.take() {
                    self.live = Some(system);
                    self.offset = offset;
                }
                self.dirty = true;
                return vec![Outcome::Moved];
            }
            // Back to the menu that opened this screen.
            (FlipperKey::Escape, _) => {
                self.close();
                return vec![Outcome::Back];
            }
            (FlipperKey::Edit, Some(Live::System(_) | Live::Revisions(_))) => {
                self.qr = true;
                self.dirty = true;
            }
            // Software Revisions, over System info, when there is a record to
            // show: the key is blank otherwise. The record System info already
            // read, rather than asking for it again on this thread.
            (FlipperKey::View, Some(Live::System(s))) if !self.qr && button(1) == "Revisions" => {
                let install = s.install.clone();
                if let Some(system) = self.live.take() {
                    self.parked = Some((system, self.offset));
                }
                self.live = Some(Live::Revisions(install));
                self.offset = 0;
                self.dirty = true;
                return vec![Outcome::Moved];
            }
            (FlipperKey::Run, Some(l @ (Live::System(_) | Live::Revisions(_)))) => {
                if let Some((at, _)) = l.next_stop(self.offset) {
                    self.offset = at;
                    self.dirty = true;
                }
            }
            // Update, or once one has finished, Reboot into it.
            (FlipperKey::Run, Some(Live::Profile(p))) => {
                if matches!(p.finished(), Some(Step::Done(_))) {
                    eprintln!("action         reboot after profile update");
                    return vec![Outcome::Do(Effect::Reboot)];
                } else if p.forced() {
                    if let Some(build) = p.chosen_number() {
                        return vec![Outcome::Ask(Ask::ForceUpdate {
                            build,
                            modified: p.modified(),
                        })];
                    }
                } else {
                    return vec![Outcome::Do(Effect::ProfileUpdate)];
                }
            }
            // Rollback deletes the newer build, so it asks first.
            (FlipperKey::Edit, Some(Live::Profile(p))) if button(3) == "Rollback" => {
                if let Some(kept) = p.kept() {
                    return vec![Outcome::Ask(Ask::Rollback { kept })];
                }
            }
            (FlipperKey::Run, Some(_)) => return vec![Outcome::Do(Effect::ComponentUpdate)],
            // The channel, on the soft key its label sits over.
            (FlipperKey::View, Some(l)) => {
                if let Some(reads) = l.step_channel() {
                    self.dirty = true;
                    return reads;
                }
            }
            _ => {}
        }
        Vec::new()
    }

    /// Start the profile update the page offers, once the shell allows it: the
    /// run for the shell to start.
    pub fn start_profile_update(&mut self) -> Option<Run> {
        let Some(Live::Profile(p)) = self.live.as_mut() else { return None };
        let run = p.start_update()?;
        self.dirty = true;
        Some(run)
    }

    /// Start the rollback the page offers, once asked: the run for the shell to
    /// start.
    pub fn start_rollback(&mut self) -> Option<Run> {
        let Some(Live::Profile(p)) = self.live.as_mut() else { return None };
        let run = p.start_rollback()?;
        self.dirty = true;
        Some(run)
    }

    /// Start the image update the page offers, once the shell allows it: the
    /// image for the shell to fetch and boot, which reports as `Reading::Progress`.
    pub fn start_component_update(&mut self) -> Option<Image> {
        let Some(Live::Update(u)) = self.live.as_ref() else { return None };
        let image = u.chosen()?;
        self.applying = Applying::Fetching(0, 0);
        eprintln!("action         update starting");
        Some(image)
    }

    /// What changed on the open screen since the last frame, if anything.
    pub fn frame(&mut self, commit: &str) -> Option<DetailView<'_>> {
        match self.live.as_ref()? {
            _ if !self.dirty => None,
            Live::Ethernet(ifaces) => {
                self.dirty = false;
                self.eth_selected = self.eth_selected.clamp(0, (ifaces.len() as i32 - 1).max(0));
                // The dump reads the page's own poll, so it stays live while open.
                let (rows, total) = match ifaces.get(self.eth_selected as usize) {
                    Some(iface) if self.eth_open => eth_detail(iface),
                    _ => (Vec::new(), 0.0),
                };
                self.eth_content_h = total;
                Some(DetailView::Ethernet {
                    links: eth_links(ifaces),
                    selected: self.eth_selected,
                    rows,
                    total,
                    scroll: self.eth_scroll,
                })
            }
            l if l.modem_main().is_some() => {
                self.dirty = false;
                self.live.as_ref().and_then(Live::modem_main).map(DetailView::Modem)
            }
            open => {
                self.dirty = false;
                let rows = open.rows(&self.applying);
                let max = (rows.len() as i32 - count::DETAIL_VISIBLE_ROWS).max(0);
                self.offset = self.offset.clamp(0, max);
                let (at_start, at_end) = open.chevron_ends();
                Some(DetailView::Rows {
                    qr: self.qr.then(|| open.qr_lines(commit)),
                    selected: open.selected_row(),
                    asides: open.asides(),
                    offset: self.offset,
                    buttons: if self.qr {
                        ["", "", "", "", ""]
                    } else {
                        open.buttons(&self.applying, self.offset)
                    },
                    rows,
                    at_start,
                    at_end,
                })
            }
        }
    }

    /// An update's progress.
    fn progress(&mut self, p: update::Progress) {
        self.applying = match p {
            update::Progress::Fetching(so_far, total) => Applying::Fetching(so_far, total),
            // On disk. What follows is the kexec, which does not return.
            update::Progress::Ready(path) => {
                eprintln!("action         update fetched to {}", path.display());
                Applying::Booting
            }
            update::Progress::Failed(e) => {
                eprintln!("action         update failed: {e}");
                Applying::Failed(e)
            }
        };
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This board's 8GiB less the 2MiB the firmware keeps, which is still 8 on the
    /// screen.
    #[test]
    fn the_installed_ram_reads_in_whole_gigabytes() {
        assert_eq!(memory_text(700 << 20, 0x1_ffe0_0000), "0.7/8 GB");
    }

    #[test]
    fn a_channel_reads_as_its_label_and_a_branch_as_it_is() {
        assert_eq!(branch_label("nightly"), "Nightly");
        assert_eq!(branch_label("release-candidate"), "Release candidate");
        assert_eq!(branch_label("refs/pull/242/head"), "refs/pull/242/head");
        assert_eq!(branch_label("profile-rename"), "profile-rename");
    }

    #[test]
    fn the_row_says_where_a_part_stands() {
        use component::{Build, Part, State, Status};
        let s = |state| part_value(&Status { part: Part::BootMenu, state });
        let b = Build { version: "20261207-71d7136".into(), ..Default::default() };
        assert_eq!(s(State::Offer(b)), "20261207-71d7136");
        assert_eq!(s(State::Current), "Up to date");
        assert_eq!(s(State::Unknown("x".into())), "-");
        assert_eq!(s(State::Checking), "..");
    }
    use flipper_gfx::font::ROW;
    use flipper_gfx::theme::metric::MARGIN_H;

    fn room() -> i32 {
        i32::from(flipper_gfx::PANEL_W) - 2 * MARGIN_H
    }

    fn width(text: &str) -> i32 {
        i32::from(ROW.text_width(text))
    }

    #[test]
    fn version_steps_stop_at_the_ends() {
        assert_eq!(step_index(0, 0, true), 0);
        assert_eq!(step_index(0, 0, false), 0);
        assert_eq!(step_index(0, 3, true), 0);
        assert_eq!(step_index(2, 3, false), 2);
        assert_eq!(step_index(2, 3, true), 1);
        assert_eq!(step_index(0, 3, false), 1);
    }

    #[test]
    fn a_gauge_stays_in_range() {
        assert_eq!(gauge("Battery", 140).percent, 100);
        assert_eq!(gauge("Battery", -5).percent, 0);
    }

    #[test]
    fn a_short_value_shares_its_row_and_an_empty_one_is_a_dash() {
        let rows = long("Kernel", "");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, "-");
        let rows = long("Kernel", "7.4.0");
        assert_eq!((rows.len(), rows[0].value.as_str()), (1, "7.4.0"));
    }

    #[test]
    fn a_long_value_wraps_under_its_label() {
        let value = "a value with many words that cannot all fit on one row of the panel";
        let rows = long("Description", value);
        assert!(rows.len() > 2);
        assert_eq!((rows[0].label.as_str(), rows[0].value.as_str()), ("Description", ""));
        let lines: Vec<&str> = rows[1..].iter().map(|r| r.label.as_str()).collect();
        assert!(rows[1..].iter().all(|r| r.kind == 3));
        assert!(lines.iter().all(|l| width(l) <= room()), "{lines:?}");
        assert_eq!(lines.join(" "), value);
    }

    #[test]
    fn a_word_wider_than_a_line_is_broken_inside() {
        let hash = "0123456789abcdef".repeat(6);
        let rows = wrapped(&hash);
        assert!(rows.len() > 1);
        assert!(rows.iter().all(|r| width(&r.label) <= room()));
        assert_eq!(rows.iter().map(|r| r.label.as_str()).collect::<String>(), hash);
    }

    #[test]
    fn cut_keeps_what_fits_and_marks_the_rest() {
        assert_eq!(cut("short", 200, ".."), "short");
        let name = cut("a very long name that does not fit", 60, "..");
        assert!(name.ends_with("..") && width(&name) <= 60, "{name}");
        let hash = cut("0123456789abcdef0123", 40, "");
        assert!("0123456789abcdef0123".starts_with(&hash) && width(&hash) <= 40, "{hash}");
    }

    #[test]
    fn cells_break_after_a_separator() {
        let chars = |t: &str| t.chars().count() as i32;
        let lines = cell_lines("feature/long-branch-name", 12, chars);
        assert_eq!(lines, ["feature/", "long-branch-", "name"]);
        let lines = cell_lines("abcdefghijklmnop", 5, chars);
        assert_eq!(lines, ["abcde", "fghij", "klmno", "p"]);
        assert_eq!(cell_lines("fits", 12, chars), ["fits"]);
    }

    #[test]
    fn a_table_row_wraps_its_cell_and_keeps_the_aside_on_top() {
        let one = table_row("kernel", "7.4.0", "abc123");
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].0.kind, 7);
        let many = table_row("kernel", &"feature/".repeat(8), "abc123");
        assert!(many.len() > 1);
        assert_eq!(many[0].0.kind, 6);
        assert!(!many[0].1.is_empty());
        assert!(many[1..].iter().all(|(r, aside)| r.kind == 8 && aside.is_empty()));
    }

    fn press(key: FlipperKey) -> KeyEvent {
        KeyEvent { key, down: true }
    }

    fn system() -> Live {
        Live::System(Box::default())
    }

    fn revisions() -> Page {
        let mut page = Page::default();
        page.open(Live::Revisions(sysinfo::Install::default()));
        page
    }

    #[test]
    fn nothing_open_takes_no_key() {
        let mut page = Page::default();
        assert!(page.key(press(FlipperKey::Down)).is_none());
        assert!(page.ethernet_key(press(FlipperKey::Down)).is_none());
        assert_eq!(page.face(), None);
    }

    #[test]
    fn back_flashes_then_leaves_for_the_menu() {
        let mut page = revisions();
        assert_eq!(page.face(), Some(Face::Rows));
        assert_eq!(
            page.key(press(FlipperKey::Back)),
            Some(vec![Outcome::FlashSoft(FlipperKey::Escape, 0)])
        );
        assert_eq!(page.act(FlipperKey::Escape), vec![Outcome::Back]);
        assert!(page.live.is_none());
    }

    #[test]
    fn the_qr_code_takes_every_key_but_back() {
        let mut page = revisions();
        assert!(page.act(FlipperKey::Edit).is_empty());
        assert!(page.qr);
        let offset = page.offset;
        assert_eq!(page.key(press(FlipperKey::Down)), Some(vec![]));
        assert_eq!(page.offset, offset);
        assert!(page.act(FlipperKey::Escape).is_empty());
        assert!(!page.qr && page.live.is_some());
    }

    #[test]
    fn revisions_go_back_to_system_info_where_it_was() {
        let mut page = revisions();
        page.parked = Some((system(), 3));
        assert_eq!(page.leaf(), "System Info > Software Revisions");
        assert_eq!(page.act(FlipperKey::Escape), vec![Outcome::Moved]);
        assert!(matches!(page.live, Some(Live::System(_))));
        assert_eq!((page.offset, page.leaf().as_str()), (3, "System Info"));
    }

    #[test]
    fn a_frame_comes_once_per_change() {
        let mut page = revisions();
        assert!(matches!(page.frame("abc"), Some(DetailView::Rows { qr: None, .. })));
        assert!(page.frame("abc").is_none());
        page.act(FlipperKey::Edit);
        assert!(matches!(page.frame("abc"), Some(DetailView::Rows { qr: Some(Some(_)), .. })));
    }

    #[test]
    fn a_reading_under_revisions_goes_to_system_info() {
        let mut page = revisions();
        page.parked = Some((system(), 0));
        assert_eq!(page.source(), Some(Detail::System));
        page.frame("abc");
        let install = sysinfo::Install { bundle: Some(Default::default()), ..Default::default() };
        page.feed(Reading::System(Box::new(System { install, ..System::default() })));
        assert!(page.frame("abc").is_some());
        assert!(matches!(&page.parked, Some((Live::System(s), _)) if !s.install.is_empty()));
    }

    #[test]
    fn reinstall_asks_for_its_list_and_the_builds_once_unlocked() {
        let mut page = Page::default();
        assert_eq!(page.open(Live::open(Detail::Update)), vec![Outcome::Fetch(Fetch::UpdateList)]);
        let Some(Live::Update(u)) = &page.live else { unreachable!() };
        assert!(u.loading());
        page.feed(Reading::UpdateList(Err("offline".into())));
        let Some(Live::Update(u)) = &page.live else { unreachable!() };
        assert!(!u.loading());
        // Builds that were never asked for are not taken.
        page.feed(Reading::UpdateBuilds(Ok(Vec::new())));
        let Some(Live::Update(u)) = &page.live else { unreachable!() };
        assert!(u.builds.is_none());
        let asked: Vec<_> =
            (0..FORCE_TAPS).flat_map(|_| page.key(press(FlipperKey::Ptt))).flatten().collect();
        assert_eq!(asked, vec![Outcome::Fetch(Fetch::UpdateBuilds)]);
    }

    #[test]
    fn a_profile_run_is_busy_until_its_last_report() {
        let mut page = Page::default();
        let reads = page.open(Live::open(Detail::Profile));
        assert_eq!(reads.len(), 3);
        assert!(page.start_rollback().is_none());
        let Some(Live::Profile(p)) = page.live.as_mut() else { unreachable!() };
        p.step = Some(Step::Working(0, "Starting".into()));
        assert!(p.busy() && p.finished().is_none());
        page.feed(Reading::Step(Step::Done(Vec::new())));
        let Some(Live::Profile(p)) = &page.live else { unreachable!() };
        assert!(!p.busy() && matches!(p.finished(), Some(Step::Done(_))));
    }

    #[test]
    fn the_modem_takes_its_own_port_and_times_its_speed() {
        let mut page = Page::default();
        page.open(Live::modem("USB".into()));
        let modem = |physdev: &str| Modem { physdev: physdev.into(), ..Modem::default() };
        page.feed(Reading::Modems(
            vec![("M.2".into(), modem("/pci0")), ("USB".into(), modem("/usb1"))],
            true,
        ));
        let m = page.modem().unwrap();
        assert_eq!(m.physdev().as_deref(), Some("/usb1"));
        assert!(!m.has_switch() && m.blocked());
        let at = Instant::now();
        page.frame("abc");
        page.feed(Reading::Counters(at, 0, 0));
        assert!(page.frame("abc").is_none());
        page.feed(Reading::Counters(at + Duration::from_secs(1), 1000, 10));
        assert!(page.frame("abc").is_some());
    }
}

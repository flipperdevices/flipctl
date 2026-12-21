//! The five detail screens: their pollers and their row builders.
//!
//! Each screen owns a `Watch` at the cadence its prototype scene uses, so opening
//! a screen starts polling and leaving it stops. The row builders mirror what the
//! scenes draw, in the same order, restyled onto label/value rows.

#[cfg(feature = "device")]
use crate::dialog::{Dialog, DialogAct};
#[cfg(feature = "device")]
use crate::menu;
#[cfg(feature = "device")]
use crate::panel::Key;
#[cfg(feature = "device")]
use flipper_ui::theme::timing;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
use std::time::Duration;
#[cfg(feature = "device")]
use std::time::Instant;

use flipper_ui::boot;
use flipper_ui::component;
use flipper_ui::profile_update::{self, Listing, Offer, Profile, Step};
use flipper_ui::sysinfo::{self, Battery, Disk, Route, System};
use flipper_ui::ui::DetailRow;
use flipper_ui::update::{self, Image};
use flipper_ui::watch::Watch;

use super::menu::Detail;

fn row(label: &str, value: &str) -> DetailRow {
    DetailRow { kind: 0, label: label.into(), value: value.into(), percent: 0, dim: false }
}

/// A secondary row, in the dim tone.
fn dim(label: &str, value: &str) -> DetailRow {
    DetailRow { dim: true, ..row(label, value) }
}

fn divider() -> DetailRow {
    DetailRow { kind: 1, ..row("", "") }
}

fn gauge(label: &str, percent: i32) -> DetailRow {
    DetailRow { kind: 2, percent: percent.clamp(0, 100), ..row(label, "") }
}

/// A full-width line with no value column.
fn text(label: &str) -> DetailRow {
    DetailRow { kind: 3, ..row(label, "") }
}

/// A label and its value, or, when the two do not fit on one row, the label on
/// its own and the value wrapped onto full-width lines under it: tokens.toml's
/// rule is that long text wraps on a detail screen rather than being cut. An
/// unknown value is a dash, since the fonts have nothing else to show it with.
fn long(label: &str, value: &str) -> Vec<DetailRow> {
    use flipper_ui::font::ROW;
    use flipper_ui::theme::metric::MARGIN_H;
    let value = if value.is_empty() { "-" } else { value };
    let room = i32::from(flipper_ui::PANEL_W) - 2 * MARGIN_H;
    let width = |t: &str| i32::from(ROW.text_width(t));
    if width(label) + MARGIN_H + width(value) <= room {
        return vec![row(label, value)];
    }
    let mut out = vec![row(label, "")];
    out.extend(wrapped(value));
    out
}

/// Text on full-width lines, broken between words, and inside a word only when
/// the word alone is wider than a line: a hash has no space to break at.
fn wrapped(value: &str) -> Vec<DetailRow> {
    use flipper_ui::font::ROW;
    use flipper_ui::theme::metric::MARGIN_H;
    let room = i32::from(flipper_ui::PANEL_W) - 2 * MARGIN_H;
    let width = |t: &str| i32::from(ROW.text_width(t));
    let mut out = Vec::new();
    let mut line = String::new();
    for word in value.split_whitespace() {
        let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if width(&next) <= room {
            line = next;
            continue;
        }
        if !line.is_empty() {
            out.push(text(&line));
            line.clear();
        }
        for c in word.chars() {
            if width(&format!("{line}{c}")) > room && !line.is_empty() {
                out.push(text(&line));
                line.clear();
            }
            line.push(c);
        }
    }
    if !line.is_empty() {
        out.push(text(&line));
    }
    out
}

/// Where moving `forward` (the right key, to a newer build) along a newest-first
/// list of `total` versions from `at` lands: towards its start. No wrapping: the
/// ends of a list of versions are ends, and the chevrons go out at them to say so.
fn step_index(at: usize, total: usize, forward: bool) -> usize {
    if total == 0 {
        return 0;
    }
    if forward {
        at.saturating_sub(1)
    } else {
        (at + 1).min(total - 1)
    }
}

/// A value the left and right keys change, between the chevrons the settings
/// rows use. A detail screen has no cursor, so a screen may have one of these
/// and the keys act on it wherever they are pressed.
fn chevron(label: &str, value: &str) -> DetailRow {
    DetailRow { kind: 4, ..row(label, value) }
}

/// One row of a three-column table, as its lines and their right-column text:
/// `left` in the left column, `middle` in the cell, `right` in the right column,
/// each cut to its width in pixels from tokens.toml. A one-line cell is
/// right-aligned against the right column. One too wide for that wraps, starting
/// a gap after `left` rather than at the column's edge, so a short `left` leaves
/// no hole, and its lines start together there.
fn table_row(left: &str, middle: &str, right: &str) -> Vec<(DetailRow, String)> {
    use flipper_ui::font::ROW;
    use flipper_ui::theme::metric::{MARGIN_H, TABLE_GAP, TABLE_LEFT_W, TABLE_RIGHT_W};
    let width = |t: &str| i32::from(ROW.text_width(t));
    let cell = i32::from(flipper_ui::PANEL_W)
        - 2 * MARGIN_H
        - TABLE_LEFT_W
        - TABLE_RIGHT_W
        - 2 * TABLE_GAP;
    let left = cut(left, TABLE_LEFT_W, "..");
    let right = cut(right, TABLE_RIGHT_W, "");
    if width(middle) <= cell {
        return vec![(DetailRow { kind: 7, ..row(&left, middle) }, right)];
    }
    let wide = cell + TABLE_LEFT_W - width(&left);
    cell_lines(middle, wide, width)
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let (kind, aside) = if i == 0 { (6, right.clone()) } else { (8, String::new()) };
            (DetailRow { kind, ..row(&left, line) }, aside)
        })
        .collect()
}

/// `text` cut to `budget` pixels of the row face, ending in `tail` when it had to
/// be: ".." for a name, nothing for a hash, whose prefix is how one is shortened.
fn cut(text: &str, budget: i32, tail: &str) -> String {
    use flipper_ui::font::ROW;
    let width = |t: &str| i32::from(ROW.text_width(t));
    if width(text) <= budget {
        return text.to_string();
    }
    let mut out = String::new();
    for c in text.chars() {
        out.push(c);
        if width(&format!("{out}{tail}")) > budget {
            out.pop();
            break;
        }
    }
    out + tail
}

/// `text` cut into lines no wider than `budget`, after a `/`, `-`, `.` or `_`
/// where one falls on the line, which is where a branch name reads as broken
/// rather than cut, and anywhere otherwise.
fn cell_lines(text: &str, budget: i32, width: impl Fn(&str) -> i32) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while width(rest) > budget {
        let ends: Vec<usize> = rest
            .char_indices()
            .map(|(i, c)| i + c.len_utf8())
            .take_while(|&end| width(&rest[..end]) <= budget)
            .collect();
        let Some(&last) = ends.last() else { break };
        let cut = ends
            .iter()
            .rev()
            .find(|&&end| rest[..end].ends_with(['/', '-', '.', '_']))
            .copied()
            .unwrap_or(last);
        out.push(rest[..cut].to_string());
        rest = &rest[cut..];
    }
    out.push(rest.to_string());
    out
}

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

/// Read both, each found by what it is and then by its largest partition. Not by
/// what is mounted at `/`, nor by a fixed `/dev/mmcblk0`: a board booted from its
/// card, or one whose card is `mmcblk1`, showed the card's numbers as the UFS and
/// an empty eMMC as the card.
fn read_disks() -> Disks {
    let usage = |disk: Option<String>| {
        disk.and_then(|d| sysinfo::largest_partition(&d))
            .map(|part| sysinfo::disk(&part))
            .unwrap_or_default()
    };
    let sd = usage(sysinfo::sd_disk());
    match sysinfo::internal_disk() {
        Some((disk, kind)) => Disks { internal: usage(Some(disk)), internal_kind: kind, sd },
        // Nothing sysfs names, which is some other board: what it runs from is the
        // best guess at its own storage.
        None => Disks { internal: sysinfo::disk_at("/"), internal_kind: "Disk", sd },
    }
}

/// Whichever screen is open, with its poller.
///
/// One variant per screen rather than one struct with five options: only one
/// screen is ever open, and dropping this stops exactly one thread.
pub enum Live {
    System(Watch<System>),
    Ethernet(Watch<Vec<flipper_ui::sysinfo::Iface>>),
    /// Not a `Watch`: the kernel says when a route changes, so there is
    /// nothing to poll. See `route_watch`.
    Routing(flipper_ui::route_watch::RouteWatch),
    Disk(Watch<Disks>),
    Battery(Watch<Battery>),
    /// Not a poller: ModemManager says when something changes. See `modem_manager`.
    Modem(ModemScreen),
    /// Not a poller either: the channel is a choice, not a measurement, and
    /// asking what it offers is a read rather than a watch.
    Update(UpdateScreen),
    /// Like Update: what update-profile offers is read once, and a run reports
    /// on a channel of its own.
    Profile(ProfileScreen),
    /// Not a poller: the installer's record is written once, at install.
    Revisions(sysinfo::Install),
}

/// How far an update the user started has got.
///
/// There is no `Done`: the last thing a successful update does is hand this
/// kernel over to the installer's, so the screen that would show it is gone.
/// `Booting` is as far as this ever gets, and seeing it stay is the symptom of
/// a kexec that did not take.
#[derive(Clone, PartialEq, Eq)]
pub enum Applying {
    No,
    /// Bytes fetched, and bytes expected when the server said.
    Fetching(u64, u64),
    Booting,
    Failed(String),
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

/// A list read on a thread: the answer once it is in, and the thread until then.
struct Pending<T> {
    got: std::cell::RefCell<Option<Result<T, String>>>,
    rx: std::cell::RefCell<Option<std::sync::mpsc::Receiver<Result<T, String>>>>,
}

impl<T: Send + 'static> Pending<T> {
    fn spawn(name: &str, read: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let started =
            std::thread::Builder::new().name(name.into()).spawn(move || drop(tx.send(read())));
        Self {
            got: std::cell::RefCell::new(
                started.is_err().then(|| Err("cannot start a thread".to_string())),
            ),
            rx: std::cell::RefCell::new(started.is_ok().then_some(rx)),
        }
    }

    /// Take the answer if the thread has one; whether it did.
    fn collect(&self) -> bool {
        let mut rx = self.rx.borrow_mut();
        let Some(r) = rx.as_ref() else { return false };
        let got = match r.try_recv() {
            Ok(found) => found,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err("the server did not answer".into()),
        };
        *self.got.borrow_mut() = Some(got);
        *rx = None;
        true
    }

    fn waiting(&self) -> bool {
        self.rx.borrow().is_some()
    }
}

/// The Reinstall screen: the installers the update directory offers, which channel
/// is showing and which of its versions is chosen. Unlocked by PTT, the build
/// server's dev builds too, on a channel of their own.
///
/// Read on a thread, once: the directory is one request, the build server one a
/// build, and asking as the keys moved is what once froze this screen.
pub struct UpdateScreen {
    /// The channel id showing.
    pub channel: String,
    /// Which of `on_channel()` is chosen, an index into that filtered list.
    pub at: usize,
    cdn: Pending<Vec<Image>>,
    /// The build server's, once unlocked.
    builds: Option<Pending<Vec<Image>>>,
    taps: Taps,
    dirty: std::cell::Cell<bool>,
}

impl UpdateScreen {
    fn open() -> Self {
        Self {
            channel: DEFAULT_CHANNEL.into(),
            at: 0,
            cdn: Pending::spawn("update-list", update::catalogue),
            builds: None,
            taps: Taps::default(),
            dirty: std::cell::Cell::new(true),
        }
    }

    /// Take whatever the threads have finished. Called from the loop, which is
    /// also what asks whether the screen is dirty.
    fn collect(&self) {
        let builds = self.builds.as_ref().is_some_and(|b| b.collect());
        if self.cdn.collect() || builds {
            self.dirty.set(true);
        }
    }

    /// Still waiting on a read.
    pub fn loading(&self) -> bool {
        self.cdn.waiting() || self.builds.as_ref().is_some_and(|b| b.waiting())
    }

    /// The channels there are to step through: the directory's, then the build
    /// server's once unlocked.
    fn channels(&self) -> Vec<String> {
        let mut all = match self.cdn.got.borrow().as_ref() {
            Some(Ok(images)) => update::channels(images),
            _ => Vec::new(),
        };
        if self.builds.is_some() {
            all.push(update::BUILDS.into());
        }
        all
    }

    /// The images on the channel showing, newest first.
    pub fn on_channel(&self) -> Result<Vec<Image>, String> {
        let source = match &self.builds {
            Some(b) if self.channel == update::BUILDS => &b.got,
            _ => &self.cdn.got,
        };
        match source.borrow().as_ref() {
            None => Ok(Vec::new()),
            Some(Err(e)) => Err(e.clone()),
            Some(Ok(all)) => {
                Ok(all.iter().filter(|i| i.channel == self.channel).cloned().collect())
            }
        }
    }

    /// The image the screen is offering, if there is one.
    pub fn chosen(&self) -> Option<Image> {
        self.on_channel().ok()?.get(self.at).cloned()
    }

    /// What the Channel row says.
    pub fn channel_label(&self) -> String {
        update::channel_label(&self.channel)
    }

    /// Move along this channel's versions.
    pub fn step_version(&mut self, forward: bool) -> bool {
        let total = self.on_channel().map(|v| v.len()).unwrap_or(0);
        if total == 0 {
            return false;
        }
        let next = step_index(self.at, total, forward);
        let moved = next != self.at;
        self.at = next;
        self.dirty.set(true);
        moved
    }

    /// Next channel, back to its newest version.
    pub fn step_channel(&mut self) {
        let channels = self.channels();
        let at = channels.iter().position(|c| *c == self.channel);
        if let Some(next) = channels.get(at.map_or(0, |i| (i + 1) % channels.len())) {
            self.channel = next.clone();
        }
        self.at = 0;
        self.dirty.set(true);
    }

    /// One PTT tap. The fifth within FORCE_WINDOW reads the build server's dev
    /// builds and shows them; returns whether this tap did.
    pub fn ptt(&mut self, now: std::time::Instant) -> bool {
        if self.builds.is_some() || !self.taps.tap(now) {
            return false;
        }
        self.builds = Some(Pending::spawn("update-builds", || update::builds(update::DEPTH)));
        self.channel = update::BUILDS.into();
        self.at = 0;
        self.dirty.set(true);
        true
    }

    pub fn reset_taps(&self) {
        self.taps.reset();
    }

    /// At the oldest version, where the left chevron goes out.
    pub fn at_start(&self) -> bool {
        let total = self.on_channel().map(|v| v.len()).unwrap_or(0);
        total == 0 || self.at + 1 >= total
    }

    /// At the newest version, where the right chevron goes out.
    pub fn at_end(&self) -> bool {
        self.at == 0
    }

    /// Fetch the chosen image and boot it, on a thread: a download is seconds and
    /// the panel has to keep drawing what it is doing.
    pub fn start(&self) -> Option<std::sync::mpsc::Receiver<update::Progress>> {
        let image = self.chosen()?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("update-fetch".into())
            .spawn(move || update::install(&image, |p| drop(tx.send(p))))
            .ok()?;
        Some(rx)
    }
}

/// The Update Flipper OS screen: what `update-profile --list --every` said about the
/// profiles, which channel and build are showing, and the run started from here.
pub struct ProfileScreen {
    /// The update directory's id of the channel showing.
    pub channel: String,
    /// The directory's channels, read once on a thread; empty when it did not answer.
    channels: std::cell::RefCell<Vec<component::DirChannel>>,
    channels_rx: std::cell::RefCell<Option<std::sync::mpsc::Receiver<Vec<component::DirChannel>>>>,
    /// Which of `offers()` is chosen, an index into that filtered list.
    pub at: usize,
    listing: std::cell::RefCell<Option<Result<Listing, String>>>,
    loading: std::cell::RefCell<Option<std::sync::mpsc::Receiver<Result<Listing, String>>>>,
    /// The newest report of the run started here, if one was.
    step: std::cell::RefCell<Option<Step>>,
    /// What a rollback started here does, said the way the screen says it once it
    /// has: the tool's own line names subvolumes and says to reboot.
    goal: std::cell::RefCell<String>,
    running: std::cell::RefCell<Option<std::sync::mpsc::Receiver<Step>>>,
    /// Modified profiles, unlocked for a forced update by five PTT taps.
    force: std::cell::Cell<bool>,
    /// Unlocked, the one profile the update is narrowed to; `None` is every one.
    only: Option<String>,
    /// PTT taps toward the unlock.
    taps: Taps,
    /// Boot Menu, Recovery and MCU Firmware against the channel, each read on a
    /// thread of its own.
    parts: std::cell::RefCell<Vec<component::Status>>,
    parts_rx: std::cell::RefCell<Option<std::sync::mpsc::Receiver<component::Status>>>,
    dirty: std::cell::Cell<bool>,
}

/// The channel the screen opens on.
const DEFAULT_CHANNEL: &str = "nightly";

/// PTT taps that unlock a forced update, and the time they must fall within.
const FORCE_TAPS: u8 = 5;
const FORCE_WINDOW: Duration = Duration::from_secs(3);

impl ProfileScreen {
    /// Read the listing on a thread: the newer builds, or with `all` every one.
    fn spawn_list(all: bool) -> Option<std::sync::mpsc::Receiver<Result<Listing, String>>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("profile-list".into())
            .spawn(move || {
                let _ = tx.send(profile_update::list(all));
            })
            .ok()
            .map(|_| rx)
    }

    /// The parts from the update directory's channel, or unlocked by PTT, from the
    /// newest dev build of each on the build server.
    fn check_parts(&self) {
        let source = if self.forced() {
            component::Source::Builders("dev".into())
        } else {
            component::Source::Directory(self.channel.clone())
        };
        *self.parts.borrow_mut() =
            component::Part::ALL.iter().map(|p| component::Status::checking(*p)).collect();
        *self.parts_rx.borrow_mut() = Some(component::spawn_checks(source));
    }

    /// Read the update directory's channels on a thread.
    fn spawn_channels() -> Option<std::sync::mpsc::Receiver<Vec<component::DirChannel>>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("profile-channels".into())
            .spawn(move || {
                let _ = tx.send(component::channels(&component::directory()));
            })
            .ok()
            .map(|_| rx)
    }

    fn open() -> Self {
        let listing = Self::spawn_list(false);
        let started = listing.is_some();
        let screen = Self {
            channel: DEFAULT_CHANNEL.into(),
            channels: std::cell::RefCell::new(Vec::new()),
            channels_rx: std::cell::RefCell::new(Self::spawn_channels()),
            at: 0,
            listing: std::cell::RefCell::new(
                (!started).then(|| Err("cannot ask update-profile".to_string())),
            ),
            loading: std::cell::RefCell::new(listing),
            step: std::cell::RefCell::new(None),
            goal: std::cell::RefCell::new(String::new()),
            running: std::cell::RefCell::new(None),
            force: std::cell::Cell::new(false),
            only: None,
            taps: Taps::default(),
            parts: std::cell::RefCell::new(Vec::new()),
            parts_rx: std::cell::RefCell::new(None),
            dirty: std::cell::Cell::new(true),
        };
        screen.check_parts();
        screen
    }

    /// Take the listing once it is read, and every report the run has made since
    /// the last frame, keeping the newest.
    fn collect(&self) {
        let mut channels_rx = self.channels_rx.borrow_mut();
        if let Some(rx) = channels_rx.as_ref() {
            match rx.try_recv() {
                Ok(found) => {
                    *self.channels.borrow_mut() = found;
                    *channels_rx = None;
                    self.dirty.set(true);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => {
                    *channels_rx = None;
                    self.dirty.set(true);
                }
            }
        }
        drop(channels_rx);
        if let Some(rx) = self.parts_rx.borrow().as_ref() {
            while let Ok(status) = rx.try_recv() {
                let mut parts = self.parts.borrow_mut();
                if let Some(slot) = parts.iter_mut().find(|s| s.part == status.part) {
                    *slot = status;
                }
                self.dirty.set(true);
            }
        }
        let mut loading = self.loading.borrow_mut();
        if let Some(rx) = loading.as_ref() {
            match rx.try_recv() {
                Ok(found) => {
                    *self.listing.borrow_mut() = Some(found);
                    *loading = None;
                    self.dirty.set(true);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => {
                    *self.listing.borrow_mut() = Some(Err("update-profile did not answer".into()));
                    *loading = None;
                    self.dirty.set(true);
                }
            }
        }
        let mut running = self.running.borrow_mut();
        let Some(rx) = running.as_ref() else { return };
        loop {
            match rx.try_recv() {
                Ok(step) => {
                    let end = !matches!(step, Step::Working(..));
                    *self.step.borrow_mut() = Some(step);
                    self.dirty.set(true);
                    if end {
                        *running = None;
                        return;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => {
                    *self.step.borrow_mut() =
                        Some(Step::Failed("update-profile stopped without a word".into()));
                    *running = None;
                    self.dirty.set(true);
                    return;
                }
            }
        }
    }

    pub fn loading(&self) -> bool {
        self.loading.borrow().is_some() || self.channels_rx.borrow().is_some()
    }

    /// The channel showing, as the directory lists it, once it is read.
    fn dir_channel(&self) -> Option<component::DirChannel> {
        self.channels.borrow().iter().find(|c| c.id == self.channel).cloned()
    }

    /// What the Channel row says.
    fn channel_label(&self) -> String {
        component::channel_label(&self.channel)
    }

    /// A run is under way, which the screen may not be left during.
    pub fn busy(&self) -> bool {
        self.running.borrow().is_some()
    }

    /// The run started here has finished, whichever way.
    pub fn finished(&self) -> Option<Step> {
        self.step.borrow().clone().filter(|s| !matches!(s, Step::Working(..)))
    }

    /// The tool will update some profile as it is.
    fn updatable(&self) -> bool {
        self.listing()
            .is_some_and(|l| l.profiles.iter().any(|p| profile_update::updatable(&p.state)))
    }

    /// Some profile the update covers is changed beyond what an update carries.
    pub fn modified(&self) -> bool {
        self.listing().is_some_and(|l| {
            l.profiles
                .iter()
                .filter(|p| self.only.as_ref().is_none_or(|o| &p.name == o))
                .any(|p| !profile_update::updatable(&p.state))
        })
    }

    fn listing(&self) -> Option<Listing> {
        self.listing.borrow().as_ref().and_then(|l| l.as_ref().ok()).cloned()
    }

    /// The builds a version of the channel showing has its profiles from, newest
    /// first; when forced, every one the profile it is narrowed to has a stock in.
    fn offers(&self) -> Vec<Offer> {
        self.listing().map_or_else(Vec::new, |l| {
            l.offers(self.dir_channel().as_ref(), self.forced(), self.only_profile().as_ref())
        })
    }

    /// The one profile the update is narrowed to, if it is.
    fn only_profile(&self) -> Option<Profile> {
        let name = self.only.as_ref()?;
        self.listing()?.profiles.into_iter().find(|p| &p.name == name)
    }

    /// The profiles the chosen build would update.
    fn going(&self, listing: &Listing, offer: &Offer) -> usize {
        listing.going(offer, self.forced(), self.only.as_deref()).len()
    }

    /// Unlocked, the next of: every profile, then each one alone.
    pub fn step_only(&mut self) {
        let Some(listing) = self.listing() else { return };
        let names: Vec<String> = listing.profiles.into_iter().map(|p| p.name).collect();
        let next = self
            .only
            .as_ref()
            .map_or(0, |n| names.iter().position(|x| x == n).map_or(names.len(), |i| i + 1));
        self.only = names.get(next).cloned();
        self.at = 0;
        self.dirty.set(true);
    }

    /// The build the screen is offering, when some profile would move to it.
    fn chosen(&self) -> Option<Offer> {
        let listing = self.listing()?;
        let offer = self.offers().get(self.at).cloned()?;
        (self.going(&listing, &offer) > 0).then_some(offer)
    }

    /// Some part is still being read.
    pub fn checking_parts(&self) -> bool {
        self.parts.borrow().iter().any(|s| s.state == component::State::Checking)
    }

    /// The parts this machine has, as the screen lists them.
    fn parts(&self) -> Vec<component::Status> {
        let parts = self.parts.borrow();
        parts.iter().filter(|s| s.state != component::State::Absent).cloned().collect()
    }

    /// The parts Update writes after the profiles.
    fn pending_parts(&self) -> Vec<(component::Part, component::Build)> {
        component::pending(&self.parts.borrow())
    }

    /// Update has something to do.
    fn can_update(&self) -> bool {
        self.chosen().is_some() || !self.pending_parts().is_empty()
    }

    /// The number of the build Update would start.
    pub fn chosen_number(&self) -> Option<u32> {
        self.chosen().map(|o| o.number)
    }

    /// Unlocked by PTT: any build may be chosen, and Update forces it, whatever
    /// the profile's state.
    pub fn forced(&self) -> bool {
        self.force.get()
    }

    /// One PTT tap. The fifth within FORCE_WINDOW unlocks a forced update, and
    /// reads the listing again with every build in it; returns whether this tap
    /// did.
    pub fn ptt(&self, now: std::time::Instant) -> bool {
        if self.loading() || self.force.get() || self.busy() || self.finished().is_some() {
            return false;
        }
        if !self.taps.tap(now) {
            return false;
        }
        let Some(rx) = Self::spawn_list(true) else { return false };
        *self.loading.borrow_mut() = Some(rx);
        self.force.set(true);
        self.check_parts();
        self.dirty.set(true);
        true
    }

    /// Any other key starts the count again.
    pub fn reset_taps(&self) {
        self.taps.reset();
    }

    /// The build there is to go back to.
    pub fn kept(&self) -> Option<u32> {
        self.listing()?.kept
    }

    pub fn step_version(&mut self, forward: bool) -> bool {
        let next = step_index(self.at, self.offers().len(), forward);
        let moved = next != self.at;
        self.at = next;
        self.dirty.set(true);
        moved
    }

    /// The directory's next channel, round to the first.
    pub fn step_channel(&mut self) {
        let next = {
            let channels = self.channels.borrow();
            let at = channels.iter().position(|c| c.id == self.channel);
            let Some(next) = channels.get(at.map_or(0, |i| (i + 1) % channels.len())) else {
                return;
            };
            next.id.clone()
        };
        self.channel = next;
        self.at = 0;
        self.check_parts();
        self.dirty.set(true);
    }

    /// At the oldest build, where the left chevron goes out.
    pub fn at_start(&self) -> bool {
        self.at + 1 >= self.offers().len()
    }

    /// At the newest build, where the right chevron goes out.
    pub fn at_end(&self) -> bool {
        self.at == 0
    }

    /// Run `job` on a thread, its reports going to this screen.
    fn spawn(&self, job: impl FnOnce(&std::sync::mpsc::Sender<Step>) + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("profile-update".into()).spawn(move || job(&tx)).is_ok()
        {
            *self.step.borrow_mut() = Some(Step::Working(0, "Starting".into()));
            *self.running.borrow_mut() = Some(rx);
            self.dirty.set(true);
        }
    }

    /// Update every profile that goes to the chosen build, or the one it is
    /// narrowed to. Nothing happens while a run is under way.
    pub fn start_update(&self) -> bool {
        let offer = self.chosen();
        let parts = self.pending_parts();
        if self.busy() || (offer.is_none() && parts.is_empty()) {
            return false;
        }
        self.goal.borrow_mut().clear();
        let force = self.forced();
        let only = self.only_profile();
        self.spawn(move |tx| profile_update::update_all(offer, force, only, parts, tx));
        true
    }

    /// Put the booted profile's kept build back. Asked for through a dialog first.
    pub fn start_rollback(&self) -> bool {
        let (Some(booted), Some(kept)) = (self.listing().and_then(|l| l.booted), self.kept())
        else {
            return false;
        };
        if self.busy() {
            return false;
        }
        *self.goal.borrow_mut() =
            format!("{} is back at build {kept}", boot::display_name(&booted));
        self.spawn(profile_update::rollback);
        true
    }
}

/// The 5G Modem app: which modem, by the port it is in, which of its pages is
/// showing, where the cursor is on the main one, and the focus that has
/// ModemManager read it closely while any of them is open.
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
    pub page: flipper_ui::modem::Page,
    /// The item the cursor is on, on the main page.
    pub selected: usize,
    /// Whether the modem has been on this screen, which makes its absence a
    /// restart rather than no modem at all.
    seen: std::cell::Cell<bool>,
    generation: std::cell::Cell<u64>,
    /// The SIM selector as last read, or `None` when it has to be read again: a
    /// GPIO request a time, and asked for by every part of a redraw.
    card: std::cell::Cell<Option<Option<flipper_ui::simsel::Card>>>,
    speed: std::cell::RefCell<Speed>,
    _focus: flipper_ui::modem_manager::Focus,
    /// Held while the Signal page is open: the per-antenna readings.
    antennas: std::cell::RefCell<Option<flipper_ui::modem_manager::AntennaFocus>>,
    /// A SIM switch whose restart has not run its course: when it was asked for,
    /// and whether the modem has left the bus since.
    switching: std::cell::Cell<Option<(std::time::Instant, bool)>>,
    /// The sysfs device of the modem last shown, for restarting one ModemManager
    /// has lost: switched to a card that is not there, it has no object.
    last_physdev: std::cell::RefCell<String>,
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
    rates: flipper_ui::modem::Rates,
}

impl ModemScreen {
    /// This screen's modem, newest reading.
    fn modem(&self) -> Option<flipper_ui::modem_manager::Modem> {
        let modems = flipper_ui::modem_manager::modems();
        let found = flipper_ui::modem_manager::ordered(&modems)
            .into_iter()
            .find(|(name, _)| self.key.is_empty() || *name == self.key)
            .map(|(_, m)| m.clone())
            .map(|m| if std::env::var_os("FLIPCTL_MASK_IDS").is_some() { masked(m) } else { m });
        self.seen.set(self.seen.get() || found.is_some());
        if let Some(m) = &found {
            self.last_physdev.replace(m.physdev.clone());
        }
        // A switch is over once the modem has gone and come back.
        if let Some((at, gone)) = self.switching.get() {
            if found.is_none() {
                self.switching.set(Some((at, true)));
            } else if gone {
                self.switching.set(None);
            }
        }
        found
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

    fn is_m2(m: Option<&flipper_ui::modem_manager::Modem>, key: &str) -> bool {
        m.map_or(key == "M.2", |m| flipper_ui::modem_manager::port(&m.physdev).name == "M.2")
    }

    /// The main page, laid out.
    pub fn view(&self) -> flipper_ui::modem::MainView {
        let m = self.modem();
        let m2 = Self::is_m2(m.as_ref(), &self.key);
        // From the switch on, not from when the modem's reset takes it off the
        // bus, some fifteen seconds later: the modem shown until then is the one
        // being restarted.
        let m = m.filter(|_| !self.switching());
        let blocked = m2 && flipper_ui::modem_manager::m2_blocked();
        flipper_ui::modem::main_view(
            m.as_ref(),
            m2,
            blocked,
            self.seen.get(),
            self.card(),
            self.speed.borrow().rates,
        )
    }

    /// Whether this modem has a radio switch to throw: the M.2 slot's.
    pub fn has_switch(&self) -> bool {
        Self::is_m2(self.modem().as_ref(), &self.key)
    }

    /// Which card the board's SIM selector has the modem on. Only the M.2 slot
    /// is behind it; `None` for any other modem, and on a board without one.
    pub fn card(&self) -> Option<flipper_ui::simsel::Card> {
        if let Some(card) = self.card.get() {
            return card;
        }
        let card = self.has_switch().then(flipper_ui::simsel::read).flatten();
        self.card.set(Some(card));
        card
    }

    /// Read the selector again on the next `card()`: it has been switched, or the
    /// modem has changed.
    pub fn forget_card(&self) {
        self.card.set(None);
    }

    /// The row the cursor is on, on a page that has one: the SIM page's switch,
    /// its first line. -1 elsewhere.
    pub fn selected_row(&self) -> i32 {
        if self.page == flipper_ui::modem::Page::Sim && self.card().is_some() && !self.switching() {
            0
        } else {
            -1
        }
    }

    /// This modem's sysfs device, for asking ModemManager about it by port, or
    /// the last one shown when ModemManager has none: a restart is still owed.
    pub fn physdev(&self) -> Option<String> {
        self.modem()
            .map(|m| m.physdev)
            .or_else(|| Some(self.last_physdev.borrow().clone()).filter(|p| !p.is_empty()))
    }

    /// What each item on the main page is, in order.
    pub fn items(&self) -> Vec<flipper_ui::modem::What> {
        self.view().items.iter().map(|i| i.what).collect()
    }

    pub fn buttons(&self) -> [&'static str; 5] {
        use flipper_ui::modem::Page;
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
    fn rows(&self) -> Vec<DetailRow> {
        use flipper_ui::modem::Line;
        let m = self.modem();
        let mut out = Vec::new();
        let lines =
            flipper_ui::modem::page(self.page, m.as_ref(), self.card(), self.speed.borrow().rates);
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
                    let middle = (flipper_ui::theme::count::DETAIL_VISIBLE_ROWS - 1) / 2;
                    out.extend((0..middle).map(|_| text("")));
                    out.push(DetailRow { kind: 10, ..row("", &t) });
                }
            }
        }
        out
    }

    /// Whether anything on the open page has moved: ModemManager's readings, or
    /// a second gone by for the speed while there is a connection to time.
    pub fn take_dirty(&self) -> bool {
        // The antennas are asked for only while the Signal page is the one open.
        {
            let mut held = self.antennas.borrow_mut();
            let wanted = self.page == flipper_ui::modem::Page::Signal;
            if wanted && held.is_none() {
                *held = Some(flipper_ui::modem_manager::antenna_focus());
            } else if !wanted {
                *held = None;
            }
        }
        let now = flipper_ui::modem_manager::generation();
        let mut dirty = self.generation.replace(now) != now;
        if dirty {
            self.forget_card();
        }
        let iface = self.modem().and_then(|m| m.bearer).filter(|b| b.connected).map(|b| b.iface);
        let mut speed = self.speed.borrow_mut();
        let due = speed.last.is_none_or(|(at, _, _)| at.elapsed() >= Duration::from_secs(1));
        if let (Some(iface), true) = (iface, due) {
            let read = |what: &str| {
                std::fs::read_to_string(format!("/sys/class/net/{iface}/statistics/{what}"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
            };
            if let (Some(rx), Some(tx)) = (read("rx_bytes"), read("tx_bytes")) {
                let at = std::time::Instant::now();
                if let Some((then, rx0, tx0)) = speed.last {
                    let secs = at.duration_since(then).as_secs_f64().max(0.001);
                    let fresh = flipper_ui::modem::Rates {
                        down: Some(rx.saturating_sub(rx0) as f64 / secs),
                        up: Some(tx.saturating_sub(tx0) as f64 / secs),
                    };
                    dirty |= fresh != speed.rates;
                    speed.rates = fresh;
                }
                speed.last = Some((at, rx, tx));
            }
        }
        dirty
    }
}

/// The modem with what identifies it, the SIM and the connection replaced by
/// placeholders: for screenshots that go into public documentation. Set by
/// `FLIPCTL_MASK_IDS`, and only ever by hand.
fn masked(mut m: flipper_ui::modem_manager::Modem) -> flipper_ui::modem_manager::Modem {
    m.imei = "860000000000000".into();
    m.own_numbers = vec!["+447000000000".into()];
    if let Some(sim) = m.sim.as_mut() {
        sim.iccid = "89440000000000000000".into();
        sim.imsi = "234150000000000".into();
    }
    if let Some(b) = m.bearer.as_mut() {
        b.ipv4 = "10.0.0.2/30".into();
        b.ipv4_gateway = "10.0.0.1".into();
        b.ipv6 = "2001:db8:1a3:9f02::2/64".into();
        b.dns = vec!["10.0.0.53".into(), "2001:db8::53".into()];
    }
    m
}

/// Put the 5G Modem app's main page on its screen.
pub fn apply_modem(screen: &flipper_ui::ui::Root, m: &ModemScreen) {
    use flipper_ui::modem::Tone;
    use flipper_ui::ui::{ModemItem, ModemRun};
    let v = m.view();
    let selected = m.selected.min(v.items.len().saturating_sub(1));
    let px = |v: i32| v as f32;
    let runs: Vec<ModemRun> = v
        .runs
        .iter()
        .map(|r| ModemRun {
            x: px(r.x),
            y: px(r.y),
            text: r.text.as_str().into(),
            item: r.item as i32,
            dim: r.tone == Tone::Dim,
            right: r.right,
        })
        .collect();
    let items: Vec<ModemItem> =
        v.items.iter().map(|i| ModemItem { y: px(i.y), h: px(i.h) }).collect();
    let dividers: Vec<f32> = v.dividers.iter().map(|&d| px(d)).collect();
    screen.set_modem_runs(slint::ModelRc::new(slint::VecModel::from(runs)));
    screen.set_modem_items(slint::ModelRc::new(slint::VecModel::from(items)));
    screen.set_modem_dividers(slint::ModelRc::new(slint::VecModel::from(dividers)));
    screen.set_modem_selected(selected as i32);
    screen.set_modem_bars_show(v.bars.is_some());
    if let Some(b) = v.bars {
        screen.set_modem_bars_x(px(b.x));
        screen.set_modem_bars_y(px(b.y));
        screen.set_modem_bars_lit(i32::from(b.lit));
        let signal = v.items.iter().position(|i| i.what == flipper_ui::modem::What::Signal);
        screen.set_modem_bars_item(signal.map_or(-1, |i| i as i32));
    }
    screen.set_modem_message(v.message.as_str().into());
    screen.set_modem_buttons(super::menu::labels(&m.buttons()));
}

impl Live {
    /// The 5G Modem app for the modem in port `key`, on its main page.
    pub fn modem(key: String) -> Self {
        Live::Modem(ModemScreen {
            key,
            page: flipper_ui::modem::Page::Main,
            selected: 0,
            seen: Default::default(),
            generation: std::cell::Cell::new(flipper_ui::modem_manager::generation()),
            card: Default::default(),
            speed: Default::default(),
            _focus: flipper_ui::modem_manager::focus(),
            antennas: Default::default(),
            switching: Default::default(),
            last_physdev: Default::default(),
        })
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
            Live::Modem(m) if m.page == flipper_ui::modem::Page::Main => Some(m),
            _ => None,
        }
    }

    /// Start the poller for `which` at its prototype's cadence.
    pub fn open(which: Detail) -> Self {
        match which {
            // Most of it never changes; uptime and memory do, and two
            // seconds is the cadence of the other pages that move.
            // The installer's record is read once per opening, on the poller's
            // thread: it takes sudo, and it only changes when someone writes it.
            // The card's modes take sudo too, and are read again only for
            // another card.
            Detail::System => {
                let install = std::sync::OnceLock::new();
                let switch = std::sync::Mutex::new((String::new(), Default::default()));
                Live::System(Watch::spawn(
                    "watch-system",
                    Duration::from_secs(2),
                    System::default(),
                    move || {
                        let mut s = System {
                            install: install.get_or_init(sysinfo::install).clone(),
                            ..sysinfo::system()
                        };
                        if let Some(card) = &mut s.sd {
                            let mut known = switch.lock().unwrap();
                            if known.0 != card.serial {
                                *known = (card.serial.clone(), sysinfo::sd_switch());
                            }
                            card.switch = known.1.clone();
                        }
                        s
                    },
                ))
            }
            // ethernet.js polls every two seconds.
            Detail::Ethernet => Live::Ethernet(Watch::spawn(
                "watch-ethernet",
                Duration::from_secs(2),
                Vec::new(),
                flipper_ui::sysinfo::ethernet,
            )),
            // routing.js polls every second. This does not poll at all:
            // rtnetlink announces a route changing, which is the only time the
            // table can differ, and the page then updates at once rather than
            // up to a second later.
            Detail::Routing => Live::Routing(flipper_ui::route_watch::RouteWatch::spawn()),
            // diskspace.js fetches once on enter; a slow re-read costs nothing
            // and picks up a card inserted while the screen is open.
            Detail::Disk => Live::Disk(Watch::spawn(
                "watch-disk",
                Duration::from_secs(5),
                Disks::default(),
                read_disks,
            )),
            // power.js polls every two seconds.
            Detail::Battery => Live::Battery(Watch::spawn(
                "watch-battery",
                Duration::from_secs(2),
                Battery::default(),
                sysinfo::battery,
            )),
            // Opened from a menu row this is `Live::modem` with that row's
            // modem. Opened by name, the first modem.
            Detail::Modem => Live::modem(super::menu::modem_key(&[], 0)),
            Detail::Update => Live::Update(UpdateScreen::open()),
            Detail::Profile => Live::Profile(ProfileScreen::open()),
            Detail::Revisions => Live::Revisions(sysinfo::install()),
        }
    }

    pub fn take_dirty(&self) -> bool {
        match self {
            Live::System(w) => w.take_dirty(),
            Live::Ethernet(w) => w.take_dirty(),
            Live::Routing(w) => w.take_dirty(),
            Live::Disk(w) => w.take_dirty(),
            Live::Battery(w) => w.take_dirty(),
            Live::Modem(m) => m.take_dirty(),
            Live::Update(u) => {
                u.collect();
                u.dirty.replace(false)
            }
            Live::Profile(p) => {
                p.collect();
                p.dirty.replace(false)
            }
            Live::Revisions(_) => false,
        }
    }

    /// The screen's rows, newest data.
    pub fn rows(&self, applying: &Applying) -> Vec<DetailRow> {
        match self {
            // The Ethernet page draws cards, not rows.
            Live::Ethernet(_) => Vec::new(),
            Live::System(w) => system_rows(&w.get()),
            Live::Routing(w) => routing_rows(&w.get()),
            Live::Disk(w) => disk_rows(&w.get()),
            Live::Battery(w) => battery_rows(&w.get()),
            Live::Modem(m) => m.rows(),
            Live::Update(u) => update_rows(u, applying),
            Live::Profile(p) => profile_rows(p),
            Live::Revisions(i) => joined(revisions_sections(i)),
        }
    }

    /// The right column of the screen's table, by row, on the screen that has one.
    pub fn asides(&self) -> slint::ModelRc<slint::SharedString> {
        let asides: Vec<slint::SharedString> = match self {
            Live::Revisions(i) => revisions_asides(i).into_iter().map(Into::into).collect(),
            _ => Vec::new(),
        };
        slint::ModelRc::new(slint::VecModel::from(asides))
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
            Live::System(w) => {
                let revisions = if w.get().install.is_empty() { "" } else { "Revisions" };
                ["", revisions, "", "QR", self.next_stop(offset).map_or("", |s| s.1)]
            }
            Live::Revisions(_) => ["", "", "", "QR", self.next_stop(offset).map_or("", |s| s.1)],
            Live::Modem(m) => m.buttons(),
            _ => ["", "", "", "", ""],
        }
    }

    /// The text of the page's QR code, on the page that has one.
    pub fn qr_lines(&self) -> Option<Vec<String>> {
        match self {
            Live::System(w) => Some(system_qr(&w.get())),
            Live::Revisions(i) => Some(revisions_qr(i)),
            _ => None,
        }
    }

    /// Where the next-section key goes from `offset`, on the page that has one.
    pub fn next_stop(&self, offset: i32) -> Option<(i32, &'static str)> {
        let sections = match self {
            Live::System(w) => system_sections(&w.get()),
            Live::Revisions(i) => revisions_sections(i),
            _ => return None,
        };
        let sections: Vec<_> =
            sections.into_iter().map(|(name, rows)| (name, rows.len())).collect();
        Some(next_stop(&sections, offset))
    }

    /// Start the update, if this is the screen that has one to start.
    pub fn start_update(&self) -> Option<std::sync::mpsc::Receiver<update::Progress>> {
        let Live::Update(u) = self else { return None };
        u.start()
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

    /// Next channel, if this is the screen that has one.
    pub fn step_channel(&mut self) -> bool {
        match self {
            Live::Update(u) => u.step_channel(),
            Live::Profile(p) if !p.busy() && p.finished().is_none() => {
                if p.forced() {
                    p.step_only()
                } else {
                    p.step_channel()
                }
            }
            _ => return false,
        }
        true
    }
}

/// routing.js: a "Default gateways:" heading, then one line per route.
fn routing_rows(routes: &[Route]) -> Vec<DetailRow> {
    let mut out = vec![text("Default gateways:")];
    if routes.is_empty() {
        out.push(dim("No default routes", ""));
        return out;
    }
    for r in routes {
        out.push(row(&format!("{} via {}", r.family, r.dev), &r.gateway));
        if let Some(m) = r.metric {
            out.push(dim("metric", &m.to_string()));
        }
    }
    out
}

/// One disk: a used/total line, then its bar.
///
/// Two divergences from diskspace.js, both because it runs `df -k <device>`
/// and reads the second output line whatever it is. With no card mounted that
/// line is the first filesystem df happens to list, so it reports udev as the
/// SD card; and its hardcoded `/dev/mmcblk0p2` is the 4MB metadata partition
/// on this board rather than the 29.7GB data one. Reading statvfs on the
/// mount point, and picking the card's partition by size, fixes both.
fn one_disk(label: &str, d: &Disk) -> Vec<DetailRow> {
    if !d.mounted {
        return vec![row(label, "Not mounted")];
    }
    let pct = if d.total_gb > 0.0 { (d.used_gb / d.total_gb * 100.0).round() as i32 } else { 0 };
    vec![
        row(label, &format!("{:.1}/{:.1} GB", d.used_gb, d.total_gb)),
        gauge(&format!("{pct}%"), pct),
    ]
}

/// The largest QR version the panel holds a pixel a module, with the four modules
/// of quiet zone above and below that the standard asks for.
fn qr_max_version() -> u8 {
    let room = i32::from(flipper_ui::PANEL_H) - 2 * 4;
    ((room - 17) / 4).clamp(1, 40) as u8
}

/// A page as a QR code of plain text, a pixel a module in the two tokens the panel
/// has, with a square left white in the middle for an icon.
///
/// The icon's square is modules the decoder has to rebuild from error correction,
/// so the code is always the largest the panel holds, where the square is the
/// smallest share of it, and at least level M, which mends about 15% of the
/// codewords against the square's nine or so. The boost takes it higher whenever
/// the text leaves room. When the text is more than that holds, lines come off the
/// end until it fits, so the identity at the top always does.
pub fn qr_image(lines: &[String]) -> Option<slint::Image> {
    use flipper_ui::theme::color::{BLACK, WHITE};
    use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};
    let version = Version::new(qr_max_version());
    let code = (1..=lines.len()).rev().find_map(|n| {
        let text = lines[..n].join("\n");
        let segs = [QrSegment::make_bytes(text.as_bytes())];
        QrCode::encode_segments_advanced(&segs, QrCodeEcc::Medium, version, version, None, true)
            .ok()
    })?;
    let n = code.size() as u32;
    let icon = flipper_ui::theme::metric::QR_ICON;
    let from = (code.size() - icon) / 2;
    let hole = from..from + icon;
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(n, n);
    for (i, px) in buffer.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % n) as i32, (i as u32 / n) as i32);
        let blank = hole.contains(&x) && hole.contains(&y);
        let v = if code.get_module(x, y) && !blank { BLACK.0 } else { WHITE.0 };
        *px = slint::Rgb8Pixel { r: v, g: v, b: v };
    }
    Some(slint::Image::from_rgb8(buffer))
}

/// The commit this flipctl was built from, which `build.rs` records. In the QR
/// rather than on the page.
const COMMIT: &str = env!("FLIPCTL_COMMIT");

/// What to call a component the installer wrote. Short, because it also names
/// the next-section key on Software Revisions.
fn part_label(name: &str) -> &'static str {
    match name {
        "u-boot" => "U-Boot",
        "rootfs" => "Root FS",
        "boot-menu" => "Boot menu",
        "recovery" => "Recovery",
        "mcu-firmware" => "MCU",
        _ => "Install",
    }
}

/// A build's number and when, to the minute: `#23 2026-10-10 02:19`.
fn build_text(build: &sysinfo::Installed) -> String {
    let when: String = build.built.replacen('T', " ", 1).chars().take(16).collect();
    let number = build.number.map(|n| format!("#{n}")).unwrap_or_default();
    format!("{number} {when}").trim().to_string()
}

/// What the machine was installed from, each build with its label and what to
/// say about it: the bundle, by its channel, or each component of a custom install.
fn builds(install: &sysinfo::Install) -> Vec<(&'static str, String, &sysinfo::Installed)> {
    match &install.bundle {
        Some(b) => {
            vec![("Bundle", format!("{} {}", b.name, build_text(b)).trim().to_string(), b)]
        }
        None => install.parts.iter().map(|p| (part_label(&p.name), build_text(p), p)).collect(),
    }
}

/// What an update put on a part: the update directory's version, or the build's
/// number off the build server.
fn update_version(u: &sysinfo::Installed) -> String {
    if u.version.is_empty() {
        u.number.map(|n| format!("#{n}")).unwrap_or_default()
    } else {
        u.version.clone()
    }
}

/// How the machine was installed, under Installed: a bundle by its number, or a
/// custom install followed by the number of each build in it. `current`, the
/// running profile and its build, goes after the install type, before the builds.
/// Then what has been updated since, each part's latest. The dates are on
/// Software Revisions.
fn install_rows(install: &sysinfo::Install, current: Vec<DetailRow>) -> Vec<DetailRow> {
    let number = |b: &sysinfo::Installed| b.number.map(|n| format!("#{n}")).unwrap_or_default();
    let mut out: Vec<DetailRow> = match &install.bundle {
        Some(b) => std::iter::once(row("Install Type", format!("Bundle {}", number(b)).trim()))
            .chain(current)
            .collect(),
        None if install.parts.is_empty() => current,
        None => std::iter::once(row("Install Type", "Custom"))
            .chain(current)
            .chain(install.parts.iter().map(|p| row(part_label(&p.name), &number(p))))
            .collect(),
    };
    if !install.updates.is_empty() {
        out.push(row("Updated", ""));
        for u in &install.updates {
            out.extend(long(part_label(&u.name), &update_version(u)));
        }
    }
    out
}

/// Software Revisions: what each installed build was made from, a section per
/// build, its sources as a table. A hash is cut to the right column's width, the
/// QR carries them whole.
fn revisions_table(install: &sysinfo::Install) -> Vec<(&'static str, Vec<(DetailRow, String)>)> {
    let mut sections: Vec<_> = builds(install)
        .into_iter()
        .map(|(label, summary, build)| {
            let mut out: Vec<_> =
                long(label, &summary).into_iter().map(|r| (r, String::new())).collect();
            for s in &build.sources {
                out.extend(table_row(&s.codebase, &s.branch, &s.revision));
            }
            (label, out)
        })
        .collect();
    // Every update in one section: a build off the build server with its sources,
    // a version of the update directory with its channel and file's hash.
    let mut out = Vec::new();
    for u in &install.updates {
        let summary = if u.version.is_empty() { build_text(u) } else { u.version.clone() };
        out.extend(long(part_label(&u.name), &summary).into_iter().map(|r| (r, String::new())));
        if !u.channel.is_empty() {
            out.push((row("Channel", &u.channel), String::new()));
            out.extend(table_row("sha256", "", &u.sha256));
        }
        for s in &u.sources {
            out.extend(table_row(&s.codebase, &s.branch, &s.revision));
        }
    }
    if !out.is_empty() {
        // The section's first row is its title, which no one update is.
        out.insert(0, (row("Updated", ""), String::new()));
        sections.push(("Updated", out));
    }
    sections
}

/// Software Revisions' sections, rows alone.
fn revisions_sections(install: &sysinfo::Install) -> Vec<(&'static str, Vec<DetailRow>)> {
    revisions_table(install)
        .into_iter()
        .map(|(label, rows)| (label, rows.into_iter().map(|(r, _)| r).collect()))
        .collect()
}

/// Software Revisions' right column, in step with `joined(revisions_sections(..))`:
/// nothing for the divider between two sections.
fn revisions_asides(install: &sysinfo::Install) -> Vec<String> {
    let mut out = Vec::new();
    for (i, (_, rows)) in revisions_table(install).into_iter().enumerate() {
        if i > 0 {
            out.push(String::new());
        }
        out.extend(rows.into_iter().map(|(_, aside)| aside));
    }
    out
}

/// Software Revisions as QR text: every build and every source, hashes whole.
fn revisions_qr(install: &sysinfo::Install) -> Vec<String> {
    let mut out = Vec::new();
    for (label, summary, build) in builds(install) {
        out.push(format!("{label}: {summary}"));
        out.extend(
            build.sources.iter().map(|s| format!("{} {} {}", s.codebase, s.branch, s.revision)),
        );
    }
    for u in &install.updates {
        let label = part_label(&u.name);
        if u.version.is_empty() {
            out.push(format!("{label} update: {}", build_text(u)));
        } else {
            out.push(format!("{label} update: {} {} {}", u.channel, u.version, u.sha256));
        }
        out.extend(u.sources.iter().map(|s| format!("{} {} {}", s.codebase, s.branch, s.revision)));
    }
    out
}

/// What the machine is, what it runs, its storage, its radios and their
/// addresses, and how long it has been up. Long, so it scrolls.
fn system_sections(s: &System) -> Vec<(&'static str, Vec<DetailRow>)> {
    let mut sections = Vec::new();
    let mut out = Vec::new();
    for (label, value) in [
        ("Model", s.model.as_str()),
        ("Hostname", &s.hostname),
        ("SoC", &s.soc),
        ("CPU", &s.cpu),
        ("CPU Serial", &s.serial),
    ] {
        out.extend(long(label, value));
    }
    out.push(row("Memory", &sysinfo::memory_text(s.mem_used, s.mem_total)));
    sections.push(("Device", std::mem::take(&mut out)));
    if let Some(m) = &s.mcu {
        for (label, value) in [("MCU", &m.version), ("Slot", &m.slot), ("Boot", &m.boot)] {
            out.extend(long(label, value));
        }
        sections.push(("MCU", std::mem::take(&mut out)));
    }
    out.extend(long("OS", &s.os));
    for (label, value) in [("Profile", s.profile.as_str()), ("Installed", &s.installed)] {
        out.extend(long(label, value));
    }
    let build = if s.build.is_empty() { String::new() } else { format!("#{}", s.build) };
    let current = long("Current Profile", format!("{} {build}", s.profile).trim());
    out.extend(install_rows(&s.install, current));
    out.extend(long("Kernel", &s.kernel));
    sections.push(("Software", std::mem::take(&mut out)));
    if let Some(u) = &s.ufs {
        for (label, value) in [
            ("UFS", u.name.as_str()),
            ("Size", &u.size),
            ("Version", &u.version),
            ("Link", &u.link),
            ("Life Used", &u.life),
            ("Health", &u.health),
        ] {
            out.extend(long(label, value));
        }
        sections.push(("UFS", std::mem::take(&mut out)));
    }
    match &s.sd {
        Some(c) => {
            for (label, value) in
                [("SD Card", c.name.as_str()), ("SD Size", &c.size), ("SD Type", &c.kind)]
            {
                out.extend(long(label, value));
            }
            let r = &c.ratings;
            for (label, value) in [
                ("SD Speed Class", &r.speed),
                ("SD UHS Grade", &r.uhs),
                ("SD Video Class", &r.video),
                ("SD App Class", &r.app),
            ] {
                if !value.is_empty() {
                    out.extend(long(label, value));
                }
            }
            // Only there when sudo answered: it asks the card, not sysfs.
            let w = &c.switch;
            if !w.speeds.is_empty() {
                for (label, value) in [
                    ("SD Speeds", &w.speeds),
                    ("SD Power Limit", &w.power),
                    ("SD Current", &w.current),
                    ("SD Commands", &w.commands),
                ] {
                    out.extend(long(label, value));
                }
            }
            for (label, value) in [
                ("SD Spec", &c.spec),
                ("SD Allocation Unit", &c.au),
                ("SD Perf", &c.perf),
                ("SD Discard", &c.discard),
                ("SD Made", &c.made),
                ("SD Serial", &c.serial),
                ("SD OEM", &c.oem),
                ("SD Rev", &c.rev),
            ] {
                out.extend(long(label, value));
            }
            if c.sduc {
                out.push(row("SD Boot", "no (SDUC)"));
            }
            if c.locked {
                out.push(row("SD Lock", "write-protected"));
            }
        }
        None => out.push(row("SD Card", "none")),
    }
    sections.push(("SD", std::mem::take(&mut out)));
    if let Some(p) = &s.pack {
        let b = battery(p);
        for (label, value) in [
            ("Battery", b.what),
            ("Capacity", b.capacity),
            ("Cycles", b.cycles),
            ("Batt Health", b.health),
        ] {
            out.extend(long(label, &value));
        }
        sections.push(("Battery", std::mem::take(&mut out)));
    }
    for (kind, what) in &s.radios {
        out.extend(long(kind, what));
    }
    sections.push(("Radios", std::mem::take(&mut out)));
    for (what, address) in &s.macs {
        out.extend(long(&format!("{what} MAC"), address));
    }
    sections.push(("MACs", std::mem::take(&mut out)));
    // Radios and addresses are pushed whether or not they found anything, and an
    // empty section is dropped below: a divider between nothing and nothing is a
    // line with no reason.
    out.extend(long("Uptime", &s.uptime));
    sections.push(("Uptime", out));
    sections.retain(|(_, rows)| !rows.is_empty());
    sections
}

/// The pack, as the page and its QR code both say it.
struct BatteryText {
    what: String,
    capacity: String,
    cycles: String,
    health: String,
}

fn battery(p: &sysinfo::Pack) -> BatteryText {
    let mah = |ua: u64| ua / 1000;
    let capacity = match (p.full, p.design) {
        (Some(f), Some(d)) => format!("{}/{} mAh", mah(f), mah(d)),
        _ => String::new(),
    };
    // How much of its design capacity the pack still holds, which is its wear.
    let worn = match (p.full, p.design) {
        (Some(f), Some(d)) if d > 0 => format!(" ({}%)", f * 100 / d),
        _ => String::new(),
    };
    let charge = p.capacity.map(|c| format!("{c}%")).unwrap_or_default();
    let mut what = [p.technology.as_str(), &charge]
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if !p.status.is_empty() {
        what = format!("{what} ({})", p.status.to_lowercase());
    }
    BatteryText {
        what,
        capacity,
        cycles: p.cycles.map_or(String::new(), |c| c.to_string()),
        health: format!("{}{worn}", p.health).trim().to_string(),
    }
}

/// What the page's QR code carries: less than the page, so the code can afford
/// the error correction its icon costs. Identity, software, the UFS, the pack and
/// the addresses; the SD card, radios and anything that changes by the minute
/// stay on the screen.
fn system_qr(s: &System) -> Vec<String> {
    let dash = |v: &str| if v.is_empty() { "-".to_string() } else { v.to_string() };
    let mut out: Vec<(String, String)> = vec![
        ("Model".into(), s.model.clone()),
        ("Host".into(), s.hostname.clone()),
        ("SoC".into(), s.soc.clone()),
        ("CPU".into(), s.cpu.clone()),
        ("CPU Serial".into(), s.serial.clone()),
        ("Memory".into(), sysinfo::installed_text(s.mem_total)),
    ];
    if let Some(m) = &s.mcu {
        out.extend([
            ("MCU".into(), m.version.clone()),
            ("MCU Slot".into(), m.slot.clone()),
            ("MCU Boot".into(), m.boot.clone()),
        ]);
    }
    out.extend([
        ("OS".into(), s.os.clone()),
        ("Profile".into(), s.profile.clone()),
        ("Kernel".into(), s.kernel.clone()),
        ("flipctl".into(), COMMIT.into()),
    ]);
    // The builds and not their sources: those are a line of ninety characters
    // each, and the code has to stay small enough for the panel to show.
    out.extend(builds(&s.install).into_iter().map(|(k, v, _)| (k.into(), v)));
    if let Some(u) = &s.ufs {
        out.extend([
            ("UFS".into(), u.name.clone()),
            ("Size".into(), u.size.clone()),
            ("Version".into(), u.version.clone()),
            ("Link".into(), u.link.clone()),
            ("Life Used".into(), u.life.clone()),
            ("Health".into(), u.health.clone()),
        ]);
    }
    if let Some(p) = &s.pack {
        let b = battery(p);
        out.extend([
            ("Battery".into(), b.what),
            ("Capacity".into(), b.capacity),
            ("Cycles".into(), b.cycles),
            ("Health".into(), b.health),
        ]);
    }
    out.extend(s.macs.iter().map(|(what, address)| (format!("{what} MAC"), address.clone())));
    out.into_iter().map(|(k, v)| format!("{k}: {}", dash(&v))).collect()
}

/// The page: its sections, a divider between each.
fn system_rows(s: &System) -> Vec<DetailRow> {
    joined(system_sections(s))
}

/// Sections as one page, a divider between each.
fn joined(sections: Vec<(&'static str, Vec<DetailRow>)>) -> Vec<DetailRow> {
    let mut out = Vec::new();
    for (i, (_, mut rows)) in sections.into_iter().enumerate() {
        if i > 0 {
            out.push(divider());
        }
        if let Some(first) = rows.first_mut() {
            headed(first);
        }
        out.extend(rows);
    }
    out
}

/// The first row of a section, its label in the bold face so the section reads
/// by its name. Left plain when the bold label would run into the value.
fn headed(first: &mut DetailRow) {
    use flipper_ui::font::{ROW, ROW_ACTIVE};
    use flipper_ui::theme::metric::MARGIN_H;
    let room = i32::from(flipper_ui::PANEL_W) - 2 * MARGIN_H;
    let label = i32::from(ROW_ACTIVE.text_width(&first.label));
    let value = i32::from(ROW.text_width(&first.value));
    if first.kind == 0 && label + MARGIN_H + value <= room {
        first.kind = 5;
    }
}

/// Where the next-section key goes and what it says: the first row of the next
/// section below the top of the screen, by name, or the top from the last one.
/// Clamped to the last full screen, so a short last section is reached and not
/// passed, and the sections sharing that screen are skipped together.
pub fn next_stop(sections: &[(&'static str, usize)], offset: i32) -> (i32, &'static str) {
    let total = sections.iter().map(|(_, n)| n).sum::<usize>() + sections.len().saturating_sub(1);
    let last = (total as i32 - flipper_ui::theme::count::DETAIL_VISIBLE_ROWS).max(0);
    let mut start = 0i32;
    for (i, (name, rows)) in sections.iter().enumerate() {
        if i > 0 && start.min(last) > offset {
            return (start.min(last), name);
        }
        start += *rows as i32 + 1;
    }
    (0, "Top")
}

/// Both disks: the machine's own storage, then the SD card.
fn disk_rows(d: &Disks) -> Vec<DetailRow> {
    let mut out = one_disk(d.internal_kind, &d.internal);
    out.push(divider());
    out.extend(one_disk("SD Card", &d.sd));
    out
}

/// power.js: status and time left, the capacity bar, then the electricals.
fn battery_rows(b: &Battery) -> Vec<DetailRow> {
    if !b.available {
        return vec![row("Battery", "Not found")];
    }
    let charging = b.status == "Charging";
    let full = b.status == "Full";
    // The prototype shows time-to-full while charging and time-to-empty while
    // discharging, and nothing at all when full.
    let left = if charging {
        b.time_to_full
    } else if full {
        None
    } else {
        b.time_to_empty
    };
    let time = match left {
        Some(_) => format!("{} left", sysinfo::fmt_time(left)),
        None => String::new(),
    };
    let cap = b.capacity.unwrap_or(0);

    let mut out = vec![row(&b.status, &time), gauge(&format!("{cap}%"), cap), divider()];
    out.push(row(
        "Charge",
        &match (b.charge_now, b.charge_full) {
            (Some(n), Some(f)) => format!("{n:.3}/{f:.3} Ah"),
            _ => "--".into(),
        },
    ));
    out.push(row("Voltage", &b.voltage.map_or("--".into(), |v| format!("{v:.3} V"))));
    out.push(row("Current", &b.current.map_or("--".into(), |v| format!("{v:.3} A"))));
    out.push(row("Power", &b.power.map_or("-- W".into(), |v| format!("{v:.3} W"))));
    if let Some(t) = b.temp {
        // sysfs reports tenths of a degree.
        out.push(row("Temp", &format!("{:.1} C", t as f32 / 10.0)));
    }
    out
}

/// The Ethernet page's cards, formatted the way the prototype's tab expects
/// them: already-rendered strings, so the component does no arithmetic.
pub fn eth_links(ifaces: &[flipper_ui::sysinfo::Iface]) -> Vec<flipper_ui::ui::EthLink> {
    ifaces
        .iter()
        .map(|i| flipper_ui::ui::EthLink {
            name: sysinfo::iface_display_name(&i.name).as_str().into(),
            connected: i.connected,
            ipv4: i.ipv4.first().map_or("", |s| s.as_str()).into(),
            ipv6: i.ipv6.first().map_or("", |s| s.as_str()).into(),
            speed: sysinfo::format_speed(i.speed).as_str().into(),
            rx: if i.connected { sysinfo::format_bytes(i.rx_bytes) } else { String::new() }
                .as_str()
                .into(),
            tx: if i.connected { sysinfo::format_bytes(i.tx_bytes) } else { String::new() }
                .as_str()
                .into(),
            method: sysinfo::format_method(&i.method).as_str().into(),
        })
        .collect()
}

/// One row of the dump. Kinds are documented on EthDetailRow.
fn drow(kind: i32, label: &str, value: &str) -> flipper_ui::ui::EthDetailRow {
    flipper_ui::ui::EthDetailRow {
        kind,
        top: 0.0,
        label: label.into(),
        value: value.into(),
        speed: "".into(),
        rx: "".into(),
        tx: "".into(),
    }
}

/// A section: written inline when it has one entry, as a header plus indented
/// entries when it has more. The single-entry case is the common one for an
/// address, and inlining it avoids a tabulation break for nothing.
fn push_list(out: &mut Vec<flipper_ui::ui::EthDetailRow>, label: &str, items: &[String]) {
    match items {
        [] => {}
        [only] => out.push(drow(2, label, only)),
        many => {
            out.push(drow(3, label, ""));
            out.extend(many.iter().map(|item| drow(4, "", item)));
        }
    }
}

/// The verbose dump for one interface, from `buildDetailRows`.
///
/// Section order is the prototype's: identity, link stats, addressing method,
/// IPv4, IPv6, DNS, each behind a rule and each omitted when it has nothing to
/// say.
///
/// Returns the rows with their own y already filled in, and the total height:
/// the renderer cannot accumulate across a loop, and the caller needs the total
/// for the scroll limit anyway.
pub fn eth_detail(iface: &sysinfo::Iface) -> (Vec<flipper_ui::ui::EthDetailRow>, f32) {
    use flipper_ui::theme::metric::{ETH_MODAL_DIVIDER_H, ETH_MODAL_LINE_H};

    let mut out = Vec::new();
    // The prototype cleans NetworkManager's state string; sysfs gives the plain
    // word already.
    let state = if iface.connected { "Connected" } else { "Disconnected" };
    out.push(drow(0, &format!("{}  {}", sysinfo::iface_display_name(&iface.name), state), ""));

    let speed = sysinfo::format_speed(iface.speed);
    if !speed.is_empty() || iface.rx_bytes > 0 || iface.tx_bytes > 0 {
        out.push(drow(1, "", ""));
        out.push(flipper_ui::ui::EthDetailRow {
            speed: speed.as_str().into(),
            rx: sysinfo::format_bytes(iface.rx_bytes).as_str().into(),
            tx: sysinfo::format_bytes(iface.tx_bytes).as_str().into(),
            ..drow(5, "", "")
        });
    }

    let method = sysinfo::format_method(&iface.method);
    if !method.is_empty() {
        out.push(drow(1, "", ""));
        out.push(drow(2, "Method:", &method));
    }

    if !iface.ipv4.is_empty() || !iface.gateway.is_empty() {
        out.push(drow(1, "", ""));
        push_list(&mut out, "IPv4:", &iface.ipv4);
        if !iface.gateway.is_empty() {
            out.push(drow(2, "Gateway4:", &iface.gateway));
        }
    }
    if !iface.ipv6.is_empty() {
        out.push(drow(1, "", ""));
        push_list(&mut out, "IPv6:", &iface.ipv6);
    }
    if !iface.dns.is_empty() {
        out.push(drow(1, "", ""));
        push_list(&mut out, "DNS:", &iface.dns);
    }

    let mut top = 0.0f32;
    for row in &mut out {
        row.top = top;
        top += if row.kind == 1 { ETH_MODAL_DIVIDER_H as f32 } else { ETH_MODAL_LINE_H as f32 };
    }
    (out, top)
}

/// What the screen shows: the version with its chevrons, the channel, a rule, and
/// then either the build's facts or how the update is getting on.
///
/// While an update runs the version is shown plain, not between chevrons: the
/// download already has its URL, and a row that invited a change it could not make
/// would be a lie.
fn update_rows(u: &UpdateScreen, applying: &Applying) -> Vec<DetailRow> {
    if u.loading() {
        return vec![text("Checking the build server...")];
    }
    let builds = match u.on_channel() {
        Ok(builds) => builds,
        Err(why) => {
            let mut out = vec![no_version(), row("Channel", &u.channel_label()), divider()];
            out.extend(wrapped(&why));
            return out;
        }
    };
    let Some(image) = builds.get(u.at) else {
        let none = format!("no {} build to install", u.channel_label());
        return vec![no_version(), row("Channel", &u.channel_label()), divider(), text(&none)];
    };
    let version = if *applying == Applying::No {
        chevron("Version", &image.version)
    } else {
        row("Version", &image.version)
    };
    let mut out = vec![version, row("Channel", &u.channel_label()), divider()];
    match applying {
        Applying::Fetching(so_far, total) => {
            let got = update::megabytes(*so_far);
            let said =
                if *total > 0 { format!("{got} of {}", update::megabytes(*total)) } else { got };
            out.push(row("Downloading", &said));
            out.push(text("Do not power off"));
        }
        Applying::Booting => {
            out.push(row("Starting the installer", ""));
            out.push(text("Do not power off"));
        }
        Applying::Failed(e) => {
            out.push(row("Install failed", ""));
            out.extend(wrapped(e));
        }
        Applying::No => {
            if !image.revision.is_empty() {
                out.push(row("Commit", image.short()));
            }
            if image.bytes > 0 {
                out.push(row("Size", &update::megabytes(image.bytes)));
            }
            out.push(text("Reboots into the installer"));
        }
    }
    out
}

/// The Version row of a channel with nothing to offer, kept so that Channel does
/// not move when the channel changes.
fn no_version() -> DetailRow {
    dim("Version", "-")
}

fn profile_rows(p: &ProfileScreen) -> Vec<DetailRow> {
    if p.loading() {
        return vec![text("Checking the build server...")];
    }
    let listing = match p.listing.borrow().clone() {
        Some(Ok(l)) => l,
        Some(Err(why)) => {
            let mut out = vec![row("Cannot check for updates", "")];
            out.extend(wrapped(&why));
            return out;
        }
        None => return Vec::new(),
    };
    // Profiles in two groups: those an update takes as they are, and the rest,
    // which a forced update takes too, dropping their changes.
    let (free, held): (Vec<_>, Vec<_>) =
        listing.profiles.iter().partition(|p| profile_update::updatable(&p.state));
    let mut out = Vec::new();
    for (heading, group) in [
        ("Updated automatically", &free),
        (if p.forced() { "Changes dropped" } else { "Blocked" }, &held),
    ] {
        if group.is_empty() {
            continue;
        }
        out.push(row(heading, ""));
        for profile in group {
            out.push(row(
                &format!("{} {}", boot::display_name(&profile.name), profile.build),
                profile_update::state_text(&profile.state),
            ));
        }
    }
    if let Some(kept) = listing.kept {
        out.push(row("Previous", &kept.to_string()));
    }
    for part in p.parts() {
        out.push(row(part.part.label(), &part.value()));
    }
    out.push(divider());
    match p.step.borrow().clone() {
        Some(Step::Working(pct, step)) => {
            out.push(row(&step, ""));
            out.push(gauge(&format!("{pct}%"), i32::from(pct)));
            out.push(text("Do not power off"));
        }
        Some(Step::Done(results)) => {
            out.push(row("Done", ""));
            out.extend(wrapped(&p.goal.borrow()));
            for said in &results {
                out.extend(wrapped(said));
            }
            out.push(text("Reboot to use it"));
        }
        Some(Step::Failed(e)) => {
            out.push(row("Update failed", ""));
            out.extend(wrapped(&e));
        }
        None if free.is_empty() && !p.forced() => {}
        None => {
            if p.forced() {
                let only = p.only_profile().map(|o| boot::display_name(&o.name));
                out.push(row("Profiles", only.as_deref().unwrap_or("All")));
            }
            match p.offers().get(p.at) {
                Some(offer) => {
                    out.push(chevron("Version", &offer.number.to_string()));
                    let channel = if p.forced() {
                        component::branch_label(&offer.branch)
                    } else {
                        p.channel_label()
                    };
                    out.push(row("Channel", &channel));
                    out.push(row("Download", &update::megabytes(offer.bytes)));
                    let going = p.going(&listing, offer);
                    let of = listing.profiles.len();
                    out.push(text(&format!("Updates {going} of {of} profiles")));
                    if p.forced() && p.modified() {
                        out.push(text("Package and system changes are dropped"));
                        out.push(text("These keep a copy to go back to"));
                    }
                }
                None if p.forced() => out.push(text("no build for these profiles")),
                None => {
                    out.push(no_version());
                    let label = p.channel_label();
                    out.push(row("Channel", &label));
                    let none = if p.channels.borrow().is_empty() {
                        "the update server did not answer".to_string()
                    } else {
                        format!("no newer {label} build")
                    };
                    out.push(text(&none));
                }
            }
        }
    }
    out
}

/// The detail screen that is open, and where it is scrolled to.
pub(crate) struct Page {
    /// The open detail screen and its poller, or None on a menu. Dropping this is
    /// the equivalent of the prototype's `exit()`: the polling thread stops.
    pub(crate) live: Option<Live>,
    pub(crate) offset: i32,
    /// Whether the detail page is showing as its QR code.
    pub(crate) qr: bool,
    /// System info while Software Revisions is open over it, with where it was
    /// scrolled to. Kept rather than reopened, so its poller stays warm and Back
    /// lands on the same line.
    pub(crate) parked: Option<(Live, i32)>,
    /// The Ethernet page's selected card, and its open dump.
    pub(crate) eth_selected: i32,
    pub(crate) eth_open: bool,
    pub(crate) eth_scroll: f32,
    pub(crate) eth_content_h: f32,
    /// Set when a key moved the scroll, so the rows are rebuilt on the next frame
    /// even though the poller has nothing new.
    pub(crate) dirty: bool,
    pub(crate) applying: Applying,
    pub(crate) apply_rx: Option<std::sync::mpsc::Receiver<flipper_ui::update::Progress>>,
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// A detail screen owns its keys: up and down scroll, esc returns to
    /// the menu that opened it, and Update's run key starts the update.
    pub(crate) fn ethernet_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let Some(Live::Ethernet(w)) = self.detail_page.live.as_ref() else {
            return Key::Passed;
        };
        let ifaces = w.get();
        let count = ifaces.len() as i32;
        // The dump owns every key while it is open, and scrolls a row at a
        // time rather than a pixel: landing between rows would clip the
        // text at both ends of the viewport.
        if self.detail_page.eth_open {
            let step = flipper_ui::theme::metric::ETH_MODAL_LINE_H as f32;
            let max = (self.detail_page.eth_content_h
                - (flipper_ui::theme::metric::ETH_MODAL_H
                    - 2 * flipper_ui::theme::metric::ETH_MODAL_PAD_Y) as f32)
                .max(0.0);
            match event.key {
                FlipperKey::Down => {
                    self.detail_page.eth_scroll = (self.detail_page.eth_scroll + step).min(max);
                    self.detail_page.dirty = true;
                }
                FlipperKey::Up => {
                    self.detail_page.eth_scroll = (self.detail_page.eth_scroll - step).max(0.0);
                    self.detail_page.dirty = true;
                }
                FlipperKey::Escape | FlipperKey::Back => {
                    self.detail_page.eth_open = false;
                    self.detail_page.eth_scroll = 0.0;
                    self.detail_page.dirty = true;
                }
                _ => {}
            }
            return Key::Taken;
        }
        match event.key {
            FlipperKey::Down if count > 0 => {
                self.detail_page.eth_selected =
                    (self.detail_page.eth_selected + 1).rem_euclid(count);
                self.detail_page.dirty = true;
            }
            FlipperKey::Up if count > 0 => {
                self.detail_page.eth_selected =
                    (self.detail_page.eth_selected - 1).rem_euclid(count);
                self.detail_page.dirty = true;
            }
            // Only a connected card opens: a disconnected one has nothing
            // to show, which is also why its chevron is suppressed.
            FlipperKey::Ok | FlipperKey::Run => {
                if ifaces.get(self.detail_page.eth_selected as usize).is_some_and(|i| i.connected) {
                    self.detail_page.eth_open = true;
                    self.detail_page.eth_scroll = 0.0;
                    self.detail_page.dirty = true;
                }
            }
            FlipperKey::Escape | FlipperKey::Back => {
                self.press.soft(FlipperKey::Escape, 0, Instant::now() + self.flash);
            }
            _ => {}
        }
        Key::Taken
    }

    /// A detail screen's keys: the modem's main page, Update's unlock taps, and the
    /// rows of any page.
    pub(crate) fn detail_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        // The 5G Modem app's main page: a cursor over its four items, Ok to open
        // or throw the one it is on, and its own soft keys. Its pages are rows on
        // the detail screen and take the keys below like any other.
        if let Some(Live::Modem(m)) =
            self.detail_page.live.as_mut().filter(|l| l.modem_main().is_some())
        {
            let count = m.items().len();
            let buttons = m.buttons();
            match event.key {
                FlipperKey::Down if count > 0 => {
                    m.selected = (m.selected + 1) % count;
                    self.detail_page.dirty = true;
                }
                FlipperKey::Up if count > 0 => {
                    m.selected = (m.selected + count - 1) % count;
                    self.detail_page.dirty = true;
                }
                FlipperKey::Ok if count > 0 => {
                    self.press.row(FlipperKey::Ok, Instant::now() + self.flash)
                }
                FlipperKey::Escape | FlipperKey::Back => {
                    self.press.soft(FlipperKey::Escape, 0, Instant::now() + self.flash)
                }
                FlipperKey::View if !buttons[1].is_empty() => {
                    self.press.soft(FlipperKey::View, 1, Instant::now() + self.flash)
                }
                FlipperKey::Edit if !buttons[3].is_empty() => {
                    self.press.soft(FlipperKey::Edit, 3, Instant::now() + self.flash)
                }
                _ => {}
            }
            return Key::Taken;
        }

        // Five PTT taps on Reinstall add the build server's dev builds.
        if let Some(Live::Update(u)) =
            self.detail_page.live.as_mut().filter(|_| !self.detail_page.qr)
        {
            if event.key != FlipperKey::Ptt {
                u.reset_taps();
            } else if event.down
                && self.detail_page.applying == Applying::No
                && u.ptt(Instant::now())
            {
                eprintln!("action         reinstall unlocked for build server builds");
                self.detail_page.dirty = true;
            }
        }
        if let Some(open) = self.detail_page.live.as_ref() {
            // The code covers the page, so only the key that closes it does
            // anything while it is up.
            if self.detail_page.qr {
                if matches!(event.key, FlipperKey::Escape | FlipperKey::Back) {
                    self.press.soft(FlipperKey::Escape, 0, Instant::now() + self.flash);
                }
                return Key::Taken;
            }
            let total = open.rows(&self.detail_page.applying).len() as i32;
            let max = (total - flipper_ui::theme::count::DETAIL_VISIBLE_ROWS).max(0);
            if let Live::Profile(p) = open {
                if event.key != FlipperKey::Ptt {
                    p.reset_taps();
                } else if event.down && p.ptt(Instant::now()) {
                    eprintln!("action         profile update unlocked for --force");
                    self.detail_page.dirty = true;
                }
            }
            match event.key {
                FlipperKey::Down => {
                    self.detail_page.offset = (self.detail_page.offset + 1).min(max);
                    self.detail_page.dirty = true;
                }
                FlipperKey::Up => {
                    self.detail_page.offset = (self.detail_page.offset - 1).max(0);
                    self.detail_page.dirty = true;
                }
                // A page's action row, while it is on screen: the SIM switch.
                FlipperKey::Ok
                    if open.selected_row() >= 0
                        && self.detail_page.offset <= open.selected_row() =>
                {
                    self.press.row(FlipperKey::Ok, Instant::now() + self.flash);
                }
                FlipperKey::Run | FlipperKey::Ok
                    if !open.buttons(&self.detail_page.applying, self.detail_page.offset)[4]
                        .is_empty() =>
                {
                    self.press.soft(FlipperKey::Run, 4, Instant::now() + self.flash);
                }
                FlipperKey::Escape | FlipperKey::Back => {
                    self.press.soft(FlipperKey::Escape, 0, Instant::now() + self.flash);
                }
                // An adjustable row, acted on here rather than after a flash:
                // nothing is being opened, so the chevron blinks and the value
                // moves at once, as the Wi-Fi page's toggle does. A detail
                // screen has no cursor, so these reach the one row that takes
                // them wherever they are pressed.
                FlipperKey::View
                    if !open.buttons(&self.detail_page.applying, self.detail_page.offset)[1]
                        .is_empty() =>
                {
                    self.press.soft(FlipperKey::View, 1, Instant::now() + self.flash);
                }
                FlipperKey::Edit
                    if !open.buttons(&self.detail_page.applying, self.detail_page.offset)[3]
                        .is_empty() =>
                {
                    self.press.soft(FlipperKey::Edit, 3, Instant::now() + self.flash);
                }
                FlipperKey::Left | FlipperKey::Right => {
                    let forward = event.key == FlipperKey::Right;
                    if self.detail_page.live.as_mut().is_some_and(|l| l.step_version(forward)) {
                        self.nav.arrow = Some((
                            if forward { 2 } else { 1 },
                            Instant::now() + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                        ));
                        self.detail_page.dirty = true;
                    }
                }
                _ => {}
            }
            return Key::Taken;
        }
        Key::Passed
    }

    /// A press on the modem page, once it has flashed.
    pub(crate) fn modem_act(&mut self, key: flipper_ui::FlipperKey) {
        use flipper_ui::modem::{Page, What};
        let (what, config, open) = match self.detail_page.live.as_ref() {
            Some(Live::Modem(m)) => {
                let items = m.items();
                (items.get(m.selected).copied(), !items.is_empty(), true)
            }
            _ => (None, false, false),
        };
        let next = match (key, what) {
            (FlipperKey::Escape, _) => None,
            (FlipperKey::Ok | FlipperKey::View, Some(What::Sim)) => Some(Page::Sim),
            (FlipperKey::View, Some(What::Radio)) => Some(Page::Device),
            (FlipperKey::Ok, Some(What::Signal)) => Some(Page::Signal),
            (FlipperKey::Ok, Some(What::Network)) => Some(Page::Network),
            // Only with a modem on screen, as buttons() shows it.
            (FlipperKey::Edit, _) if config => Some(Page::Config),
            // The radio switch: the M.2 slot's rfkill line, where there is
            // one. The screen follows from sysfs on the redraw.
            (FlipperKey::Ok, Some(What::Radio)) => {
                if let Some(Live::Modem(m)) = self.detail_page.live.as_ref() {
                    if m.has_switch() {
                        let block = !flipper_ui::modem_manager::m2_blocked();
                        let switched = if self.effects.allow(format!("modem radio blocked {block}"))
                        {
                            flipper_ui::modem_manager::set_m2_blocked(block)
                        } else {
                            Ok(())
                        };
                        match switched {
                            Ok(()) => {
                                eprintln!(
                                    "modem          radio {}",
                                    if block { "off" } else { "on" }
                                );
                                // Back on, it searches for a network afresh.
                                if let Some(dev) = (!block).then(|| m.physdev()).flatten() {
                                    m.switched();
                                    if self.effects.allow("modem reset") {
                                        flipper_ui::modem_manager::reset_after(
                                            &dev,
                                            flipper_ui::modem_manager::RADIO_SETTLE,
                                        );
                                    }
                                }
                            }
                            Err(e) => eprintln!("modem          radio switch: {e}"),
                        }
                        self.detail_page.dirty = true;
                    }
                }
                Some(Page::Main)
            }
            _ => Some(Page::Main),
        };
        match next {
            None => {
                self.detail_page.live = None;
                self.menu_again();
            }
            Some(Page::Main) => {}
            Some(page) if open => {
                if let Some(Live::Modem(m)) = self.detail_page.live.as_mut() {
                    m.page = page;
                }
                self.detail_page.offset = 0;
                let trail = menu::crumb(&self.nav.stack, &format!("5G Modem > {}", page.title()));
                self.screen.set_breadcrumb(trail.as_str().into());
                self.screen.set_screen(Screen::Detail);
                self.detail_page.dirty = true;
                eprintln!("modem          page {}", page.title());
            }
            Some(_) => {}
        }
    }

    /// A press on a detail or Ethernet page, once it has flashed.
    pub(crate) fn detail_act(&mut self, key: flipper_ui::FlipperKey) {
        match key {
            // Not while a profile update runs: it cannot be stopped, and
            // the screen is the only place its progress is shown.
            FlipperKey::Escape if matches!(&self.detail_page.live, Some(Live::Profile(p)) if p.busy()) =>
                {}
            // Back to the menu that opened this screen. Dropping the
            // watch stops its poller.
            FlipperKey::Escape if self.detail_page.qr => {
                self.detail_page.qr = false;
                self.detail_page.dirty = true;
            }
            // The switch, the 5G Modem app's SIM page's first line: asks
            // first, since the modem restarts and is gone for about a minute.
            FlipperKey::Ok
                if matches!(&self.detail_page.live, Some(Live::Modem(m))
                    if m.page == flipper_ui::modem::Page::Sim && !m.switching()) =>
            {
                if let Some(card) = match &self.detail_page.live {
                    Some(Live::Modem(m)) => m.card(),
                    _ => None,
                } {
                    self.modal.dialog = Some(Dialog {
                        lines: vec![
                            format!("Switch to {}?", card.other().name()),
                            "The modem restarts".into(),
                        ],
                        left: "Cancel",
                        right: "Switch",
                        act: DialogAct::SimSwitch,
                    });
                }
            }
            // A page of the 5G Modem app goes back to its main page.
            FlipperKey::Escape
                if matches!(&self.detail_page.live, Some(Live::Modem(m))
                    if m.page != flipper_ui::modem::Page::Main) =>
            {
                if let Some(Live::Modem(m)) = self.detail_page.live.as_mut() {
                    m.page = flipper_ui::modem::Page::Main;
                }
                let trail = menu::crumb(&self.nav.stack, menu::Detail::Modem.title());
                self.screen.set_breadcrumb(trail.as_str().into());
                self.screen.set_screen(Screen::Modem);
                self.detail_page.dirty = true;
            }
            FlipperKey::Escape if self.detail_page.parked.is_some() => {
                if let Some((system, offset)) = self.detail_page.parked.take() {
                    self.detail_page.live = Some(system);
                    self.detail_page.offset = offset;
                }
                let trail = menu::crumb(&self.nav.stack, menu::Detail::System.title());
                self.screen.set_breadcrumb(trail.as_str().into());
                self.detail_page.dirty = true;
            }
            FlipperKey::Escape => {
                self.detail_page.live = None;
                self.detail_page.eth_open = false;
                self.detail_page.eth_scroll = 0.0;
                self.menu_again();
            }
            FlipperKey::Edit
                if matches!(self.detail_page.live, Some(Live::System(_) | Live::Revisions(_))) =>
            {
                self.detail_page.qr = true;
                self.detail_page.dirty = true;
            }
            // Software Revisions, over System info, when there is a record
            // to show: the key is blank otherwise.
            FlipperKey::View
                if !self.detail_page.qr
                    && self.detail_page.live.as_ref().is_some_and(|l| {
                        l.buttons(&self.detail_page.applying, self.detail_page.offset)[1]
                            == "Revisions"
                    }) =>
            {
                // The record System info already read, rather than
                // asking for it again on this thread.
                let install = match &self.detail_page.live {
                    Some(Live::System(w)) => w.get().install,
                    _ => Default::default(),
                };
                if let Some(system) = self.detail_page.live.take() {
                    self.detail_page.parked = Some((system, self.detail_page.offset));
                }
                self.detail_page.live = Some(Live::Revisions(install));
                self.detail_page.offset = 0;
                let trail = menu::crumb(
                    &self.nav.stack,
                    &format!(
                        "{} > {}",
                        menu::Detail::System.title(),
                        menu::Detail::Revisions.title()
                    ),
                );
                self.screen.set_breadcrumb(trail.as_str().into());
                self.detail_page.dirty = true;
            }
            FlipperKey::Run
                if matches!(self.detail_page.live, Some(Live::System(_) | Live::Revisions(_))) =>
            {
                if let Some((at, _)) = self
                    .detail_page
                    .live
                    .as_ref()
                    .and_then(|l| l.next_stop(self.detail_page.offset))
                {
                    self.detail_page.offset = at;
                    self.detail_page.dirty = true;
                }
            }
            // Update, or once one has finished, Reboot into it.
            FlipperKey::Run if matches!(self.detail_page.live, Some(Live::Profile(_))) => {
                if let Some(Live::Profile(p)) = self.detail_page.live.as_ref() {
                    if matches!(p.finished(), Some(flipper_ui::profile_update::Step::Done(_))) {
                        eprintln!("action         reboot after profile update");
                        if self.effects.allow("reboot") {
                            flipper_ui::system::reboot();
                        }
                    } else if p.forced() {
                        if let Some(n) = p.chosen_number() {
                            self.modal.dialog =
                                Some(Dialog {
                                    lines: std::iter::once(format!("Force update to build {n}?"))
                                        .chain(p.modified().then(|| {
                                            "Package and system changes are dropped".into()
                                        }))
                                        .collect(),
                                    left: "Back",
                                    right: "Update",
                                    act: DialogAct::ForceUpdate,
                                });
                        }
                    } else if self.effects.allow("profile update") && p.start_update() {
                        eprintln!("action         profile update starting");
                        self.detail_page.dirty = true;
                    }
                }
            }
            // Rollback deletes the newer build, so it asks first.
            FlipperKey::Edit
                if self.detail_page.live.as_ref().is_some_and(|l| {
                    l.buttons(&self.detail_page.applying, self.detail_page.offset)[3] == "Rollback"
                }) =>
            {
                if let Some(kept) = match &self.detail_page.live {
                    Some(Live::Profile(p)) => p.kept(),
                    _ => None,
                } {
                    self.modal.dialog = Some(Dialog {
                        lines: vec![
                            format!("Go back to build {kept}?"),
                            "The current profile version will be deleted".into(),
                        ],
                        left: "Back",
                        right: "Rollback",
                        act: DialogAct::Rollback,
                    });
                }
            }
            FlipperKey::Run => {
                if let Some(rx) = self
                    .detail_page
                    .live
                    .as_ref()
                    .filter(|_| self.effects.allow("component update"))
                    .and_then(|l| l.start_update())
                {
                    self.detail_page.applying = Applying::Fetching(0, 0);
                    self.detail_page.apply_rx = Some(rx);
                    eprintln!("action         update starting");
                }
            }
            // The channel, on the soft key its label sits over.
            FlipperKey::View => {
                if self.detail_page.live.as_mut().is_some_and(|l| l.step_channel()) {
                    self.detail_page.dirty = true;
                }
            }
            _ => {}
        }
    }

    /// An open detail page: repainted when its poller has something new or a key
    /// moved its scroll, and an update's progress.
    pub(crate) fn detail_tick(&mut self) {
        if let Some(Live::Ethernet(w)) = self.detail_page.live.as_ref() {
            if w.take_dirty() || self.detail_page.dirty {
                self.detail_page.dirty = false;
                let ifaces = w.get();
                self.detail_page.eth_selected =
                    self.detail_page.eth_selected.clamp(0, (ifaces.len() as i32 - 1).max(0));
                self.screen
                    .set_eth_links(slint::ModelRc::new(slint::VecModel::from(eth_links(&ifaces))));
                self.screen.set_eth_selected(self.detail_page.eth_selected);
                // The dump reads the page's own poll, so it stays live while open.
                let (rows, total) = match ifaces.get(self.detail_page.eth_selected as usize) {
                    Some(iface) if self.detail_page.eth_open => eth_detail(iface),
                    _ => (Vec::new(), 0.0),
                };
                self.detail_page.eth_content_h = total;
                self.screen.set_eth_detail_content_h(total);
                self.screen.set_eth_detail_offset(self.detail_page.eth_scroll);
                self.screen.set_eth_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
            }
        } else if let Some(m) = self.detail_page.live.as_ref().and_then(Live::modem_main) {
            if m.take_dirty() || self.detail_page.dirty {
                self.detail_page.dirty = false;
                apply_modem(&self.screen, m);
            }
        } else if let Some(open) = self.detail_page.live.as_ref() {
            if open.take_dirty() || self.detail_page.dirty {
                self.detail_page.dirty = false;
                let rows = open.rows(&self.detail_page.applying);
                let max =
                    (rows.len() as i32 - flipper_ui::theme::count::DETAIL_VISIBLE_ROWS).max(0);
                self.detail_page.offset = self.detail_page.offset.clamp(0, max);
                self.screen.set_detail_qr(if self.detail_page.qr {
                    open.qr_lines().and_then(|l| qr_image(&l)).unwrap_or_default()
                } else {
                    slint::Image::default()
                });
                self.screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
                self.screen.set_detail_selected(open.selected_row());
                self.screen.set_detail_asides(open.asides());
                self.screen.set_detail_offset(self.detail_page.offset);
                self.screen.set_detail_buttons(menu::labels(&if self.detail_page.qr {
                    ["", "", "", "", ""]
                } else {
                    open.buttons(&self.detail_page.applying, self.detail_page.offset)
                }));
                let (at_start, at_end) = open.chevron_ends();
                self.screen.set_detail_at_start(at_start);
                self.screen.set_detail_at_end(at_end);
            }
            if let Some(rx) = self.detail_page.apply_rx.as_ref() {
                // Every report the fetch thread has made since the last frame, so a
                // download that outruns the panel shows its newest number rather
                // than working through a queue one frame at a time.
                loop {
                    match rx.try_recv() {
                        Ok(flipper_ui::update::Progress::Fetching(so_far, total)) => {
                            self.detail_page.applying = Applying::Fetching(so_far, total);
                            self.detail_page.dirty = true;
                        }
                        // On disk. What follows is the kexec, which does not return.
                        Ok(flipper_ui::update::Progress::Ready(path)) => {
                            eprintln!("action         update fetched to {}", path.display());
                            self.detail_page.applying = Applying::Booting;
                            self.detail_page.dirty = true;
                        }
                        Ok(flipper_ui::update::Progress::Failed(e)) => {
                            eprintln!("action         update failed: {e}");
                            self.detail_page.applying = Applying::Failed(e);
                            self.detail_page.apply_rx = None;
                            self.detail_page.dirty = true;
                            break;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        // The thread is gone. On a real update this is the kexec
                        // having happened, and nothing after it runs.
                        Err(_) => {
                            self.detail_page.apply_rx = None;
                            break;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_ui::font::ROW;
    use flipper_ui::theme::metric::MARGIN_H;

    fn room() -> i32 {
        i32::from(flipper_ui::PANEL_W) - 2 * MARGIN_H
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
}

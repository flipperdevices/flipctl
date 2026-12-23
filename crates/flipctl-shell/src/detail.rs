//! The detail screens on the panel: what they read, their rows bound to the
//! window, the 5G Modem page and the QR code drawn, and the outcomes only the
//! shell can carry out. What the screens hold, show and do with a key is
//! `flipper_vmodel::detail`.

#[cfg(feature = "device")]
use crate::menu;
#[cfg(feature = "device")]
use crate::panel::Key;
use flipper_sys::component;
use flipper_sys::job::{Job, Poll};
use flipper_sys::modem_manager;
use flipper_sys::profile_update::{self, Listing, Step};
use flipper_sys::route_watch::RouteWatch;
use flipper_sys::source::Source;
use flipper_sys::sysinfo::{self, Battery, System};
use flipper_sys::update::{self, Image};
use flipper_sys::watch::Watch;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
pub use flipper_vmodel::detail::*;
use flipper_vmodel::menu::Detail;
use flipper_vmodel::screen::Fetch;
use std::time::{Duration, Instant};

/// What the open detail screen reads, run here and handed to its page: a poller
/// at the cadence of the screen's prototype scene, the reads the page asks for,
/// and the runs it starts. Dropping it stops them.
#[derive(Default)]
pub struct Feeds {
    /// The screen the poller reads for, `None` before the first.
    detail: Option<Detail>,
    poller: Poller,
    update_list: Option<Job<Answer<Vec<Image>>>>,
    update_builds: Option<Job<Answer<Vec<Image>>>>,
    profile_list: Option<Job<Answer<Listing>>>,
    profile_channels: Option<Job<Vec<component::DirChannel>>>,
    parts: Option<Job<component::Status>>,
    run: Option<Job<Step>>,
    apply: Option<Job<update::Progress>>,
}

#[derive(Default)]
enum Poller {
    #[default]
    None,
    System(Watch<System>),
    Ethernet(Watch<Vec<sysinfo::Iface>>),
    /// Not a `Watch`: the kernel says when a route changes, so there is nothing
    /// to poll. See `route_watch`. True until the table it opened with is fed.
    Routing(RouteWatch, bool),
    Disk(Watch<Disks>),
    Battery(Watch<Battery>),
    /// Not a poller: ModemManager says when something changes.
    Modem(ModemFeed),
    /// Software Revisions opened by itself: the installer's record, read once.
    Revisions(Option<Job<sysinfo::Install>>),
}

impl Feeds {
    /// Read for the page's screen, starting afresh when it is another or none.
    pub fn follow(&mut self, page: &Page) {
        let want = page.source();
        if want != self.detail {
            *self = Self {
                detail: want,
                poller: want.map_or(Poller::None, Poller::open),
                ..Self::default()
            };
        }
    }

    /// The loop's wait: the routing table's, which the kernel wakes.
    #[cfg(feature = "device")]
    pub fn source(&self) -> Option<&dyn Source> {
        match &self.poller {
            Poller::Routing(r, _) => Some(r),
            _ => None,
        }
    }

    /// Read the modems again on the next turn: something here changed them.
    #[cfg(feature = "device")]
    pub fn reread(&mut self) {
        if let Poller::Modem(m) = &mut self.poller {
            m.generation = None;
        }
    }

    /// A read the page asked for. A newer one of a kind replaces the one out.
    pub fn fetch(&mut self, fetch: Fetch) {
        match fetch {
            Fetch::UpdateList => {
                self.update_list = Some(Job::once("update-list", update::catalogue))
            }
            Fetch::UpdateBuilds => {
                self.update_builds =
                    Some(Job::once("update-builds", || update::builds(update::DEPTH)))
            }
            Fetch::ProfileList { all } => {
                self.profile_list =
                    Some(Job::once("profile-list", move || profile_update::list(all)))
            }
            Fetch::ProfileChannels => {
                self.profile_channels = Some(Job::once("profile-channels", || {
                    component::channels(&component::directory())
                }))
            }
            Fetch::Parts(source) => self.parts = Some(component::spawn_checks(source)),
            Fetch::WifiDetails(_) | Fetch::Catalogue => {}
        }
    }

    /// An update-profile run the page started.
    #[cfg(feature = "device")]
    pub fn run(&mut self, run: Run) {
        self.run = Some(Job::stream("profile-update", move |tell| {
            let mut say = |step| {
                tell.send(step);
            };
            match run {
                Run::Update { offer, force, only, parts } => {
                    profile_update::update_all(offer, force, only, parts, &mut say)
                }
                Run::Rollback => profile_update::rollback(&mut say),
            }
        }));
    }

    /// Fetch `image` and boot it, on a thread: a download is seconds and the panel
    /// has to keep drawing what it is doing.
    #[cfg(feature = "device")]
    pub fn apply(&mut self, image: Image) {
        self.apply = Some(Job::stream("update-fetch", move |tell| {
            update::install(&image, |p| {
                tell.send(p);
            })
        }));
    }

    /// Hand the page whatever has come in since the last turn.
    pub fn pump(&mut self, page: &mut Page) {
        match &mut self.poller {
            Poller::None => {}
            Poller::System(w) => fresh(w, page, |s| Reading::System(Box::new(s))),
            Poller::Ethernet(w) => fresh(w, page, Reading::Ethernet),
            Poller::Disk(w) => fresh(w, page, Reading::Disk),
            Poller::Battery(w) => fresh(w, page, Reading::Battery),
            Poller::Routing(r, first) => {
                if r.take_dirty() | std::mem::take(first) {
                    page.feed(Reading::Routing(r.get()));
                }
            }
            Poller::Revisions(job) => {
                if let Some(install) = answer(job, sysinfo::Install::default) {
                    page.feed(Reading::Revisions(install));
                }
            }
            Poller::Modem(m) => m.pump(page),
        }
        if let Some(r) = answer(&mut self.update_list, || Err("the server did not answer".into())) {
            page.feed(Reading::UpdateList(r));
        }
        if let Some(r) = answer(&mut self.update_builds, || Err("the server did not answer".into()))
        {
            page.feed(Reading::UpdateBuilds(r));
        }
        if let Some(r) =
            answer(&mut self.profile_list, || Err("update-profile did not answer".into()))
        {
            page.feed(Reading::ProfileList(r));
        }
        if let Some(r) = answer(&mut self.profile_channels, Vec::new) {
            page.feed(Reading::ProfileChannels(r));
        }
        if let Some(job) = &self.parts {
            for status in job.drain() {
                page.feed(Reading::Part(status));
            }
        }
        // Every report since the last frame, so a run or a download that outruns
        // the panel shows its newest rather than working through a queue.
        if let Some(job) = &self.run {
            let done = loop {
                match job.poll() {
                    Poll::Ready(step) => {
                        let end = !matches!(step, Step::Working(..));
                        page.feed(Reading::Step(step));
                        if end {
                            break true;
                        }
                    }
                    Poll::Pending => break false,
                    Poll::Lost => {
                        let lost = "update-profile stopped without a word";
                        page.feed(Reading::Step(Step::Failed(lost.into())));
                        break true;
                    }
                }
            };
            if done {
                self.run = None;
            }
        }
        if let Some(job) = &self.apply {
            let done = loop {
                match job.poll() {
                    Poll::Ready(p) => {
                        let failed = matches!(p, update::Progress::Failed(_));
                        page.feed(Reading::Progress(p));
                        if failed {
                            break true;
                        }
                    }
                    Poll::Pending => break false,
                    // The thread is gone. On a real update this is the kexec having
                    // happened, and nothing after it runs.
                    Poll::Lost => break true,
                }
            };
            if done {
                self.apply = None;
            }
        }
    }
}

impl Poller {
    fn open(which: Detail) -> Self {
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
                Poller::System(Watch::spawn(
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
            Detail::Ethernet => Poller::Ethernet(Watch::spawn(
                "watch-ethernet",
                Duration::from_secs(2),
                Vec::new(),
                sysinfo::ethernet,
            )),
            // routing.js polls every second. This does not poll at all:
            // rtnetlink announces a route changing, which is the only time the
            // table can differ, and the page then updates at once rather than
            // up to a second later.
            Detail::Routing => Poller::Routing(RouteWatch::open(), true),
            // diskspace.js fetches once on enter; a slow re-read costs nothing
            // and picks up a card inserted while the screen is open.
            Detail::Disk => Poller::Disk(Watch::spawn(
                "watch-disk",
                Duration::from_secs(5),
                Disks::default(),
                read_disks,
            )),
            // power.js polls every two seconds.
            Detail::Battery => Poller::Battery(Watch::spawn(
                "watch-battery",
                Duration::from_secs(2),
                Battery::default(),
                sysinfo::battery,
            )),
            Detail::Modem => Poller::Modem(ModemFeed::open()),
            Detail::Revisions => Poller::Revisions(Some(Job::once("revisions", sysinfo::install))),
            Detail::Update | Detail::Profile => Poller::None,
        }
    }
}

/// A watch's newest value, to the page when it changed.
fn fresh<T: Clone + PartialEq + Send + 'static>(
    w: &Watch<T>,
    page: &mut Page,
    reading: fn(T) -> Reading,
) {
    if w.take_dirty() {
        page.feed(reading(w.get()));
    }
}

/// A read's answer once it is in, or `lost`'s when its thread died without one.
fn answer<T>(job: &mut Option<Job<T>>, lost: impl FnOnce() -> T) -> Option<T> {
    let got = match job.as_ref()?.poll() {
        Poll::Ready(got) => got,
        Poll::Pending => return None,
        Poll::Lost => lost(),
    };
    *job = None;
    Some(got)
}

/// Both disks the Disk info screen shows, each found by what it is and then by its
/// largest partition. Not by what is mounted at `/`, nor by a fixed
/// `/dev/mmcblk0`: a board booted from its card, or one whose card is `mmcblk1`,
/// showed the card's numbers as the UFS and an empty eMMC as the card.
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

/// The 5G Modem app's reads: ModemManager's, which it says when they change, and
/// the data interface's counters, a second apart for the speed.
struct ModemFeed {
    /// Has ModemManager read the modems closely while the app is open.
    _focus: modem_manager::Focus,
    /// Held while the Signal page is open: the per-antenna readings.
    antennas: Option<modem_manager::AntennaFocus>,
    /// ModemManager's generation last read; `None` reads again on the next turn.
    generation: Option<u64>,
    /// When the counters were last read.
    counted: Option<Instant>,
}

impl ModemFeed {
    fn open() -> Self {
        Self { _focus: modem_manager::focus(), antennas: None, generation: None, counted: None }
    }

    fn pump(&mut self, page: &mut Page) {
        let Some(m) = page.modem() else { return };
        // The antennas are asked for only while the Signal page is the one open.
        if m.page == flipper_vmodel::modem::Page::Signal {
            self.antennas.get_or_insert_with(modem_manager::antenna_focus);
        } else {
            self.antennas = None;
        }
        let now = modem_manager::generation();
        if self.generation.replace(now) != Some(now) {
            let modems = modem_manager::modems();
            let mask = std::env::var_os("FLIPCTL_MASK_IDS").is_some();
            let all = modem_manager::ordered(&modems)
                .into_iter()
                .map(|(name, m)| (name, if mask { masked(m.clone()) } else { m.clone() }))
                .collect();
            page.feed(Reading::Modems(all, modem_manager::m2_blocked()));
            // A GPIO request, so only for the modem behind the selector.
            let behind = page.modem().is_some_and(|m| m.has_switch());
            page.feed(Reading::Card(behind.then(flipper_sys::simsel::read).flatten()));
        }
        let Some(iface) = page.modem().and_then(|m| m.data_iface()).map(str::to_owned) else {
            return;
        };
        if self.counted.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let read = |what: &str| {
            std::fs::read_to_string(format!("/sys/class/net/{iface}/statistics/{what}"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
        };
        if let (Some(rx), Some(tx)) = (read("rx_bytes"), read("tx_bytes")) {
            let at = Instant::now();
            self.counted = Some(at);
            page.feed(Reading::Counters(at, rx, tx));
        }
    }
}

/// The modem with what identifies it, the SIM and the connection replaced by
/// placeholders: for screenshots that go into public documentation. Set by
/// `FLIPCTL_MASK_IDS`, and only ever by hand.
fn masked(mut m: modem_manager::Modem) -> modem_manager::Modem {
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

/// The commit this flipctl was built from, which `build.rs` records. In the QR
/// rather than on the page.
pub const COMMIT: &str = env!("FLIPCTL_COMMIT");

/// Rows as detail.slint takes them.
pub fn detail_rows(rows: &[DetailRow]) -> slint::ModelRc<flipper_ui::ui::DetailRow> {
    let rows: Vec<flipper_ui::ui::DetailRow> = rows
        .iter()
        .map(|r| flipper_ui::ui::DetailRow {
            kind: r.kind,
            label: r.label.as_str().into(),
            value: r.value.as_str().into(),
            percent: r.percent,
            dim: r.dim,
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(rows))
}

/// Strings as a Slint model.
pub fn strings(list: &[String]) -> slint::ModelRc<slint::SharedString> {
    slint::ModelRc::new(slint::VecModel::from(
        list.iter().map(|s| slint::SharedString::from(s.as_str())).collect::<Vec<_>>(),
    ))
}

/// The Ethernet page's cards as ethernet.slint takes them.
pub fn eth_cards(links: &[EthLink]) -> slint::ModelRc<flipper_ui::ui::EthLink> {
    let links: Vec<flipper_ui::ui::EthLink> = links
        .iter()
        .map(|l| flipper_ui::ui::EthLink {
            name: l.name.as_str().into(),
            connected: l.connected,
            ipv4: l.ipv4.as_str().into(),
            ipv6: l.ipv6.as_str().into(),
            speed: l.speed.as_str().into(),
            rx: l.rx.as_str().into(),
            tx: l.tx.as_str().into(),
            method: l.method.as_str().into(),
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(links))
}

/// An interface's dump as ethernet.slint takes it.
#[cfg(feature = "device")]
pub fn eth_rows(rows: &[EthDetailRow]) -> slint::ModelRc<flipper_ui::ui::EthDetailRow> {
    let rows: Vec<flipper_ui::ui::EthDetailRow> = rows
        .iter()
        .map(|r| flipper_ui::ui::EthDetailRow {
            kind: r.kind,
            top: r.top,
            label: r.label.as_str().into(),
            value: r.value.as_str().into(),
            speed: r.speed.as_str().into(),
            rx: r.rx.as_str().into(),
            tx: r.tx.as_str().into(),
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(rows))
}

/// Put the 5G Modem app's main page on its screen.
pub fn apply_modem(screen: &flipper_ui::ui::Root, m: &ModemScreen) {
    use flipper_ui::ui::{ModemItem, ModemRun};
    use flipper_vmodel::modem::Tone;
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
        let signal = v.items.iter().position(|i| i.what == flipper_vmodel::modem::What::Signal);
        screen.set_modem_bars_item(signal.map_or(-1, |i| i as i32));
    }
    screen.set_modem_message(v.message.as_str().into());
    screen.set_modem_buttons(crate::menu::labels(&m.buttons()));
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

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// Open one of the detail screens from the menu row under the cursor.
    pub(crate) fn open_detail(&mut self, which: Detail) {
        // A `5G Modem` entry opens its own modem.
        let live = if which == Detail::Modem {
            Live::modem(self.menu.modem_key(&self.machine))
        } else {
            Live::open(which)
        };
        // Afresh even for the same screen: another modem's page is another modem.
        self.detail_feeds = Feeds::default();
        let first = self.detail_page.open(live);
        self.menu.leave();
        self.show_detail();
        eprintln!("detail         {}", which.title());
        self.run_all(first);
    }

    /// The open detail screen on its own face, under its trail: "> Settings >
    /// Battery Info", the prototype's stack-derived breadcrumb.
    pub(crate) fn show_detail(&mut self) {
        let Some(face) = self.detail_page.face() else { return };
        let trail = self.menu.crumb(&self.detail_page.leaf());
        self.screen.set_breadcrumb(trail.as_str().into());
        self.router.show(
            &self.screen,
            match face {
                Face::Ethernet => Screen::Ethernet,
                Face::Modem => Screen::Modem,
                Face::Rows => Screen::Detail,
            },
        );
    }

    /// The Ethernet page's keys.
    pub(crate) fn ethernet_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        match self.detail_page.ethernet_key(event) {
            Some(out) => {
                self.run_all(out);
                Key::Taken
            }
            None => Key::Passed,
        }
    }

    /// A detail screen's keys.
    pub(crate) fn detail_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        match self.detail_page.key(event) {
            Some(out) => {
                self.run_all(out);
                Key::Taken
            }
            None => Key::Passed,
        }
    }

    /// A press on the modem page, once it has flashed.
    pub(crate) fn modem_act(&mut self, key: flipper_ui::FlipperKey) {
        let out = self.detail_page.modem_act(key);
        self.run_all(out);
    }

    /// A press on a detail or Ethernet page, once it has flashed.
    pub(crate) fn detail_act(&mut self, key: flipper_ui::FlipperKey) {
        let out = self.detail_page.act(key);
        self.run_all(out);
    }

    /// The M.2 slot's radio, off or back on. Back on, the modem searches for a
    /// network afresh.
    pub(crate) fn modem_radio(&mut self, block: bool) {
        let Some(Live::Modem(m)) = self.detail_page.live.as_ref() else { return };
        let switched = if self.effects.allow(format!("modem radio blocked {block}")) {
            flipper_sys::modem_manager::set_m2_blocked(block)
        } else {
            Ok(())
        };
        match switched {
            Ok(()) => {
                eprintln!("modem          radio {}", if block { "off" } else { "on" });
                if let Some(dev) = (!block).then(|| m.physdev()).flatten() {
                    m.switched();
                    if self.effects.allow("modem reset") {
                        flipper_sys::modem_manager::reset_after(
                            &dev,
                            flipper_sys::modem_manager::RADIO_SETTLE,
                        );
                    }
                }
            }
            Err(e) => eprintln!("modem          radio switch: {e}"),
        }
        self.detail_feeds.reread();
        self.detail_page.dirty = true;
    }

    /// An open detail page: fed what was read for it, and repainted when that was
    /// something new or a key moved its scroll.
    pub(crate) fn detail_tick(&mut self) {
        self.detail_feeds.follow(&self.detail_page);
        self.detail_feeds.pump(&mut self.detail_page);
        self.bind_detail();
    }

    /// The open detail page on the window, when something on it changed.
    pub(crate) fn bind_detail(&mut self) {
        match self.detail_page.frame(COMMIT) {
            Some(DetailView::Ethernet { links, selected, rows, total, scroll }) => {
                self.screen.set_eth_links(eth_cards(&links));
                self.screen.set_eth_selected(selected);
                self.screen.set_eth_detail_content_h(total);
                self.screen.set_eth_detail_offset(scroll);
                self.screen.set_eth_detail_rows(eth_rows(&rows));
            }
            Some(DetailView::Modem(m)) => apply_modem(&self.screen, m),
            Some(DetailView::Rows {
                rows,
                qr,
                selected,
                asides,
                offset,
                buttons,
                at_start,
                at_end,
            }) => {
                self.screen
                    .set_detail_qr(qr.flatten().and_then(|l| qr_image(&l)).unwrap_or_default());
                self.screen.set_detail_rows(detail_rows(&rows));
                self.screen.set_detail_selected(selected);
                self.screen.set_detail_asides(strings(&asides));
                self.screen.set_detail_offset(offset);
                self.screen.set_detail_buttons(menu::labels(&buttons));
                self.screen.set_detail_at_start(at_start);
                self.screen.set_detail_at_end(at_end);
            }
            None => {}
        }
    }
}

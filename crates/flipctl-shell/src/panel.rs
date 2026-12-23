//! The render loop: the panel or the compositor, the keys, and every screen's state.

/// The app list and an app form supply their own soft labels; the list has none.
#[cfg(all(feature = "device", feature = "slint"))]
pub(crate) const EMPTY_BUTTONS: [String; 0] = [];

/// Start a console app, or bring the one already running forward.
///
/// Where frames go: the card itself, or a compositor that holds it.
///
/// `KmsSink` is what the boot menu, the installer and recovery use, and it is what
/// flipctl uses with no compositor around. `WlSink` is the same frames attached to a
/// surface, which is how flipctl runs under a compositor that owns the panel and,
/// unchanged, in a window on a desktop. Only the last step differs; the renderer
/// above knows nothing about either.
#[cfg(all(feature = "device", feature = "slint"))]
pub(crate) enum PanelOut {
    Kms(flipper_ui::kms::KmsSink),
    #[cfg(feature = "wayland")]
    Wl(Box<flipper_host::wl_sink::WlSink>),
}

#[cfg(all(feature = "device", feature = "slint"))]
impl PanelOut {
    pub(crate) fn commit(
        &mut self,
        frame: flipper_ui::Frame<'_>,
        damage: flipper_ui::pixel::Rect,
    ) -> std::io::Result<()> {
        use flipper_ui::FrameSink;
        match self {
            Self::Kms(s) => s.commit(frame, damage),
            #[cfg(feature = "wayland")]
            Self::Wl(s) => s.commit(frame, damage),
        }
    }

    /// What keys arrive on, for the loop's wait to wake on, when they come with
    /// the frames. The KMS path reads evdev itself.
    pub(crate) fn key_fd(&self) -> Option<std::os::fd::RawFd> {
        match self {
            Self::Kms(_) => None,
            #[cfg(feature = "wayland")]
            Self::Wl(s) => Some(s.fd()),
        }
    }

    /// How long the newest key took to reach us, where the sink can tell.
    pub(crate) fn key_age(&mut self) -> Option<std::time::Duration> {
        match self {
            Self::Kms(_) => None,
            #[cfg(feature = "wayland")]
            Self::Wl(s) => s.key_age(),
        }
    }

    /// Keys, for the sink that also carries them. The KMS path reads evdev itself.
    pub(crate) fn poll_key(&mut self) -> Option<flipper_ui::KeyEvent> {
        match self {
            Self::Kms(_) => None,
            #[cfg(feature = "wayland")]
            Self::Wl(s) => {
                use flipper_ui::InputSource;
                s.poll()
            }
        }
    }

    pub(crate) fn flush_path(&self) -> String {
        match self {
            Self::Kms(s) => s.flush_path().to_string(),
            #[cfg(feature = "wayland")]
            Self::Wl(_) => "compositor".to_string(),
        }
    }

    pub(crate) fn format(&self) -> String {
        match self {
            Self::Kms(s) => s.format().to_string(),
            #[cfg(feature = "wayland")]
            Self::Wl(_) => "XRGB8888 via wl_shm".to_string(),
        }
    }
}

/// What asking for an app from outside its list came to.
#[cfg(all(feature = "device", feature = "slint"))]
pub(crate) enum Opened {
    /// It was running, and is in front now.
    #[cfg(feature = "wayland")]
    Front,
    /// Its install is under way, and the question is already on the panel.
    Queued,
    /// It is being started.
    Starting,
    /// It cannot start, and the panel says why.
    Refused,
}

/// What a screen did with a key: kept it, or left it for the next one down.
#[cfg(all(feature = "device", feature = "slint"))]
#[derive(PartialEq, Eq)]
pub(crate) enum Key {
    Taken,
    Passed,
}

/// What a press's action leaves of the turn it ran in.
#[cfg(all(feature = "device", feature = "slint"))]
#[derive(PartialEq, Eq)]
pub(crate) enum Turn {
    /// The rest of the turn, frame included.
    Carry,
    /// Straight to the next turn, drawing nothing.
    Next,
}

/// Whether an action reaches the machine: a reboot, a launch, a setting written.
///
/// Live in the binary. A test drives the shell with it off, and reads back what the
/// shell would have done instead of rebooting the host it runs on.
#[cfg(all(feature = "device", feature = "slint"))]
pub(crate) struct Effects {
    recorded: Option<Vec<String>>,
}

#[cfg(all(feature = "device", feature = "slint"))]
impl Effects {
    pub(crate) fn live() -> Self {
        Self { recorded: None }
    }

    #[cfg(test)]
    pub(crate) fn recorded() -> Self {
        Self { recorded: Some(Vec::new()) }
    }

    /// Whether to do `what` for real. A test is told no, and `what` is noted.
    pub(crate) fn allow(&mut self, what: impl Into<String>) -> bool {
        match self.recorded.as_mut() {
            None => true,
            Some(done) => {
                done.push(what.into());
                false
            }
        }
    }

    /// What was asked for and not done, oldest first.
    #[cfg(test)]
    pub(crate) fn done(&self) -> &[String] {
        self.recorded.as_deref().unwrap_or_default()
    }
}

/// Everything the loop knows about what is on the panel and what it is doing.
#[cfg(all(feature = "device", feature = "slint"))]
pub(crate) struct Shell {
    pub(crate) window: std::rc::Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
    pub(crate) screen: flipper_ui::ui::Root,
    pub(crate) home: crate::screens::Home,
    pub(crate) app_list: crate::apps::AppList,
    pub(crate) deck: crate::switcher::Deck,
    pub(crate) mgr: crate::apps::Manager,
    /// The menus' view model.
    pub(crate) menu: flipper_vmodel::menu::Nav,
    pub(crate) machine: crate::menu::System,
    pub(crate) nav: crate::menu::Shown,
    /// Which screen is showing: decided here, and only told to the window.
    pub(crate) router: crate::router::Router,
    pub(crate) modal: crate::dialog::Modal,
    pub(crate) detail_page: crate::detail::Page,
    /// What the open detail page reads, gone with it.
    pub(crate) detail_feeds: crate::detail::Feeds,
    pub(crate) deps_view: crate::apps::DepsView,
    pub(crate) boot_screen: crate::screens::BootScreen,
    pub(crate) keyboard: crate::dialog::Keyboard,
    pub(crate) wifi_page: flipper_vmodel::wifi_page::Page,
    /// What the Wi-Fi page reads, while it is open.
    pub(crate) wifi_feeds: Option<crate::wifi::Feeds>,
    /// An app install under way, shown in the dialog it was confirmed in.
    pub(crate) installing: Option<crate::apps::Installing>,
    /// The catalogue, while the Install tab waits for it.
    pub(crate) catalogue: Option<crate::apps::CatalogueJob>,
    #[cfg(feature = "wayland")]
    pub(crate) hosting: crate::hosted::Hosting,
    pub(crate) usb: crate::dialog::UsbAsk,
    /// Which soft slot is showing its pressed state, and what to do when the flash
    /// ends. The prototype flashes first and acts after: `btn.press()`, then a 30ms
    /// timer calls `release()` and the handler. Acting immediately would switch the
    /// screen before the inverted button was ever drawn.
    pub(crate) press: Flash,
    /// How long a press shows before it acts.
    pub(crate) flash: std::time::Duration,
    /// Radio state for the Network rows. Polled off-thread: `nmcli` takes tens of
    /// milliseconds at best and the render loop cannot wait on it.
    pub(crate) net: flipper_sys::net::NetSource,
    /// The radios, as the Network rows last saw them.
    pub(crate) net_now: flipper_sys::net::Net,
    /// Frame buffer is allocated once and reused, so the steady state does not
    /// allocate. flipctl inherits this requirement; the boot menu and the
    /// installer benefit from it.
    pub(crate) frame: Vec<flipper_ui::pixel::Gray8>,
    /// Set when an app is launched, so the keys pressed before it existed are dropped
    /// rather than acted on as if they were aimed at it.
    pub(crate) drop_pending: bool,
    /// The touchpad, which only the text-input screen reads.
    pub(crate) pad: Option<flipper_ui::evdev::TouchpadSource>,
    /// The vibration motor.
    pub(crate) buzz: Option<flipper_sys::haptic::Haptic>,
    /// Where our frames go: the panel, or a surface on the compositor.
    pub(crate) sink: Option<PanelOut>,
    #[cfg(feature = "remote")]
    pub(crate) web: crate::web::Web,
    pub(crate) effects: Effects,
    /// The folders apps are found in.
    pub(crate) app_roots: Vec<std::path::PathBuf>,
}

/// What a shell is built over that a test replaces: the window, the sources that
/// watch the machine, the apps, and whether its actions reach the machine.
#[cfg(all(feature = "device", feature = "slint"))]
struct Outside {
    window: std::rc::Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
    net: flipper_sys::net::NetSource,
    usb_watch: flipper_sys::usb_pd::Watch,
    charging: flipper_sys::charging::Charging,
    /// When to read the USB-C port first, or never.
    usb_settle: Option<std::time::Instant>,
    /// The folders apps are found in, the later one winning a name both hold.
    app_roots: Vec<std::path::PathBuf>,
    machine: crate::menu::System,
    effects: Effects,
}

#[cfg(all(feature = "device", feature = "slint"))]
impl Shell {
    /// Every screen at its start, the radios and the USB-C port watched, the apps
    /// found, over what `panel()` opened.
    pub(crate) fn new(
        sink: Option<PanelOut>,
        pad: Option<flipper_ui::evdev::TouchpadSource>,
        buzz: Option<flipper_sys::haptic::Haptic>,
        #[cfg(feature = "remote")] web: crate::web::Web,
    ) -> Self {
        let outside = Outside {
            window: flipper_ui::slint_render::FlipperSlintPlatform::install(),
            net: flipper_sys::net::NetSource::spawn(),
            usb_watch: flipper_sys::usb_pd::Watch::open(),
            charging: flipper_sys::charging::Charging::spawn(),
            usb_settle: Some(std::time::Instant::now()),
            app_roots: flipper_host::app::roots(),
            machine: crate::menu::machine(),
            effects: Effects::live(),
        };
        Self::over(
            sink,
            pad,
            buzz,
            #[cfg(feature = "remote")]
            web,
            outside,
        )
    }

    /// A shell for a test: no panel, no buttons, sources that watch nothing, apps
    /// found in `app_roots`, and actions recorded rather than done.
    #[cfg(test)]
    pub(crate) fn for_test(app_roots: Vec<std::path::PathBuf>) -> Self {
        thread_local! {
            // Slint takes one platform per thread, and a test may build several shells.
            static WINDOW: std::rc::Rc<slint::platform::software_renderer::MinimalSoftwareWindow> =
                flipper_ui::slint_render::FlipperSlintPlatform::install();
        }
        let outside = Outside {
            window: WINDOW.with(|w| w.clone()),
            net: flipper_sys::net::NetSource::inert(flipper_sys::net::Net::default()),
            usb_watch: flipper_sys::usb_pd::Watch::inert(),
            charging: flipper_sys::charging::Charging::inert(),
            usb_settle: None,
            app_roots,
            // Whatever the machine running the tests has installed.
            machine: crate::menu::System { apps: true },
            effects: Effects::recorded(),
        };
        #[cfg(feature = "remote")]
        let web = crate::web::Web {
            view: None,
            remote: None,
            assets_dir: std::path::PathBuf::new(),
            peer: None,
            rebind: std::time::Instant::now(),
            app_frame_seen: Vec::new(),
        };
        Self::over(
            None,
            None,
            None,
            #[cfg(feature = "remote")]
            web,
            outside,
        )
    }

    fn over(
        sink: Option<PanelOut>,
        pad: Option<flipper_ui::evdev::TouchpadSource>,
        buzz: Option<flipper_sys::haptic::Haptic>,
        #[cfg(feature = "remote")] web: crate::web::Web,
        outside: Outside,
    ) -> Self {
        use std::time::{Duration, Instant};

        use flipper_ui::theme::timing;
        #[cfg(feature = "wayland")]
        use flipper_ui::{PANEL_H, PANEL_W};

        use crate::apps::{AppList, DepsView, Manager};
        use crate::dialog::{KbFor, Keyboard, Modal, UsbAsk};
        #[cfg(feature = "wayland")]
        use crate::hosted::Hosting;
        use crate::screens::{BootScreen, Home};
        use crate::switcher::Deck;
        use crate::{detail, menu};

        let radios = outside.net;
        Shell {
            window: outside.window,
            screen: menu::build(),
            home: Home {
                idle: flipper_sys::status::Idle::read_all(),
                link_scroll: 0,
                sensor_poll: Instant::now(),
                link_poll: Instant::now(),
                power_live: None,
                hdmi_live: None,
                talk: flipper_vmodel::mascot::Talk::new(0),
                talk_fresh: true,
                said: Default::default(),
                anim_frame: -1,
            },
            app_list: AppList {
                apps: flipper_host::bundle::discover_all(&outside.app_roots),
                dirty: true,
                ..Default::default()
            },
            deck: Deck {
                recents: flipper_vmodel::switcher::Recents::default(),
                switcher: None,
                card_images: Vec::new(),
                swallow_release: None,
                dirty: false,
                card_stash: Instant::now(),
            },
            mgr: Manager::default(),
            router: crate::router::Router::new(),
            menu: menu::Nav::default(),
            machine: outside.machine,
            nav: menu::Shown {
                modem_entries: flipper_vmodel::menu::Machine::modems(&outside.machine),
                arrow: None,
                labels_shown: menu::SOFT_LABELS,
                head_card: false,
            },
            modal: Modal::default(),
            detail_page: detail::Page { dirty: true, ..Default::default() },
            detail_feeds: detail::Feeds::default(),
            deps_view: DepsView {
                stage: None,
                log: Vec::new(),
                offset: 0i32,
                follow: true,
                detached: false,
                missing: None,
            },
            boot_screen: BootScreen {
                menu: None,
                runner: flipper_boot::Runner::new(),
                buzzed: false,
            },
            keyboard: Keyboard {
                input: None,
                purpose: KbFor::Boot,
                dirty: false,
                cursor_shown: false,
            },
            wifi_page: flipper_vmodel::wifi_page::Page::default(),
            wifi_feeds: None,
            installing: None,
            catalogue: None,
            #[cfg(feature = "wayland")]
            hosting: Hosting {
                perflog: std::env::var_os("FLIPCTL_PERFLOG").is_some(),
                focused_place: None,
                wl_apps: Vec::new(),
                launch_args: None,
                wl_front: None,
                wl_since: Instant::now(),
                carded: Instant::now(),
                card_watched: std::env::var("FLIPCTL_CARD_MS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .map(Duration::from_millis)
                    .unwrap_or(Duration::from_millis(100)),
                card_count: 0,
                card_time: Duration::ZERO,
                card_reported: Instant::now(),
                front_carded: Instant::now(),
                host: None,
                attention: std::collections::HashMap::new(),
                app_view: vec![
                    flipper_ui::pixel::Gray8::BLACK;
                    usize::from(PANEL_W) * usize::from(PANEL_H)
                ],
                status_strip: vec![
                    flipper_ui::pixel::Gray8::WHITE;
                    usize::from(PANEL_W)
                        * flipper_ui::theme::metric::STATUS_BAR_H as usize
                ],
                status_long: PANEL_W,
                strip_for: None,
                rec_tap: None,
                app_frames: 0,
                key_sent: None,
                app_capture: Duration::ZERO,
                app_commit: Duration::ZERO,
                app_counted: Instant::now(),
                wl_drawn: false,
                app_starting: false,
                app_spin: 0i32,
                wl_fresh: false,
                wl_held: Vec::new(),
            },
            usb: UsbAsk {
                watch: outside.usb_watch,
                charging: outside.charging,
                settle: outside.usb_settle,
                asked: false,
                question: None,
                dirty: false,
                applying: None,
            },
            press: Flash::default(),
            flash: Duration::from_millis(timing::PRESS_FLASH_MS as u64),
            net_now: radios.get(),
            net: radios,
            frame: Vec::new(),
            drop_pending: false,
            pad,
            buzz,
            sink,
            #[cfg(feature = "remote")]
            web,
            effects: outside.effects,
            app_roots: outside.app_roots,
        }
    }
}

#[cfg(all(feature = "device", feature = "slint"))]
/// What paces one turn of the loop: a sleep that a key ends early.
///
/// Headless has no SPI transfer to wait on, so without this it spins a core
/// rendering frames nobody asked for. The panel has no vblank either and its
/// transfer already costs about 15ms, so 8ms is enough to keep the loop off the
/// CPU. `keys` are the descriptors a press arrives on, so a press is handled at
/// once rather than when the sleep runs out.
///
/// Called wherever a turn ends, not only at the tail: a turn that leaves early
/// still has to be paced, and the one that did not was the front-app path.
pub(crate) fn pace(bench: bool, keys: &[std::os::fd::RawFd]) {
    if !bench {
        flipper_sys::wake::wait(keys, Some(std::time::Duration::from_millis(8)));
    }
}

/// A press that is shown before it is acted on.
///
/// The prototype does this with `btn.press()` and a 30ms timer that calls
/// `release()` and only then the handler, so the inverted state is always drawn
/// at least once. Two halves have to agree: what renders as pressed, and when
/// the action fires.
///
/// Owned here rather than by the components, which stay pure functions of a
/// `pressed` flag, because the action is on this side: opening a submenu,
/// spawning an app, starting a dependency check. Slint could own the animation
/// but not the deferral, and the loop repaints only when something changed, so
/// it would have to know about the flash anyway.
///
/// Owned in one place rather than per screen because the wiring was four
/// copies of the same three assignments, and the app list shipped without one:
/// its rows never inverted, and what looked like a flash was the menu's own,
/// still running as the screen changed.
#[cfg(all(feature = "device", feature = "slint"))]
#[derive(Default)]
pub(crate) struct Flash {
    until: Option<std::time::Instant>,
    key: Option<flipper_ui::FlipperKey>,
    /// Which soft slot inverts, when the press was a soft key rather than a
    /// row. `None` means the selected row inverts instead.
    slot: Option<usize>,
    /// True when the flash belongs to a dialog's buttons, which are drawn by
    /// the dialog rather than the screen underneath.
    dialog: bool,
    /// A frame with the flash in it has been committed, so the next turn acts.
    drawn: bool,
}

#[cfg(all(feature = "device", feature = "slint"))]
impl Flash {
    /// Flash the selected row, then act.
    pub(crate) fn row(&mut self, key: flipper_ui::FlipperKey, now: std::time::Instant) {
        *self = Flash { until: Some(now), key: Some(key), slot: None, ..Flash::default() };
    }
    /// Flash one soft-key slot, then act.
    pub(crate) fn soft(
        &mut self,
        key: flipper_ui::FlipperKey,
        slot: usize,
        now: std::time::Instant,
    ) {
        *self = Flash { until: Some(now), key: Some(key), slot: Some(slot), ..Flash::default() };
    }
    /// Flash one slot and act on nothing: the key has already been handled
    /// elsewhere, which is the case for a key an app owns.
    pub(crate) fn only(&mut self, slot: usize, now: std::time::Instant) {
        *self = Flash { until: Some(now), key: None, slot: Some(slot), ..Flash::default() };
    }
    /// Flash one of a dialog's buttons, then act.
    pub(crate) fn button(
        &mut self,
        key: flipper_ui::FlipperKey,
        slot: usize,
        now: std::time::Instant,
    ) {
        *self = Flash {
            until: Some(now),
            key: Some(key),
            slot: Some(slot),
            dialog: true,
            ..Flash::default()
        };
    }
    /// Drop a flash without acting on it, for a screen change that has already
    /// happened.
    pub(crate) fn cancel(&mut self) {
        *self = Flash::default();
    }
    pub(crate) fn showing(&self) -> bool {
        self.until.is_some()
    }
    /// The selected row inverts only for a row press.
    pub(crate) fn row_pressed(&self) -> bool {
        self.showing() && self.slot.is_none()
    }
    /// The slot to invert on a screen's own soft bar, or -1.
    pub(crate) fn soft_slot(&self) -> i32 {
        match self.slot {
            Some(i) if !self.dialog => i as i32,
            _ => -1,
        }
    }
    /// The slot to invert on a dialog's buttons, or -1.
    pub(crate) fn dialog_slot(&self) -> i32 {
        match self.slot {
            Some(i) if self.dialog => i as i32,
            _ => -1,
        }
    }
    /// The frame just committed had the flash in it.
    pub(crate) fn seen(&mut self) {
        self.drawn = self.until.is_some();
    }
    /// Once the flash has been seen, the key to act on and the slot it was. The
    /// deadline only matters for a flash that is never drawn.
    pub(crate) fn expired(
        &mut self,
        now: std::time::Instant,
    ) -> Option<(flipper_ui::FlipperKey, Option<usize>)> {
        if self.drawn || self.until.is_some_and(|until| now >= until) {
            let taken = std::mem::take(self);
            return taken.key.map(|k| (k, taken.slot));
        }
        None
    }
}

#[cfg(all(test, feature = "device", feature = "slint"))]
mod flash_tests {
    use super::Flash;
    use flipper_ui::FlipperKey;
    use std::time::{Duration, Instant};

    const FLASH: Duration = Duration::from_millis(100);

    #[test]
    fn a_row_press_acts_once_its_frame_is_seen() {
        let now = Instant::now();
        let mut press = Flash::default();
        press.row(FlipperKey::Ok, now + FLASH);
        assert!(press.showing() && press.row_pressed());
        assert_eq!((press.soft_slot(), press.dialog_slot()), (-1, -1));
        assert_eq!(press.expired(now), None, "acted before the flash was drawn");
        press.seen();
        assert_eq!(press.expired(now), Some((FlipperKey::Ok, None)));
        assert!(!press.showing());
        assert_eq!(press.expired(now + FLASH), None, "acted twice");
    }

    #[test]
    fn a_flash_never_drawn_acts_at_its_deadline() {
        let now = Instant::now();
        let mut press = Flash::default();
        press.soft(FlipperKey::Edit, 3, now + FLASH);
        assert!(!press.row_pressed());
        assert_eq!((press.soft_slot(), press.dialog_slot()), (3, -1));
        assert_eq!(press.expired(now), None);
        assert_eq!(press.expired(now + FLASH), Some((FlipperKey::Edit, Some(3))));
    }

    #[test]
    fn a_dialog_button_inverts_on_the_dialog() {
        let now = Instant::now();
        let mut press = Flash::default();
        press.button(FlipperKey::Run, 4, now + FLASH);
        assert_eq!((press.soft_slot(), press.dialog_slot()), (-1, 4));
        press.seen();
        assert_eq!(press.expired(now), Some((FlipperKey::Run, Some(4))));
    }

    #[test]
    fn a_flash_only_shows() {
        let now = Instant::now();
        let mut press = Flash::default();
        press.only(0, now + FLASH);
        assert_eq!(press.soft_slot(), 0);
        press.seen();
        assert_eq!(press.expired(now), None);
        assert!(!press.showing());
    }

    #[test]
    fn a_cancelled_flash_does_nothing() {
        let now = Instant::now();
        let mut press = Flash::default();
        press.row(FlipperKey::Ok, now);
        press.cancel();
        assert!(!press.showing());
        assert_eq!(press.expired(now + FLASH), None);
    }

    #[test]
    fn a_frame_before_the_press_does_not_count_as_its_flash() {
        let now = Instant::now();
        let mut press = Flash::default();
        press.seen();
        press.row(FlipperKey::Ok, now + FLASH);
        assert_eq!(press.expired(now), None);
    }
}

/// How the panel loop is run, as the command line asked for it.
#[derive(Default)]
pub struct Options {
    /// The DRM card to draw on, rather than the one the panel is found on.
    pub kms_device: Option<String>,
    /// Stop after this many frames.
    pub max_frames: Option<u64>,
    /// Walk the menu by itself, with nobody pressing keys.
    pub auto: bool,
    /// Draw as fast as possible and report the timings.
    pub bench: bool,
    /// Serve the browser view on this address.
    pub remote: Option<String>,
    /// The browser view's page and pictures, rather than the tree's own.
    pub assets: Option<String>,
    /// Leave the panel and buttons alone: the browser view is all there is.
    pub headless: bool,
    /// Another flipctl to compare frames with in the browser view.
    pub peer: Option<String>,
    /// Be a client of the compositor that owns the panel.
    pub wayland: bool,
    /// Which kernels the boot menu offers.
    pub kernels: flipper_sys::boot::Kernels,
}

#[cfg(all(feature = "device", feature = "slint"))]
pub fn panel(options: Options) -> std::io::Result<()> {
    let Options {
        kms_device,
        max_frames,
        auto,
        bench,
        remote,
        assets,
        headless,
        peer,
        wayland,
        kernels,
    } = options;
    #[cfg(not(feature = "remote"))]
    let _ = (assets, peer);
    use std::time::{Duration, Instant};

    use flipper_ui::evdev::EvdevSource;
    use flipper_ui::kms::KmsSink;
    use flipper_ui::ui::Screen;
    use flipper_ui::{PANEL_H, PANEL_W};
    use slint::ComponentHandle;

    use crate::screens::apply_idle;

    // Headless: the browser view is the only output and the only input, so cog
    // (or anything else) can keep the panel. Without it the panel is required.
    if headless && remote.is_none() {
        return Err(std::io::Error::other("--headless needs --remote ADDR"));
    }

    // A factory reset of the running profile cannot delete the live root, so it moves
    // it aside and reboots; the copy is only dead weight once the fresh root is the
    // one running, which is now. On its own thread because it shells out to the tools
    // and the panel is not waiting for it.
    flipper_sys::job::detach("reap-old", flipper_sys::boot::reap_old_backups);

    let sink = if headless {
        None
    } else if wayland {
        #[cfg(feature = "wayland")]
        {
            let sink = flipper_host::wl_sink::WlSink::new(PANEL_W, PANEL_H)?;
            eprintln!("surface        {PANEL_W}x{PANEL_H} on the compositor");
            Some(PanelOut::Wl(Box::new(sink)))
        }
        #[cfg(not(feature = "wayland"))]
        return Err(std::io::Error::other("rebuild with --features wayland"));
    } else {
        // A board without the panel still gets the browser view: it runs as headless
        // does, except that the buttons are still read. Only a panel that is absent;
        // one that is there and fails to open is a fault and stays fatal.
        match KmsSink::open(kms_device.as_deref().map(std::path::Path::new)) {
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && kms_device.is_none()
                    && remote.is_some() =>
            {
                eprintln!("panel          none: {e}");
                None
            }
            sink => {
                let sink = sink?;
                let (w, h) = sink.size();
                if (w, h) != (PANEL_W, PANEL_H) {
                    return Err(std::io::Error::other(format!(
                        "panel reports {w}x{h}, this build is compiled for {PANEL_W}x{PANEL_H}"
                    )));
                }
                Some(PanelOut::Kms(sink))
            }
        }
    };
    // Buttons are left alone in headless mode: whoever owns the panel owns them
    // too, and two readers both reacting would be confusing.
    // Under a compositor the keys come with the frames: it holds the input devices
    // and hands us key events on the same connection, so reading evdev as well would
    // be two readers of one press.
    //
    // The buttons are on i2c and their probe can fail or land after we start, so a
    // missing one is not fatal: draw regardless and keep looking, as the boot menu does.
    let look_for_input = !headless && !wayland;
    let input = if look_for_input {
        EvdevSource::open().map_err(|e| eprintln!("buttons        none yet: {e}")).ok()
    } else {
        None
    };
    let looked_for_input = Instant::now();
    // The pad and the motor, on the same terms as the buttons: not in headless or
    // under a compositor, and never fatal. Neither exists on every board, and the
    // pad reaches only the text-input screen, so a missing one costs that screen
    // a way in rather than costing anything else.
    let pad =
        if headless || wayland { None } else { flipper_ui::evdev::TouchpadSource::open().ok() };
    let buzz = if headless || wayland { None } else { flipper_sys::haptic::Haptic::open().ok() };
    // The LEDs are ours for the life of the process, on the same terms: the group
    // settings first, since the network LEDs' colours are worked out under them.
    // On a thread: the saved settings are in the metadata partition, which takes
    // sudo and a fifth of a second to read, and at boot waits for udev.
    if !headless && !wayland {
        flipper_sys::job::detach("net-leds", || {
            flipper_sys::leds::restore();
            flipper_sys::net_leds::run();
        });
    }

    // The browser view is a second sink over the same frames and a second source
    // of the same key events, so nothing downstream can tell a remote click from
    // a finger.
    #[cfg(feature = "remote")]
    let assets_dir: std::path::PathBuf = assets
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "crates/flipper-ui/assets/remote".into());
    #[cfg(feature = "remote")]
    let web = match remote.clone() {
        Some(addr) => {
            let dir = assets_dir.clone();
            // A port that is already taken must not cost the panel. It happened
            // repeatedly during development: a forgotten instance held 9999, every
            // start after that died here, and the panel went black with the real
            // fault three layers away. The browser view is a convenience; the panel
            // is the product.
            match flipper_remote::RemoteView::bind_with_peer(&addr, dir, peer.clone()) {
                Ok(view) => {
                    eprintln!("remote view    http://{}/", view.addr());
                    if peer.is_some() {
                        eprintln!("comparison     /diff");
                    }
                    Some(view)
                }
                Err(e) => {
                    // Retried below rather than given up on. Not serving is worse
                    // than it looks: the compositor hands Back and the app switcher
                    // to flipctl through this endpoint, so without it those two keys
                    // stop working while everything else carries on, which reads as
                    // a UI bug rather than a bind that failed minutes earlier.
                    eprintln!("remote view    not serving on {addr} yet: {e}");
                    None
                }
            }
        }
        None => None,
    };
    #[cfg(not(feature = "remote"))]
    if remote.is_some() {
        return Err(std::io::Error::other("rebuild with --features remote"));
    }

    #[cfg(feature = "remote")]
    let web = crate::web::Web {
        view: web,
        remote,
        assets_dir,
        peer,
        rebind: Instant::now(),
        app_frame_seen: Vec::new(),
    };
    #[cfg(feature = "remote")]
    let mut shell = Shell::new(sink, pad, buzz, web);
    #[cfg(not(feature = "remote"))]
    let mut shell = Shell::new(sink, pad, buzz);
    shell.screen.show().expect("show");
    // The bench makes frames by walking the menu selection, so it has to be on the
    // menu: on the idle dashboard the selection is not drawn, nothing is damaged, and
    // the run committed two frames and then waited out its timeout.
    if bench {
        shell.router.show(&shell.screen, Screen::Menu);
    }
    shell.home.link_scroll = apply_idle(&shell.screen, &shell.home.idle, 0);

    // The socket a desktop hands a bundle to. Not fatal without it: the panel is the
    // product and the hand-off a convenience.
    let ipc = match flipper_host::ipc::Listener::bind() {
        Ok(listener) => {
            flipper_host::claim::recover();
            Some(listener)
        }
        Err(e) => {
            eprintln!("ipc            not listening: {e}");
            None
        }
    };

    eprintln!(
        "apps           {} found: {:?}",
        shell.app_list.apps.len(),
        shell.app_list.apps.iter().map(|a| &a.name).collect::<Vec<_>>()
    );

    let mut lp = crate::turn::Loop {
        auto,
        bench,
        max_frames,
        kernels,
        keylog: std::env::var_os("FLIPCTL_KEYLOG").is_some(),
        input,
        look_for_input,
        looked_for_input,
        ipc,
        tick: 0,
        icon_tick: Instant::now(),
        last_selected: -1,
        key_at: None,
        key_waited: None,
        frames: 0,
        render_total: Duration::ZERO,
        commit_total: Duration::ZERO,
        commit_worst: Duration::ZERO,
        started: Instant::now(),
        last_auto: Instant::now(),
        status: flipper_sys::StatusSource::new(Duration::from_secs(1)),
        pending_input: Vec::new(),
        pending_remote: Vec::new(),
        was_app_panel: false,
        keys: Vec::new(),
    };
    loop {
        match shell.turn(&mut lp)? {
            crate::turn::End::Early => {}
            crate::turn::End::Full => pace(lp.bench, &lp.keys),
            crate::turn::End::Done => return Ok(()),
        }
    }
}

#[cfg(not(all(feature = "device", feature = "slint")))]
pub fn panel(_options: Options) -> std::io::Result<()> {
    Err(std::io::Error::other("rebuild with --features device,slint"))
}

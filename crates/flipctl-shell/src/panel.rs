//! The render loop: the panel or the compositor, the keys, and every screen's state.

/// The app list and an app form supply their own soft labels; the list has none.
#[cfg(feature = "slint")]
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
    Wl(flipper_ui::wl_sink::WlSink),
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

    /// Keys, for the sink that also carries them. The KMS path reads evdev itself.
    fn poll_key(&mut self) -> Option<flipper_ui::KeyEvent> {
        match self {
            Self::Kms(_) => None,
            #[cfg(feature = "wayland")]
            Self::Wl(s) => {
                use flipper_ui::InputSource;
                s.poll()
            }
        }
    }

    fn flush_path(&self) -> String {
        match self {
            Self::Kms(s) => s.flush_path().to_string(),
            #[cfg(feature = "wayland")]
            Self::Wl(_) => "compositor".to_string(),
        }
    }

    fn format(&self) -> String {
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

/// Everything the loop knows about what is on the panel and what it is doing.
#[cfg(all(feature = "device", feature = "slint"))]
pub(crate) struct Shell {
    pub(crate) window: std::rc::Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
    pub(crate) screen: flipper_ui::ui::Root,
    pub(crate) home: crate::screens::Home,
    pub(crate) app_list: crate::apps::AppList,
    pub(crate) deck: crate::switcher::Deck,
    pub(crate) mgr: crate::apps::Manager,
    pub(crate) nav: crate::menu::Nav,
    pub(crate) modal: crate::dialog::Modal,
    pub(crate) detail_page: crate::detail::Page,
    pub(crate) deps_view: crate::apps::DepsView,
    pub(crate) boot_screen: crate::screens::BootScreen,
    pub(crate) keyboard: crate::dialog::Keyboard,
    pub(crate) wifi_page: crate::wifi::Page,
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
    pub(crate) net: flipper_ui::net::NetSource,
    /// The radios, as the Network rows last saw them.
    pub(crate) net_now: flipper_ui::net::Net,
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
    pub(crate) buzz: Option<flipper_ui::haptic::Haptic>,
    /// Where our frames go: the panel, or a surface on the compositor.
    pub(crate) sink: Option<PanelOut>,
    #[cfg(feature = "remote")]
    pub(crate) web: crate::web::Web,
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
/// What paces one turn of the loop.
///
/// Headless has no SPI transfer to wait on, so without this it spins a core
/// rendering frames nobody asked for. The panel has no vblank either and its
/// transfer already costs about 15ms, so a short sleep is enough to keep the loop
/// off the input fds. A blocking poll(2) over EvdevSource::fds() is the next step,
/// once there is a timer source to fold into it.
///
/// Called wherever a turn ends, not only at the tail: a turn that leaves early
/// still has to be paced, and the one that did not was the front-app path.
pub(crate) fn pace(bench: bool) {
    if !bench {
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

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

#[cfg(all(feature = "device", feature = "slint"))]
pub fn panel(
    kms_device: Option<&str>,
    max_frames: Option<u64>,
    auto: bool,
    bench: bool,
    remote: Option<String>,
    #[cfg_attr(not(feature = "remote"), allow(unused_variables))] assets: Option<String>,
    headless: bool,
    #[cfg_attr(not(feature = "remote"), allow(unused_variables))] peer: Option<String>,
    wayland: bool,
    kernels: flipper_ui::boot::Kernels,
) -> std::io::Result<()> {
    use std::time::{Duration, Instant};

    use flipper_ui::evdev::EvdevSource;
    use flipper_ui::kms::KmsSink;
    use flipper_ui::slint_render::{render_into, FlipperSlintPlatform};
    use flipper_ui::theme::timing;
    use flipper_ui::ui::Screen;
    #[cfg(feature = "remote")]
    use flipper_ui::FrameSink;
    use flipper_ui::{FlipperKey, Frame, InputSource, PANEL_H, PANEL_W};
    use slint::ComponentHandle;

    use crate::apps::{AppList, Deps, DepsView, Manager, Shop};
    use crate::dialog::{KbFor, Keyboard, Modal, UsbAsk};
    #[cfg(feature = "wayland")]
    use crate::hosted::Hosting;
    use crate::screens::{apply_idle, BootScreen, Home};
    use crate::switcher::Deck;
    use crate::{detail, menu, wifi};

    // Headless: the browser view is the only output and the only input, so cog
    // (or anything else) can keep the panel. Without it the panel is required.
    if headless && remote.is_none() {
        return Err(std::io::Error::other("--headless needs --remote ADDR"));
    }

    // A factory reset of the running profile cannot delete the live root, so it moves
    // it aside and reboots; the copy is only dead weight once the fresh root is the
    // one running, which is now. On its own thread because it shells out to the tools
    // and the panel is not waiting for it.
    let _ = std::thread::Builder::new()
        .name("reap-old".into())
        .spawn(flipper_ui::boot::reap_old_backups);

    let sink = if headless {
        None
    } else if wayland {
        #[cfg(feature = "wayland")]
        {
            let sink = flipper_ui::wl_sink::WlSink::new(PANEL_W, PANEL_H)?;
            eprintln!("surface        {PANEL_W}x{PANEL_H} on the compositor");
            Some(PanelOut::Wl(sink))
        }
        #[cfg(not(feature = "wayland"))]
        return Err(std::io::Error::other("rebuild with --features wayland"));
    } else {
        // A board without the panel still gets the browser view: it runs as headless
        // does, except that the buttons are still read. Only a panel that is absent;
        // one that is there and fails to open is a fault and stays fatal.
        match KmsSink::open(kms_device.map(std::path::Path::new)) {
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
    let mut input = if look_for_input {
        EvdevSource::open().map_err(|e| eprintln!("buttons        none yet: {e}")).ok()
    } else {
        None
    };
    let mut looked_for_input = Instant::now();
    // The pad and the motor, on the same terms as the buttons: not in headless or
    // under a compositor, and never fatal. Neither exists on every board, and the
    // pad reaches only the text-input screen, so a missing one costs that screen
    // a way in rather than costing anything else.
    let pad =
        if headless || wayland { None } else { flipper_ui::evdev::TouchpadSource::open().ok() };
    let buzz = if headless || wayland { None } else { flipper_ui::haptic::Haptic::open().ok() };
    // The LEDs are ours for the life of the process, on the same terms: the group
    // settings first, since the network LEDs' colours are worked out under them.
    // On a thread: the saved settings are in the metadata partition, which takes
    // sudo and a fifth of a second to read, and at boot waits for udev.
    if !headless && !wayland {
        let _ = std::thread::Builder::new().name("leds-restore".into()).spawn(|| {
            flipper_ui::leds::restore();
            flipper_ui::net_leds::start();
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
            match flipper_ui::remote::RemoteView::bind_with_peer(&addr, dir, peer.clone()) {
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

    let radios = flipper_ui::net::NetSource::spawn();
    let mut shell = Shell {
        window: FlipperSlintPlatform::install(),
        screen: menu::build(),
        home: Home {
            idle: flipper_ui::status::Idle::read_all(),
            link_scroll: 0,
            sensor_poll: Instant::now(),
            link_poll: Instant::now(),
            power_live: None,
            hdmi_live: None,
            talk: flipper_ui::mascot::Talk::new(0),
            talk_fresh: true,
        },
        app_list: AppList {
            apps: flipper_ui::bundle::discover_all(&flipper_ui::app::roots()),
            selected: 0i32,
            path: Vec::new(),
            scroll: 0i32,
            dirty: true,
        },
        deck: Deck {
            recents: flipper_ui::switcher::Recents::default(),
            switcher: None,
            card_images: Vec::new(),
            before_switcher: Screen::Menu,
            launched_from: Screen::Apps,
            swallow_release: None,
            dirty: false,
            card_stash: Instant::now(),
        },
        mgr: Manager {
            install: false,
            selected: 0i32,
            scroll: 0i32,
            info: None,
            dirty: false,
            shop: Shop::Closed,
            offers: Vec::new(),
            pickable: false,
            installing: None,
        },
        nav: menu::Nav {
            stack: vec![(&menu::MAIN, 0, 0)],
            selected: 0i32,
            scroll: 0i32,
            modem_entries: menu::modem_entries(),
            arrow: None,
            labels_shown: menu::SOFT_LABELS,
        },
        modal: Modal { dialog: None, notice: None, shown: (false, None) },
        detail_page: detail::Page {
            live: None,
            offset: 0i32,
            qr: false,
            parked: None,
            eth_selected: 0i32,
            eth_open: false,
            eth_scroll: 0.0f32,
            eth_content_h: 0.0f32,
            dirty: true,
            applying: detail::Applying::No,
            apply_rx: None,
        },
        deps_view: DepsView {
            stage: None,
            log: Vec::new(),
            offset: 0i32,
            follow: true,
            detached: false,
            missing: None,
        },
        boot_screen: BootScreen { menu: None, buzzed: false },
        keyboard: Keyboard {
            input: None,
            purpose: KbFor::Profile(String::new()),
            dirty: false,
            cursor_shown: false,
        },
        wifi_page: wifi::Page {
            selected: 0i32,
            live: None,
            modal: wifi::Modal::None,
            dirty: true,
            op: None,
            toast: None,
            spin: 0i32,
        },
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
            watch: flipper_ui::usb_pd::Watch::spawn(),
            charging: flipper_ui::charging::Charging::spawn(),
            settle: Some(Instant::now()),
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
        web: crate::web::Web {
            view: web,
            remote,
            assets_dir,
            peer,
            rebind: Instant::now(),
            app_frame_seen: Vec::new(),
        },
    };
    shell.screen.show().expect("show");
    // The bench makes frames by walking the menu selection, so it has to be on the
    // menu: on the idle dashboard the selection is not drawn, nothing is damaged, and
    // the run committed two frames and then waited out its timeout.
    if bench {
        shell.screen.set_screen(Screen::Menu);
    }
    shell.home.link_scroll = apply_idle(&shell.screen, &shell.home.idle, 0);

    // The socket a desktop hands a bundle to. Not fatal without it: the panel is the
    // product and the hand-off a convenience.
    let mut ipc = match flipper_ui::ipc::Listener::bind() {
        Ok(listener) => {
            flipper_ui::claim::recover();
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

    // Animated icons advance while a row is selected. Driven here rather than by
    // Slint's animation-tick so the loop knows a repaint is due.
    let mut tick = 0i32;
    let mut icon_tick = Instant::now();
    let mut last_selected = -1i32;
    // Set when a key is handled, cleared by the next commit, so the log shows the
    // real key-to-frame delay rather than a guess.
    let mut key_at: Option<Instant> = None;

    let mut frames = 0u64;
    // Commit latency is the number that matters: the SPI transfer alone is
    // 37152 bytes at 20MHz, about 14.9ms, and the driver re-sends the whole
    // frame on every atomic update.
    let mut render_total = Duration::ZERO;
    let mut commit_total = Duration::ZERO;
    let mut commit_worst = Duration::ZERO;
    let started = Instant::now();
    let mut last_auto = Instant::now();
    // The bar polls sysfs on its own cadence and only reports a change, so an
    // unchanged battery reading never dirties the screen.
    let mut status = flipper_ui::StatusSource::new(Duration::from_secs(1));
    // Merged queue so panel buttons and browser clicks take the same path.
    let mut pending_input: Vec<flipper_ui::KeyEvent> = Vec::new();
    // The browser view's presses, kept apart only so a console app in front can tell
    // them from the buttons: those it has to be handed, these the kernel has already
    // delivered. Everywhere else the two are the same thing and are read together.
    let mut pending_remote: Vec<flipper_ui::KeyEvent> = Vec::new();
    let keylog = std::env::var_os("FLIPCTL_KEYLOG").is_some();
    // Whether an app had the panel on the previous turn, so the turn it stops having
    // it can be committed in full.
    let mut was_app_panel = false;

    let report = |frames: u64,
                  started: &Instant,
                  render_total: Duration,
                  commit_total: Duration,
                  commit_worst: Duration| {
        let elapsed = started.elapsed();
        eprintln!("frames        {frames}");
        eprintln!("elapsed       {:.2}s", elapsed.as_secs_f32());
        if frames > 0 {
            eprintln!("render mean   {:.2}ms", render_total.as_secs_f32() * 1000.0 / frames as f32);
            eprintln!("commit mean   {:.2}ms", commit_total.as_secs_f32() * 1000.0 / frames as f32);
            eprintln!("commit worst  {:.2}ms", commit_worst.as_secs_f32() * 1000.0);
            eprintln!("throughput    {:.1} fps sustained", frames as f32 / elapsed.as_secs_f32());
        }
    };

    loop {
        // The app in front asked for the background: for Back on its first step, or,
        // when true, for an Esc it left, which lands on the home screen.
        // A desktop handing a bundle over: list it, start it or front it, and answer.
        // The reply says what was accepted, not what came of it: the outcome shows on
        // the panel as it does for a launch from the list.
        #[cfg(feature = "wayland")]
        let asked_leave = shell.ipc_tick(&mut ipc);
        #[cfg(not(feature = "wayland"))]
        shell.ipc_tick(&mut ipc);

        // A recording ends when its app hangs up or quits. Its app coming back to the
        // front holds it, before that app's first frame is committed, so the recorder
        // never films itself.
        #[cfg(feature = "wayland")]
        shell.rec_tick();

        // An app's keyboard outlives nothing: the app that asked has gone, or is no
        // longer the one in front, so nobody is waiting for the text.
        #[cfg(feature = "wayland")]
        if matches!(&shell.keyboard.purpose, KbFor::App { name, .. } if shell.hosting.wl_front.as_deref() != Some(name.as_str()))
        {
            shell.app_kb_done(None);
        }

        #[cfg(feature = "remote")]
        if let Some(view) = shell.web.view.as_mut() {
            // A browser opening mid-idle needs the screen as it stands; nothing
            // has changed, so nothing would otherwise be sent.
            if view.take_new_viewer() {
                // Whichever of the two is actually on the glass. Under an app that
                // is the app's last frame; our own buffer holds the screen it
                // covered, and sending that is how a viewer ended up watching a
                // spinner over an app that had already started.
                let showing: &[flipper_ui::pixel::Gray8] = if shell.web.app_frame_seen.is_empty() {
                    &shell.frame
                } else {
                    &shell.web.app_frame_seen
                };
                if !showing.is_empty() {
                    eprintln!(
                        "remote viewer  connected, sending the current {} frame",
                        if shell.web.app_frame_seen.is_empty() { "panel" } else { "app" }
                    );
                    view.commit(
                        Frame::new(showing, PANEL_W, PANEL_H),
                        flipper_ui::Rect::new(0, 0, PANEL_W, PANEL_H),
                    )?;
                }
            }
            while let Some(event) = view.poll() {
                // Kept apart from the buttons until the console block has had them:
                // a simulated press has reached nothing yet, where a real one has
                // already been delivered to the VT by the kernel.
                pending_remote.push(event);
            }
        }
        if let Some(sink) = shell.sink.as_mut() {
            while let Some(event) = sink.poll_key() {
                pending_input.push(event);
            }
        }
        // Not every turn: opening them walks /dev/input.
        if look_for_input && input.is_none() && looked_for_input.elapsed() >= Duration::from_secs(1)
        {
            looked_for_input = Instant::now();
            if let Ok(source) = EvdevSource::open() {
                eprintln!("buttons        appeared");
                input = Some(source);
            }
        }
        if let Some(input) = input.as_mut() {
            while let Some(event) = input.poll() {
                pending_input.push(event);
            }
        }

        // An app that has just started has no window yet, so the compositor cannot be
        // told which one is the app's until it draws. Asked every turn until it takes,
        // which is a single IPC call and stops as soon as it lands.
        #[cfg(feature = "wayland")]
        shell.place_tick();

        // An app that has ended, whether it was asked to or crashed on its own: its
        // card goes, its output goes back, and the panel returns to whatever the app
        // was opened from. A card that leads to a dead process is worse than no card.
        #[cfg(feature = "wayland")]
        shell.reap_tick();

        // The keyboard goes to the workspace that is focused, and placing a window
        // does not focus it: an app moved onto its own output stayed unfocused, so
        // every key went to whichever app had the focus before. Checked here rather
        // than at each launch, because a card coming forward and a window being placed
        // are two ways into the same state, and one IPC call per change is the cost.
        #[cfg(feature = "wayland")]
        shell.focus_tick();

        // How fast each app's output runs, by what is looking at it: the panel, the
        // deck, or nothing. One IPC call per change, and none when nothing changed.
        #[cfg(feature = "wayland")]
        shell.attention_tick();

        // A launch on the last turn means everything still queued predates the app that
        // now has the panel: dropped rather than delivered, because Back and AppSwitch
        // put the front app away and would have retired this one before it ever drew.
        // Emptied here, above the block that consumes the queue: below it, which is
        // where this started, the keys had already been delivered.
        if shell.drop_pending {
            shell.drop_pending = false;
            pending_input.clear();
            pending_remote.clear();
        }

        // The battery, the radios and the modem. Above the front-app block, because
        // an app that borrows the status bar wears what this reads: polled below it,
        // the borrowed bar was lifted once at launch and then said the same thing for
        // as long as the app was in front.
        shell.status_tick(&mut status);

        // The Desktop card follows the HDMI cable. Started while the card is up, kept
        // under the deck, dropped anywhere else.
        shell.hdmi_tick();

        // The browser view's retry is machine work too: a port busy at startup frees
        // up on its own, and waiting for the panel to come back before noticing meant
        // a long app session ran deaf to the end of it.
        // A port that was taken at startup will not stay taken: the usual cause is
        // an older instance still shutting down, and the endpoint carries the two
        // keys the compositor reserves for us, so keep trying rather than running on
        // half deaf.
        #[cfg(feature = "remote")]
        shell.rebind_tick();

        // Housekeeping that belongs to the machine rather than to the screen, and so
        // runs whoever owns the panel. It sits above the front-app section because that
        // section ends in a `continue` once an app is drawing: anything below it is
        // skipped for as long as an app is in front. A launch waiting on its dependency
        // check was skipped exactly that way, so `flipctl open` on a second app answered
        // "starting" and then never started it until a key press took the loop down the
        // other path.
        // Every app is a client of one compositor, so a compositor fault is not one
        // app's problem but all of them at once. Said plainly rather than left as a
        // panel of dead cards, and the next launch starts a new one.
        #[cfg(feature = "wayland")]
        shell.host_tick();

        // The USB-C port, whoever owns the panel: a phone plugged in is news over
        // an app as much as over the menu.
        shell.usb_tick();

        if shell.deps_tick() == Turn::Next {
            continue;
        }

        // The browser page can install and remove too, and it is a different thread
        // with no idea what is on the panel. It is told what is running, so it
        // refuses to delete one of those, and it says when it has changed the
        // folder, so the list here is looked at again rather than going stale.
        #[cfg(feature = "remote")]
        shell.page_tick();

        // The catalogue, whenever the thread that asked for it has an answer. Here
        // rather than in the key handler because it arrives on its own schedule and
        // the tab is showing a notice until it does.
        shell.shop_tick();

        // An install under way. The dialog it was confirmed in is also where it
        // reports, so the question turns into progress in place.
        shell.install_tick();

        // The Apps list, drawn again once it is the screen: after a rediscovery, or
        // the first time it is shown at all. Flag-driven rather than every pass,
        // because handing Slint a fresh model is a change even when the rows are
        // identical, and doing that on a still screen repaints the panel forever.
        shell.app_list_tick();

        // The manager's list, drawn again when it comes back from behind an app it
        // started: the body it draws into is the Apps screen's too.
        shell.manager_tick();

        // The host compositor runs with no input devices at all: flipctl holds the
        // buttons, so every press is forwarded, physical and simulated alike, but for
        // AppSwitch, and Back to an app that does not take it. Those two are what
        // sends an app to the background, and an app that takes Back asks for that
        // itself when it has no step left to go back.
        // Not while the USB-C question is up: it has the panel and the keys.
        #[cfg(feature = "wayland")]
        if shell.front_app_tick(&mut pending_input, &mut pending_remote, keylog, asked_leave, bench)
            == Turn::Next
        {
            continue;
        }

        // Nothing of ours can tell a simulated press from a real one, and nothing of
        // ours should: only the console block cares, because only it has to decide
        // whether the kernel has already delivered the key.
        pending_input.append(&mut pending_remote);

        for event in pending_input.drain(..) {
            // Every key, with the state that decides what happens to it. Behind an
            // environment variable because it is one line per press and the useful
            // question is always "did this reach us at all, and what were we
            // showing": FLIPCTL_KEYLOG=1.
            if keylog {
                eprintln!(
                    "key            {:?} down={} screen={:?} switcher={} front={:?}",
                    event.key,
                    event.down,
                    shell.screen.get_screen(),
                    shell.deck.switcher.is_some(),
                    {
                        #[cfg(feature = "wayland")]
                        {
                            shell.hosting.wl_front.as_deref()
                        }
                        #[cfg(not(feature = "wayland"))]
                        {
                            Option::<&str>::None
                        }
                    }
                );
            }
            if shell.usb.question.is_some() && shell.usb_key(event) == Key::Taken {
                continue;
            }

            #[cfg(feature = "wayland")]
            if matches!(shell.keyboard.purpose, KbFor::App { .. })
                && shell.app_keyboard_key(event) == Key::Taken
            {
                continue;
            }

            if !event.down && shell.release_key(event) == Key::Taken {
                continue;
            }
            // With the deck open, nothing underneath sees a press.
            //
            // The switcher acts on releases, so a press went straight past it to
            // whatever it was drawn over: Back closed the deck on its release and
            // popped a menu level on its press, landing a level above where the
            // user had been. Everything the deck does with a key it does on the way
            // up, so a press has nowhere else to go.
            if shell.deck.switcher.is_some() {
                continue;
            }

            key_at = Some(Instant::now());
            // Report which on-screen slot a soft key sits under, so the log
            // proves the labels line up with the hardware instead of us
            // assuming it.
            let slot = FlipperKey::SOFT_ROW.iter().position(|k| *k == event.key);
            let menu_labels = menu::menu_labels(
                menu::rows(shell.nav.stack.last().unwrap().0)
                    .get(shell.nav.selected as usize)
                    .copied(),
            );
            match slot {
                Some(i) if menu_labels[i].is_empty() => {
                    eprintln!("key {} -> slot {i}, no label", event.key.name())
                }
                Some(i) => {
                    eprintln!("key {} -> slot {i} \"{}\"", event.key.name(), menu_labels[i])
                }
                None => eprintln!("key {}", event.key.name()),
            }
            eprintln!(
                "  handled on   screen={:?} switcher={} stack={}",
                shell.screen.get_screen(),
                if shell.deck.switcher.is_some() { "open" } else { "closed" },
                shell.nav.stack.len()
            );

            // A labelled soft key must do something, or the label is a lie.
            let on_menu_now = shell.screen.get_screen() == Screen::Menu;
            let labels: &[&str; 5] = if on_menu_now { &menu_labels } else { &menu::IDLE_LABELS };
            let labelled_soft = slot.is_some_and(|i| !labels[i].is_empty());

            // Tab belongs to the system, not to whatever is in front. It is
            // handled before the focused app is offered the key, which is what
            // lets a second app be brought forward at all.
            if event.key == FlipperKey::AppSwitch
                && shell.deck.switcher.is_none()
                && shell.app_switch_key() == Key::Taken
            {
                continue;
            }

            // Esc goes home from any of our screens, at any depth, where Back goes one
            // step. It drops at once what Back would drop on the way out of each. A
            // dialog answers Esc with its own button, and nothing still running is
            // left: a profile update, a dependency check, a boot menu action or a boot
            // under way. Acted on at once:
            // the slot carries no label, so there is no press to show first.
            if event.key == FlipperKey::Escape
                && shell.modal.dialog.is_none()
                && matches!(
                    shell.screen.get_screen(),
                    Screen::Menu
                        | Screen::Detail
                        | Screen::Ethernet
                        | Screen::Wifi
                        | Screen::Modem
                        | Screen::Boot
                        | Screen::Apps
                        | Screen::AppLog
                        | Screen::Manager
                        | Screen::ManagerInfo
                )
                && !matches!(&shell.detail_page.live, Some(detail::Live::Profile(p)) if p.busy())
                && !matches!(
                    shell.deps_view.stage.as_ref().filter(|_| !shell.deps_view.detached),
                    Some(Deps::Checking(..))
                )
                && (shell.screen.get_screen() != Screen::Boot
                    || shell.boot_screen.menu.as_ref().is_some_and(|m| m.can_leave()))
            {
                shell.go_home();
                eprintln!("screen         idle (esc)");
                continue;
            }

            if shell.deps_key(event) == Key::Taken {
                continue;
            }

            if shell.modal.dialog.is_some() && shell.dialog_key(event) == Key::Taken {
                continue;
            }

            if shell.ethernet_key(event) == Key::Taken {
                continue;
            }

            if shell.screen.get_screen() == Screen::Wifi && shell.wifi_key(event) == Key::Taken {
                continue;
            }

            if shell.screen.get_screen() == Screen::Idle
                && shell.idle_key(event, started) == Key::Taken
            {
                continue;
            }

            if shell.detail_key(event) == Key::Taken {
                continue;
            }

            let took = match shell.screen.get_screen() {
                Screen::Manager => shell.manager_key(event),
                Screen::ManagerInfo => shell.manager_info_key(event),
                Screen::Apps => shell.app_list_key(event),
                Screen::TextInput => shell.text_input_key(event),
                Screen::Boot => shell.boot_key(event),
                _ => Key::Passed,
            };
            if took == Key::Taken {
                continue;
            }

            shell.menu_key(event, on_menu_now, slot, labelled_soft);
        }

        if let Some((pressed_key, pressed_slot)) = shell.press.expired(Instant::now()) {
            let slot = pressed_slot;
            // The flash has been seen; now do what the button says.
            {
                let key = pressed_key;
                // A dialog's own buttons, resolved before anything else since it
                // was holding every key. Only while it is actually on screen: with
                // an app or the switcher in front it is covered, not asked, and a
                // soft key pressed over there is not an answer to it.
                let covered = shell.deck.switcher.is_some();
                if let Some((choice, port)) = shell.usb.question.take() {
                    shell.usb_act(slot, choice, port);
                } else if let Some(d) = shell.modal.dialog.take().filter(|_| !covered) {
                    shell.dialog_act(slot, d);
                } else if shell.screen.get_screen() == Screen::Wifi {
                    shell.wifi_act();
                } else if shell.screen.get_screen() == Screen::Modem {
                    shell.modem_act(key);
                } else if matches!(shell.screen.get_screen(), Screen::Detail | Screen::Ethernet) {
                    shell.detail_act(key);
                } else if key == FlipperKey::Ok && shell.screen.get_screen() == Screen::Apps {
                    if shell.apps_act() == Turn::Next {
                        continue;
                    }
                } else if (key == FlipperKey::Ok || key == FlipperKey::Run)
                    && shell.screen.get_screen() == Screen::Manager
                    && shell.mgr.install
                {
                    shell.shop_act();
                } else if (key == FlipperKey::Ok || key == FlipperKey::Run)
                    && shell.screen.get_screen() == Screen::Manager
                {
                    shell.manager_act();
                } else if shell.screen.get_screen() == Screen::ManagerInfo {
                    shell.manager_info_act(key);
                } else if key == FlipperKey::Ok && shell.screen.get_screen() == Screen::Idle {
                    shell.screen.set_screen(Screen::Menu);
                    eprintln!("screen         menu");
                } else if key == FlipperKey::Run
                    && slot == Some(4)
                    && shell.screen.get_screen() == Screen::Menu
                {
                    shell.preview_act();
                } else if key == FlipperKey::Ok && shell.screen.get_screen() == Screen::Menu {
                    if shell.menu_act(kernels) == Turn::Next {
                        continue;
                    }
                }
            }
        }

        // The chevron flash is its own timer: it is shorter-lived than a scene
        // change and must not be tangled up with the press flash.
        if shell.nav.arrow.is_some_and(|(_, until)| Instant::now() >= until) {
            shell.nav.arrow = None;
        }

        // Every hosted app's card, once a second, in front or not. Kept out of the
        // front-app block on purpose: it lived there at first, so cards were refreshed
        // only while an app had the panel, which is never true while the deck is open
        // and is the one moment they are looked at.
        #[cfg(all(feature = "wayland", feature = "remote"))]
        // Nothing is on the panel for us, so nobody reads frames: a backgrounded app
        // keeps drawing for its own sake and we stop looking.
        #[cfg(feature = "wayland")]
        if shell.hosting.wl_front.is_none() {
            for app in shell.hosting.wl_apps.iter_mut() {
                app.session.stream(false);
            }
        }

        // Only while the deck is open, and every card it is showing: the neighbours
        // are on screen as strips beside the focused one, and a strip of a picture
        // that stopped moving is exactly what a dead tile looks like. An app with no
        // card in the deck is not photographed into a drawer.
        #[cfg(feature = "wayland")]
        shell.cards_tick();

        // What the cards cost, as a share of one core, so the refresh rate is chosen
        // on a number rather than on a feeling.
        #[cfg(feature = "wayland")]
        shell.card_cost_tick();

        // A second's worth of staleness at most, and only a 36KB copy when there is
        // something in front worth photographing.
        shell.stash_tick();

        // The switcher, while it is open. Its cards are rebuilt on every frame of
        // an animation, which is what an animation is; at rest nothing changes and
        // the loop settles.
        if shell.switcher_tick() == Turn::Next {
            continue;
        }

        // The pad, which only the text-input screen has anything to do with. Read
        // even when another screen is up so a stroke that started elsewhere does
        // not arrive as one enormous jump the moment the keyboard opens.
        shell.pad_tick();

        // The text-input screen. Its cells are rebuilt only when something moved:
        // the number row's wave, a press flash and the caret's blink are the only
        // things that change on their own, and each says so.
        shell.text_input_tick();

        // The boot menu, while it is the screen showing: everything that lands on
        // its own -- the profile read, the popup's two reads, an action finishing,
        // the countdown running out, the boot answering -- and then the view it
        // produces, mapped onto this program's own components.
        shell.boot_tick();

        // Advance the dependency flow. Each stage hands over on its own channel,
        // so nothing here waits on a subprocess.

        // The install log is its own screen: it can outlast several frames and has
        // more lines than a dialog can hold.
        shell.log_tick();

        // An open detail screen repaints when its poller has something new, and
        // on the frame after a key moved its scroll.
        shell.detail_tick();

        // A screen's pollers belong to the screen, so they are dropped here rather
        // than at each way out of it. Every exit was supposed to do it itself and
        // only the Escape key ever did: leaving the 5G Modem page through the deck
        // left four subprocesses every two seconds running against a screen nobody
        // was looking at, for as long as the session lasted.
        //
        // The deck counts as still being on the screen underneath it. It is an
        // overlay the user comes back from, and dropping the watch there would put
        // them back on a page frozen at whatever it last read.
        //
        // One case this does not catch: an app in front leaves the screen enum
        // alone, by design -- an app draws its own screen and there is none of ours
        // for it to be. A page whose app was launched over it keeps polling.
        if shell.detail_page.live.is_some()
            && !matches!(
                shell.screen.get_screen(),
                Screen::Detail | Screen::Ethernet | Screen::Modem | Screen::Switcher
            )
        {
            shell.detail_page.live = None;
            shell.detail_page.eth_open = false;
            shell.detail_page.eth_scroll = 0.0;
        }
        // Stepped out of rather than backed out of: the deck, an app launched over
        // it, anything that changes the screen without the menu's own Back. Same
        // principle as a screen's pollers, and the same two exceptions -- the deck
        // is an overlay the user returns from, and a rename is this menu's own
        // keyboard with its list still behind it.
        if shell.boot_screen.menu.is_some()
            && !matches!(shell.screen.get_screen(), Screen::Boot | Screen::Switcher)
            && !(shell.screen.get_screen() == Screen::TextInput
                && matches!(shell.keyboard.purpose, KbFor::Profile(_)))
        {
            shell.close_boot();
        }
        if shell.wifi_page.live.is_some()
            && !matches!(shell.screen.get_screen(), Screen::Wifi | Screen::Switcher)
            // The passphrase keyboard is this page's own: the scan list is still
            // open behind it and the join it is collecting for needs the watcher.
            && !(shell.screen.get_screen() == Screen::TextInput
                && matches!(shell.keyboard.purpose, KbFor::Passphrase { .. }))
        {
            shell.wifi_page.live = None;
            shell.wifi_page.op = None;
            shell.wifi_page.toast = None;
            shell.wifi_page.modal = wifi::Modal::None;
        }

        // A modem came, went, or its entry says something new.
        shell.modem_rows_tick();

        // Radio state moved, so any row whose status reads it has to be rebuilt.
        shell.net_tick();

        // The Wi-Fi page: what landed on its own since the last frame, and then the
        // frame itself.
        shell.wifi_tick(started);

        // Nothing repaints unless something changed, so an unattended run needs
        // a reason to redraw. Reuse the animated-icon cadence.
        let auto_period = if bench {
            Duration::ZERO
        } else {
            Duration::from_millis(timing::ICON_FRAME_MS as u64)
        };
        if auto && last_auto.elapsed() >= auto_period {
            shell.nav.selected = (shell.nav.selected + 1)
                .rem_euclid(menu::rows(shell.nav.stack.last().unwrap().0).len() as i32);
            last_auto = Instant::now();
        }

        shell.home_tick();

        // Keep the selection inside the viewport. Navigation wraps, so jumping
        // from the last row to the first has to scroll all the way back.
        shell.menu_view_tick();

        // A dialog's press flash belongs to its own button, so the row underneath
        // must not fill at the same time.
        shell.screen.set_pressed(shell.press.row_pressed());
        shell.screen.set_arrow_pressed(shell.nav.arrow.map_or(0, |(dir, _)| dir));
        // A notice whose time is up closes, though not while one of its buttons is
        // flashing: that press would then land on the screen underneath once the
        // dialog had gone.
        shell.dialog_view_tick();

        shell.screen.set_detail_pressed_slot(if shell.screen.get_screen() == Screen::Detail {
            shell.press.soft_slot()
        } else {
            -1
        });
        shell.screen.set_detail_row_pressed(
            shell.screen.get_screen() == Screen::Detail && shell.press.row_pressed(),
        );
        let on_modem = shell.screen.get_screen() == Screen::Modem;
        shell.screen.set_modem_pressed_slot(if on_modem { shell.press.soft_slot() } else { -1 });
        shell.screen.set_modem_pressed(on_modem && shell.press.row_pressed());
        shell.screen.set_idle_pressed_slot(shell.press.soft_slot());
        shell.screen.set_menu_pressed_slot(shell.press.soft_slot());
        shell.screen.set_app_pressed_slot(shell.press.soft_slot());
        shell.screen.set_kb_pressed_slot(shell.press.soft_slot());
        // The strip's phase restarts whenever the selection moves. MenuLine.js
        // measures elapsed time from `_selectedAt`, not from a global clock, so the
        // first frame drawn after a row lights up is frame 1. Without the reset a
        // newly selected row can land on frame 0, which is what the unselected row
        // was already showing, and the motion is missed entirely.
        if shell.nav.selected != last_selected {
            last_selected = shell.nav.selected;
            tick = 0;
            icon_tick = Instant::now();
            shell.screen.set_tick(tick);
        } else if icon_tick.elapsed() >= Duration::from_millis(timing::ICON_FRAME_MS as u64) {
            icon_tick = Instant::now();
            tick += 1;
            shell.screen.set_tick(tick);
        }
        // Basic's dolphin: now and then a bubble, typed out while the mouth moves.
        // Leaving the home screen ends whatever the dolphin was saying, greeting included.
        shell.mascot_tick(started);

        slint::platform::update_timers_and_animations();

        // An app that has been started and has not drawn yet. Starting one costs about
        // a second for an interpreter with a runtime to mount and a drawing stack to
        // import, and the panel would otherwise sit on the screen it was opened from
        // with nothing to say it is working.
        #[cfg(feature = "wayland")]
        {
            let starting = shell.hosting.wl_front.is_some() && !shell.hosting.wl_drawn;
            if starting {
                // Phase from the launch, not from the process, so the first turn of
                // the spinner is the moment the app was asked for.
                let step = shell.hosting.wl_since.elapsed().as_millis()
                    / timing::SPIN_FRAME_MS.max(1) as u128;
                let frame = (step % flipper_ui::theme::metric::SPIN_FRAMES.max(1) as u128) as i32;
                if frame != shell.hosting.app_spin {
                    shell.hosting.app_spin = frame;
                    shell.screen.set_app_spin(frame);
                    shell.window.request_redraw();
                }
            }
            if starting != shell.hosting.app_starting {
                shell.hosting.app_starting = starting;
                shell.screen.set_app_starting(starting);
                shell.window.request_redraw();
            }
        }

        // Whose picture the panel is showing. An app that has drawn owns it, and our
        // own UI must not commit over it: the status line ticks once a second, which
        // is damage, which would put the Apps list on top of a running game for a
        // frame every second.
        #[cfg(feature = "wayland")]
        let app_owns_panel = shell.hosting.wl_front.is_some()
            && shell.hosting.wl_drawn
            && shell.usb.question.is_none()
            && !matches!(shell.keyboard.purpose, KbFor::App { .. });
        #[cfg(not(feature = "wayland"))]
        let app_owns_panel = false;

        // Taking the panel back from an app needs the whole panel, not the damage.
        // An app's frame covers all of it, and ours are committed damage-only, so the
        // first frame back would repaint a clock over a game's last picture and leave
        // the rest of it there: the panel reads as blank while the browser view, which
        // takes whole frames, looks perfectly healthy.
        let taking_back = was_app_panel && !app_owns_panel;
        was_app_panel = app_owns_panel;
        // Ours again, so the app's last frame is no longer what anybody is looking
        // at and a viewer arriving now wants our own buffer.
        #[cfg(feature = "remote")]
        if !app_owns_panel {
            shell.web.app_frame_seen.clear();
        }
        if taking_back {
            shell.window.request_redraw();
        }

        // Latency instrumentation: how long from a key being handled to the frame
        // that reflects it being handed to the sinks.
        let render_start = Instant::now();
        // Not drawn at all while an app owns the panel. Rendering our own scene took
        // about 9ms of every frame and went nowhere: the panel had the app's picture
        // and the browser view had the same. Slint paints the whole buffer whenever it
        // does render, and taking the panel back forces one, so nothing is lost.
        let damage =
            if app_owns_panel { None } else { render_into(&shell.window, &mut shell.frame) };
        render_total += render_start.elapsed();
        // Slint is told to treat every render as a new buffer, so `frame` is complete
        // whatever the damage says, and claiming all of it is honest.
        let damage = match (damage, taking_back) {
            (_, true) => Some(flipper_ui::Rect::new(0, 0, PANEL_W, PANEL_H)),
            (other, false) => other,
        };

        if let Some(damage) = damage {
            let commit_start = Instant::now();
            let composed = Frame::new(&shell.frame, PANEL_W, PANEL_H);
            if let Some(sink) = shell.sink.as_mut() {
                if !app_owns_panel {
                    sink.commit(composed, damage)?;
                }
            }
            #[cfg(feature = "wayland")]
            if let Some(tap) = shell.hosting.rec_tap.as_mut().filter(|_| !app_owns_panel) {
                tap.frame(shell.hosting.wl_front.as_deref(), &shell.frame, PANEL_W, PANEL_H);
            }
            #[cfg(feature = "remote")]
            if let Some(view) = shell.web.view.as_mut() {
                if !app_owns_panel {
                    view.commit(composed, damage)?;
                }
            }
            if !app_owns_panel {
                shell.press.seen();
            }
            let took = commit_start.elapsed();
            commit_total += took;
            commit_worst = commit_worst.max(took);
            frames += 1;

            if frames == 1 {
                eprintln!(
                    "first frame committed: {}x{} panel, damage {}x{} at ({}, {})",
                    PANEL_W, PANEL_H, damage.w, damage.h, damage.x, damage.y
                );
                // And to the kernel log, where the rest of the boot is: this is the
                // moment the panel stops being blank, so it is the only line in here
                // worth timestamping against the driver messages around it. The boot
                // menu logs its own progress the same way.
                flipper_ui::logline!("flipctl        first frame on the panel");
            }
            if let Some(t) = key_at.take() {
                eprintln!(
                    "latency        key -> commit {:.1}ms (render {:.1} commit {:.1})",
                    t.elapsed().as_secs_f32() * 1000.0,
                    render_total.as_secs_f32() * 0.0,
                    took.as_secs_f32() * 1000.0
                );
            }
            if frames == 2 {
                match shell.sink.as_ref() {
                    Some(sink) => {
                        eprintln!("flush path    {}", sink.flush_path());
                        eprintln!("fb format     {}", sink.format());
                    }
                    None => eprintln!("flush path    headless, browser only"),
                }
            }
            if max_frames.is_some_and(|max| frames >= max) {
                report(frames, &started, render_total, commit_total, commit_worst);
                return Ok(());
            }
        }

        pace(bench);
    }
}

#[cfg(not(all(feature = "device", feature = "slint")))]
pub fn panel(
    _kms_device: Option<&str>,
    _max_frames: Option<u64>,
    _auto: bool,
    _bench: bool,
    _remote: Option<String>,
    _assets: Option<String>,
    _headless: bool,
    _peer: Option<String>,
    _wayland: bool,
    _kernels: flipper_ui::boot::Kernels,
) -> std::io::Result<()> {
    Err(std::io::Error::other("rebuild with --features device,slint"))
}

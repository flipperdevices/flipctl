//! Walks the flipper-ui component set on the panel, or headlessly to a PNG.
//!
//! Modes:
//!   --panel        DRM/KMS + evdev on the device (needs the `device` feature)
//!   --wayland      a compositor owns the panel; we are a client of it
//!   --png <path>   render one frame and exit (needs the `slint` feature)
//!
//! On the panel: up and down move the selection, ok flashes the press state,
//! back or esc exits.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let value =
        |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();

    if has("--help") || args.is_empty() {
        eprintln!("{}", USAGE);
        return ExitCode::SUCCESS;
    }

    // Hand a bundle to the flipctl that owns the panel. What a bundle's AppRun does
    // when a desktop starts it, so it is in every build.
    if args.first().map(String::as_str) == Some("open") {
        return open_bundle(args.get(1).map(String::as_str));
    }
    if args.first().map(String::as_str) == Some("sd-modes") {
        return sd_modes();
    }
    if args.first().map(String::as_str) == Some("sim-sel") {
        return sim_sel(args.get(1).map(String::as_str));
    }

    let result = if has("--panel") || has("--headless") || has("--wayland") {
        let frames = value("--frames").and_then(|v| v.parse::<u64>().ok());
        // Set before anything opens a device: the GPU path reads it when it loads
        // GBM, and the default it probes for is this board's own render node.
        if let Some(node) = value("--render-node") {
            std::env::set_var("FLIPCTL_RENDER_NODE", node);
        }
        panel(
            value("--kms-device").as_deref(),
            frames,
            has("--auto") || has("--bench"),
            has("--bench"),
            value("--remote"),
            value("--assets"),
            has("--headless"),
            value("--peer"),
            has("--wayland"),
            // Old kernels are hidden unless asked for: see the boot menu.
            if has("--all-kernels") {
                flipper_ui::boot::Kernels::All
            } else {
                flipper_ui::boot::Kernels::Modern
            },
        )
    } else if let Some(path) = value("--png") {
        png(
            &path,
            value("--press").and_then(|v| v.parse::<i32>().ok()),
            value("--screen"),
            value("--select").and_then(|v| v.parse::<i32>().ok()),
            has("--modal"),
        )
    } else {
        eprintln!("{}", USAGE);
        return ExitCode::FAILURE;
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("flipctl: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `flipctl sd-modes`: what the SD card supports and has selected, for System info,
/// which runs it through sudo. Takes no device: it asks the SD card and nothing else.
fn sd_modes() -> ExitCode {
    use flipper_ui::sysinfo;
    match sysinfo::sd_disk().and_then(|disk| sysinfo::sd_switch_status(&disk)) {
        Some(status) => {
            print!("{}", sysinfo::sd_switch_of(&status).to_text());
            ExitCode::SUCCESS
        }
        None => ExitCode::FAILURE,
    }
}

/// `flipctl sim-sel [physical|esim]`: which card the board's SIM selector has the M.2
/// modem on, or put it on one. The 5G Modem app runs it through sudo, since only
/// root may open the SoC's GPIO chips.
fn sim_sel(to: Option<&str>) -> ExitCode {
    use flipper_ui::simsel::{self, Card};
    let Some(to) = to else {
        return match simsel::read_here() {
            Some(card) => {
                println!("{}", card.word());
                ExitCode::SUCCESS
            }
            None => ExitCode::FAILURE,
        };
    };
    let Some(card) = Card::from_word(to) else {
        eprintln!("usage: flipctl sim-sel [physical|esim]");
        return ExitCode::from(2);
    };
    match simsel::set_here(card) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("flipctl: sim-sel: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `flipctl open FILE`: the desktop side of the hand-off.
///
/// Exit 0 when the app is on the panel, 1 when flipctl refused, 2 when nothing is
/// listening, so AppRun can tell the three apart.
fn open_bundle(path: Option<&str>) -> ExitCode {
    use flipper_ui::ipc::{send, Reply, Request};
    let Some(path) = path else {
        eprintln!("usage: flipctl open FILE");
        return ExitCode::from(1);
    };
    let path = match std::fs::canonicalize(path) {
        Ok(path) => path,
        Err(e) => {
            eprintln!("flipctl: {path}: {e}");
            return ExitCode::from(1);
        }
    };
    match send(&Request::Open(path)) {
        Reply::Ok(what) => {
            eprintln!("ok {what}");
            ExitCode::SUCCESS
        }
        Reply::Refused(why) => {
            eprintln!("flipctl: {why}");
            ExitCode::from(1)
        }
        Reply::NotRunning => {
            eprintln!("flipctl: not running");
            ExitCode::from(2)
        }
    }
}

/// The app list and an app form supply their own soft labels; the list has none.
#[cfg(feature = "slint")]
const EMPTY_BUTTONS: [String; 0] = [];

const USAGE: &str = "\
usage: flipctl [--panel [--kms-device PATH]] [--png PATH]
       flipctl open FILE
       flipctl sd-modes
       flipctl sim-sel [physical|esim]

  open FILE      put an AppImage on the panel through the running flipctl, which
                 is what a bundle's AppRun does when a desktop starts it
  sd-modes       what the SD card supports and has selected: speeds, power
                 limit, current, command system. Asks the card with CMD6 in
                 check mode, which needs root
  sim-sel        which card the board's SIM selector puts the M.2 modem on, or
                 move it to one. Needs root; the modem reads the card again
                 only when it restarts

  --panel        drive the real 256x144 SPI panel and its buttons
  --wayland      present to the compositor that owns the panel, and take its keys
  --kms-device   override device autodetection (default: probe /dev/dri/card*
                 for the flipper_one_display driver)
  --render-node  which GPU to convert app frames with, e.g. /dev/dri/renderD129
                 (default: this board's node, then /dev/dri/renderD128)
  --frames N     exit after N committed frames, reporting timings
  --auto         advance the selection on a timer, so frames are produced
                 without anyone pressing a button
  --bench        redraw as fast as the panel accepts, to measure the ceiling
  --remote ADDR  also serve the browser view, e.g. [::]:8080
  --headless     serve the browser view only: no KMS, no buttons. Lets cog keep
                 the panel, so the prototype and this can be compared live
  --peer H:P     a host:port running the fake-flipctl2 prototype; / then serves
                 the side-by-side comparison and /device the photo view
  --all-kernels  list every boot entry, including kernels older than the menu
                 shows by default
  --assets DIR   where device.png lives (default: crates/flipper-ui/assets/remote)
  --png PATH     render one frame headlessly and write an 8-bit greyscale PNG
  --screen NAME  with --png, render a menu level: main, network, settings,
                 power, haptics, system-menu or leds; a detail screen by name
                 (system, ethernet, routing, disk, battery, modem, update);
                 manager and manager-info; or the Desktop Computer and Basic
                 home screens, desktop (--select is the animation frame) and
                 basic (--select 1 shows the bubble, 2 with the mouth open)
  --select N     with --screen, which row is selected
  --modal        with --png, draw the airplane-block dialog over the screen
  --press SLOT   with --png, draw soft slot SLOT in its pressed state. The real
                 flash is 30ms, too brief to catch over the remote view

Switches read from the environment, all off unless set:
  FLIPCTL_KEYLOG    every key, and where it was sent
  FLIPCTL_PERFLOG   the per-second cost of hosting an app and of taking cards
  FLIPCTL_FRAMELOG  how much of a captured frame is not black, every tenth one";

#[cfg(feature = "slint")]
mod demo {
    use flipper_ui::leds::Group;
    use flipper_ui::net_leds::Param;
    use flipper_ui::ui::{ListItem, Root};

    pub fn labels(list: &[&str]) -> slint::ModelRc<slint::SharedString> {
        slint::ModelRc::new(slint::VecModel::from(
            list.iter().map(|s| slint::SharedString::from(*s)).collect::<Vec<_>>(),
        ))
    }

    /// The one window, holding both screens. Idle is the root: `view` opens the
    /// menu and `back` returns.
    pub fn build() -> Root {
        let screen = Root::new().expect("create Root");
        apply_menu(&screen, &MAIN, &flipper_ui::net::Net::default());
        screen.set_real_frame(true);
        screen.set_idle_buttons(labels(&IDLE_LABELS));
        screen.set_menu_buttons(labels(&SOFT_LABELS));
        screen
    }

    /// Split a status string into a chevron layout and the value inside it.
    ///
    /// The prototype decides this by matching the status string at draw time, so a
    /// row becomes adjustable purely by saying so in its status. That is a good
    /// contract to keep, because it means an app can ask for the control over the
    /// text protocol without any new field. The matching happens here rather than
    /// in Slint, which has no string predicates.
    ///
    /// Returns (0, status) for a plain status, (1, "ON"/"OFF") for the toggle whose
    /// chevrons hold still, and (2, inner) for any other bracketed value.
    pub fn chevrons_of(status: &str) -> (i32, String) {
        if status == "< ON >" || status == "< OFF >" {
            return (1, status.trim_matches(['<', '>', ' ']).to_string());
        }
        let inner = status
            .strip_prefix('<')
            .and_then(|s| s.strip_suffix('>'))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match inner {
            Some(v) => (2, v.to_string()),
            None => (0, status.to_string()),
        }
    }

    /// The breadcrumb for a screen opened from a menu stack, e.g.
    /// "> Settings > Battery info".
    ///
    /// SubMenuScene derives its trail from the scene stack rather than storing it,
    /// so a nested screen shows the whole path it was reached by.
    pub fn crumb(stack: &[(&'static Menu, i32, i32)], leaf: &str) -> String {
        let mut parts: Vec<&str> =
            stack.iter().map(|(m, _, _)| m.title).filter(|t| !t.is_empty()).collect();
        parts.push(leaf);
        format!("> {}", parts.join(" > "))
    }

    /// Put a menu level on the screen: its rows, its live statuses and its
    /// breadcrumb. Called on every navigation and whenever the radio state moves,
    /// since a status provider reads that.
    /// Whether an app can be hosted at all: a compositor to run it in, and the code
    /// to drive one.
    pub fn can_host_apps() -> bool {
        #[cfg(feature = "wayland")]
        {
            flipper_ui::sway::available()
        }
        #[cfg(not(feature = "wayland"))]
        {
            false
        }
    }

    /// What a row is called. The profile's own row takes the booted profile's kind,
    /// which a clone or a kept build shares with the profile it came from; one of no
    /// kind keeps the row's own label, as the prototype's menu.js does.
    pub fn label(row: &Row) -> &'static str {
        if !matches!(row.act, Act::Profile) {
            return row.label;
        }
        match profile_kind() {
            "media" => "TV Media Box",
            "router" => "Router",
            "basic" => "Basic",
            _ => row.label,
        }
    }

    /// The booted profile's kind, read once.
    fn profile_kind() -> &'static str {
        static KIND: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
        KIND.get_or_init(|| flipper_ui::boot::icon_key(&flipper_ui::sysinfo::booted_profile(), ""))
    }

    /// The rows of `menu` this machine has: everything, less what it cannot do.
    ///
    /// A machine with no `list-profiles` has no profiles to boot into, and one with no
    /// compositor has nothing to host an app in, nor to manage apps for. An entry that
    /// opens an empty screen, or a list whose every row fails to start, is worse than
    /// no entry. Filtered in one place so the keys and the drawing agree: they index
    /// the same list.
    ///
    /// The `5G Modem` row is one entry per modem when there are several, and one
    /// entry when there is one or none.
    pub fn rows(menu: &'static Menu) -> Vec<&'static Row> {
        let modems = || modem_entries().len();
        menu.rows
            .iter()
            .filter(|r| match r.act {
                Act::Boot => flipper_ui::boot::available(),
                // Basic has nothing of its own to open there
                Act::Profile => profile_kind() != "basic",
                Act::Apps | Act::Manager => can_host_apps(),
                Act::Flipctl2 => {
                    flipper_ui::settings::debug_mode()
                        && flipper_ui::old_flipctl_loader::available()
                }
                Act::Sub(m) if std::ptr::eq(m, &LEDS) || std::ptr::eq(m, &HAPTICS) => {
                    flipper_ui::leds::available()
                }
                Act::Anim(_)
                | Act::AnimReset
                | Act::Reboot
                | Act::Shutdown
                | Act::Detail(Detail::Update) => flipper_ui::settings::debug_mode(),
                _ => true,
            })
            .flat_map(|r| {
                std::iter::repeat_n(r, if matches!(r.stat, Stat::Modem) { modems() } else { 1 })
            })
            .collect()
    }

    /// The Network menu's `5G Modem` entries, from what ModemManager last said.
    ///
    /// Held between calls: `rows` asks on every pass of the render loop, and each
    /// answer is a copy of every modem and a walk of /sys/class/rfkill. Worked out
    /// again when ModemManager says something new, and otherwise once a second for
    /// the radio switch, as the status bar reads sysfs.
    pub fn modem_entries() -> Vec<flipper_ui::modem::Entry> {
        type Held = Option<(u64, std::time::Instant, Vec<flipper_ui::modem::Entry>)>;
        thread_local! {
            static HELD: std::cell::RefCell<Held> = const { std::cell::RefCell::new(None) };
        }
        let generation = flipper_ui::modem_manager::generation();
        HELD.with_borrow_mut(|held| match held {
            Some((at, read, entries))
                if *at == generation && read.elapsed() < std::time::Duration::from_secs(1) =>
            {
                entries.clone()
            }
            _ => {
                let entries = flipper_ui::modem::entries(
                    &flipper_ui::modem_manager::modems(),
                    flipper_ui::modem_manager::m2_blocked(),
                );
                *held = Some((generation, std::time::Instant::now(), entries.clone()));
                entries
            }
        })
    }

    /// Which modem the `5G Modem` row at `selected` opens: the entry's port name,
    /// or empty when there is no modem. Counted among the `5G Modem` rows above it,
    /// the same order `apply_menu` names them in.
    pub fn modem_key(visible: &[&'static Row], selected: i32) -> String {
        let nth = visible
            .iter()
            .take(selected.max(0) as usize)
            .filter(|r| matches!(r.stat, Stat::Modem))
            .count();
        modem_entries().get(nth).map(|e| e.key.clone()).unwrap_or_default()
    }

    pub fn apply_menu(screen: &Root, menu: &'static Menu, net: &flipper_ui::net::Net) {
        let modems = modem_entries();
        let mut nth_modem = 0;
        let scrolls = rows(menu).len() > flipper_ui::theme::count::LIST_VISIBLE_ROWS as usize;
        let items: Vec<ListItem> = rows(menu)
            .iter()
            .map(|r| {
                // A menu row is a place, not an app: nothing runs it, so the tag is
                // empty, except on a `5G Modem` entry among several, where it says
                // which port the modem is in.
                let (tag, status) = if matches!(r.stat, Stat::Modem) {
                    nth_modem += 1;
                    let (tag, status) = modems
                        .get(nth_modem - 1)
                        .map(|e| (e.tag.clone(), e.status.clone()))
                        .unwrap_or_default();
                    // Airplane Mode is what blocks the row, so it says that first.
                    (tag, if net.airplane { "Airplane Mode".into() } else { status })
                } else {
                    (String::new(), row_status(&r.stat, net))
                };
                let (chevrons, value) = chevrons_of(&status);
                let (at_start, at_end) = row_ends(&r.stat);
                let status = if chevrons == 0 {
                    let room =
                        flipper_ui::layout::menu_status_room(label(r), &tag, r.icon > 0, scrolls);
                    flipper_ui::layout::menu_status(&status, room)
                } else {
                    status
                };
                ListItem {
                    label: label(r).into(),
                    tag: tag.as_str().into(),
                    status: status.as_str().into(),
                    icon: r.icon,
                    picture: Default::default(),
                    frames: r.frames,
                    chevrons,
                    value: value.as_str().into(),
                    at_start,
                    at_end,
                    dim: false,
                    bar: false,
                    bar_fill: 0.0,
                    bar_text_x: 0.0,
                }
            })
            .collect();
        screen.set_total(items.len() as i32);
        screen.set_items(slint::ModelRc::new(slint::VecModel::from(items)));
        // The main menu's title is empty, which is also how MenuBody knows to use
        // the higher container anchor and draw no trail.
        screen.set_breadcrumb(menu_trail(menu).as_str().into());
        // Desktop's row heads the main menu as a card (Figma 7047:240431). Its line
        // comes from the loop's HDMI watch and keeps its last value in between.
        let head = std::ptr::eq(menu, &MAIN)
            && profile_kind() == "desktop"
            && rows(menu).first().is_some_and(|r| matches!(r.act, Act::Profile));
        screen.set_menu_head_card(head);
    }

    /// The Desktop card's line: the HDMI or DP mode, or that nothing is plugged in.
    /// Opens the DRM devices, so it runs on a watch, not on the render loop.
    pub fn hdmi_info() -> String {
        #[cfg(feature = "device")]
        if let Some(mode) = flipper_ui::kms::external_mode() {
            return mode;
        }
        "Waiting for connection...".into()
    }

    /// "> Settings > Power": every title from the main menu down to this one.
    pub fn menu_trail(menu: &'static Menu) -> String {
        fn path(from: &'static Menu, to: &'static Menu, out: &mut Vec<&'static str>) -> bool {
            if std::ptr::eq(from, to) {
                return true;
            }
            for row in from.rows {
                if let Act::Sub(next) = row.act {
                    out.push(next.title);
                    if path(next, to, out) {
                        return true;
                    }
                    out.pop();
                }
            }
            false
        }
        let mut parts = Vec::new();
        if menu.title.is_empty() || !path(&MAIN, menu, &mut parts) {
            return if menu.title.is_empty() { String::new() } else { format!("> {}", menu.title) };
        }
        format!("> {}", parts.join(" > "))
    }

    /// The idle screen's soft keys: none. Ok opens the menu, where desktop.js also
    /// had Menu on slot 1 and its boot target's shortcut on slot 4.
    pub const IDLE_LABELS: [&str; 5] = ["", "", "", "", ""];

    /// What activating a row does.
    ///
    /// The prototype expresses this as a factory function per row that returns a
    /// scene, plus `onToggle` for rows that flip a value instead. The set of
    /// things a factory can do is small and closed, so here it is an enum: a
    /// closure returning `Box<dyn Scene>` would buy nothing while there is no
    /// scene stack to put the result on.
    pub enum Act {
        /// Push a submenu.
        Sub(&'static Menu),
        /// Flip airplane mode. Responds to left, right and ok alike, because the
        /// prototype routes all three into `onToggle`.
        Airplane,
        /// Flip debug mode, which shows Testing in the main menu and Reinstall
        /// Flipper OS under Settings. Saved, so it survives a reboot.
        DebugMode,
        /// The app list, which this binary discovers at startup rather than
        /// declaring in the table.
        Apps,
        /// The app manager: what is installed, what each one occupies, and taking
        /// one away.
        Manager,
        /// Reboot. menu.js POSTs /api/system/reboot and pushes no scene.
        Reboot,
        /// Turn the machine off. Like Reboot, nothing is drawn afterwards: the
        /// handover stops us and the last frame stays on the panel.
        Shutdown,
        /// Open one of the detail screens.
        Detail(Detail),
        /// The boot menu, which lists the bootable profiles.
        Boot,
        /// The Wi-Fi page: the radio, the network in use, and the lists a person
        /// joins one from.
        Wifi,
        /// Ask which capability set the USB-C port offers a device it powers.
        UsbPower,
        /// One LED group's brightness, which left and right step.
        Led(Group),
        /// One timing of the network LEDs' animation, which left and right step.
        Anim(Param),
        /// Every animation timing back to its default.
        AnimReset,
        /// Hand the panel to the flipctl2 prototype: stop this build, start the
        /// browser that draws that one. There is no way back from the panel,
        /// which is what makes it a testing row rather than a menu entry.
        Flipctl2,
        /// A row with nothing behind it yet. It says so, with its own name, rather
        /// than silently doing nothing.
        Unported,
        /// The booted profile's own row, named for the profile (see [`label`]).
        /// Nothing behind it yet in any of them, so it says so as `Unported` does.
        Profile,
    }

    /// Which detail screen a row opens.
    ///
    /// Each one owns a background poller at the prototype's own cadence and a row
    /// builder that mirrors what its scene draws.
    #[derive(Copy, Clone, PartialEq, Eq, Debug)]
    pub enum Detail {
        System,
        Ethernet,
        Routing,
        Disk,
        Battery,
        Modem,
        Update,
        Profile,
        /// Under System info, from its own soft key rather than a menu row.
        Revisions,
    }

    impl Detail {
        /// The breadcrumb crumb, which is also the screen's name.
        pub fn title(self) -> &'static str {
            match self {
                Detail::System => "System Info",
                Detail::Ethernet => "Ethernet",
                Detail::Routing => "Routing Info",
                Detail::Disk => "Disk Info",
                Detail::Battery => "Battery Info",
                Detail::Modem => "5G Modem",
                Detail::Update => "Reinstall Flipper OS",
                Detail::Profile => "Update Flipper OS",
                Detail::Revisions => "Software Revisions",
            }
        }
    }

    /// Where a row's status text comes from.
    ///
    /// The prototype attaches a `statusProvider` closure that runs every frame.
    /// These are the three it actually uses, named so the value can be computed
    /// from live state at apply time.
    pub enum Stat {
        None,
        /// `< ON >` / `< OFF >`, which MenuLine renders with chevrons.
        Airplane,
        /// OFF when the radio is off, else the SSID, else "Not connected".
        Wifi,
        /// "Connected" with a cable in a port, "Connected (USB)" with only the USB
        /// gadget up, else "Not connected", as the status bar tells them apart.
        Ethernet,
        /// What a `5G Modem` entry's modem is doing. One row in the table stands for
        /// one entry per modem: `rows` repeats it and `apply_menu` names each, from
        /// `flipper_ui::modem::entries`.
        Modem,
        /// The capability set the USB-C port is offering.
        UsbPower,
        /// An LED group's brightness, between chevrons.
        Led(Group),
        /// An animation timing, between chevrons.
        Anim(Param),
        /// `< ON >` / `< OFF >` for debug mode.
        DebugMode,
    }

    pub struct Row {
        pub label: &'static str,
        /// Index into the icon table in list.slint. 0 draws no icon.
        pub icon: i32,
        /// Frames in the icon's strip, 1 for a static icon.
        pub frames: i32,
        pub stat: Stat,
        pub act: Act,
    }

    pub struct Menu {
        /// The breadcrumb crumb for this level. Empty for the main menu, which
        /// draws no trail and sits 3px higher because of it.
        pub title: &'static str,
        pub rows: &'static [Row],
    }

    /// The Network submenu, copied from menu.js `networkMenu`.
    ///
    /// Row order, icons and status providers are all as they are there. Airplane
    /// mode leads because it gates the two rows below it.
    #[rustfmt::skip]
    pub static NETWORK: Menu = Menu {
        title: "Network",
        rows: &[
            Row { label: "Airplane Mode", icon: 9, frames: 10, stat: Stat::Airplane, act: Act::Airplane },
            Row { label: "Routing Info", icon: 10, frames: 1, stat: Stat::None, act: Act::Detail(Detail::Routing) },
            Row { label: "5G Modem", icon: 11, frames: 1, stat: Stat::Modem, act: Act::Detail(Detail::Modem) },
            Row { label: "Wi-Fi", icon: 12, frames: 1, stat: Stat::Wifi, act: Act::Wifi },
            Row { label: "Ethernet", icon: 13, frames: 1, stat: Stat::Ethernet, act: Act::Detail(Detail::Ethernet) },
        ],
    };

    /// The Settings submenu, copied from menu.js `settingsMenu`.
    ///
    /// No icons: unlike `networkMenu`, that function sets no icon map, so every
    /// row here is label-only and the label starts where the icon would end.
    /// "System Info" has no factory in the prototype either.
    /// Whether a submenu is one the app switcher tracks.
    ///
    /// Network and Settings, which is what the prototype marks as apps: they are
    /// places a person settles into and comes back to, unlike Files or the boot
    /// menu, which are errands.
    pub fn is_card_menu(menu: &'static Menu) -> bool {
        std::ptr::eq(menu, &NETWORK) || std::ptr::eq(menu, &SETTINGS)
    }

    /// The tracked submenu with this title.
    pub fn card_menu(title: &str) -> Option<&'static Menu> {
        [&NETWORK, &SETTINGS].into_iter().find(|menu| menu.title == title)
    }

    /// Settings in the MCU's categories (Figma 6553:228879). Display and About have
    /// nothing on this side yet and say so when opened.
    #[rustfmt::skip]
    pub static SETTINGS: Menu = Menu {
        title: "Settings",
        rows: &[
            Row { label: "Display", icon: 15, frames: 1, stat: Stat::None, act: Act::Unported },
            Row { label: "Power", icon: 16, frames: 1, stat: Stat::None, act: Act::Sub(&POWER) },
            Row { label: "Haptics & LEDs", icon: 17, frames: 1, stat: Stat::None, act: Act::Sub(&HAPTICS) },
            Row { label: "System", icon: 18, frames: 1, stat: Stat::None, act: Act::Sub(&SYSTEM) },
            Row { label: "About", icon: 19, frames: 1, stat: Stat::None, act: Act::Unported },
            Row { label: "App Manager", icon: 0, frames: 1, stat: Stat::None, act: Act::Manager },
        ],
    };

    #[rustfmt::skip]
    pub static POWER: Menu = Menu {
        title: "Power",
        rows: &[
            Row { label: "Battery Info", icon: 0, frames: 1, stat: Stat::None, act: Act::Detail(Detail::Battery) },
            Row { label: "USB-C1 Power Out", icon: 0, frames: 1, stat: Stat::UsbPower, act: Act::UsbPower },
        ],
    };

    #[rustfmt::skip]
    pub static HAPTICS: Menu = Menu {
        title: "Haptics & LEDs",
        rows: &[
            Row { label: "LED Brightness", icon: 0, frames: 1, stat: Stat::None, act: Act::Sub(&LEDS) },
        ],
    };

    /// Reboot and Shutdown only in Debug Mode: the power button does both.
    #[rustfmt::skip]
    pub static SYSTEM: Menu = Menu {
        title: "System",
        rows: &[
            Row { label: "System Info", icon: 0, frames: 1, stat: Stat::None, act: Act::Detail(Detail::System) },
            Row { label: "Disk Info", icon: 0, frames: 1, stat: Stat::None, act: Act::Detail(Detail::Disk) },
            Row { label: "OS Profiles", icon: 0, frames: 1, stat: Stat::None, act: Act::Boot },
            Row { label: "Update Flipper OS", icon: 0, frames: 1, stat: Stat::None, act: Act::Detail(Detail::Profile) },
            Row { label: "Reinstall Flipper OS", icon: 0, frames: 1, stat: Stat::None, act: Act::Detail(Detail::Update) },
            Row { label: "Debug Mode", icon: 0, frames: 1, stat: Stat::DebugMode, act: Act::DebugMode },
            Row { label: "Reboot", icon: 0, frames: 1, stat: Stat::None, act: Act::Reboot },
            Row { label: "Shutdown", icon: 0, frames: 1, stat: Stat::None, act: Act::Shutdown },
        ],
    };

    /// The brightness of the MCU's Link and Power LED groups. The prototype has none.
    /// Debug mode adds the network LEDs' animation timings.
    #[rustfmt::skip]
    pub static LEDS: Menu = Menu {
        title: "LED Brightness",
        rows: &[
            Row { label: "Link", icon: 0, frames: 1, stat: Stat::Led(Group::Link), act: Act::Led(Group::Link) },
            Row { label: "Power", icon: 0, frames: 1, stat: Stat::Led(Group::Power), act: Act::Led(Group::Power) },
            Row { label: "Fade In", icon: 0, frames: 1, stat: Stat::Anim(Param::FadeIn), act: Act::Anim(Param::FadeIn) },
            Row { label: "Breathe", icon: 0, frames: 1, stat: Stat::Anim(Param::Breathe), act: Act::Anim(Param::Breathe) },
            Row { label: "Floor", icon: 0, frames: 1, stat: Stat::Anim(Param::Floor), act: Act::Anim(Param::Floor) },
            Row { label: "Solid", icon: 0, frames: 1, stat: Stat::Anim(Param::Solid), act: Act::Anim(Param::Solid) },
            Row { label: "Fade Out", icon: 0, frames: 1, stat: Stat::Anim(Param::FadeOut), act: Act::Anim(Param::FadeOut) },
            Row { label: "Reset to Defaults", icon: 0, frames: 1, stat: Stat::None, act: Act::AnimReset },
        ],
    };

    /// The main menu, copied from fake-flipctl2's `menuItems` and its icon maps.
    ///
    /// Slot 0 is the active boot target's app, which is Desktop Computer on a
    /// desktop profile and TV Media Box on that target. Four rows have no static
    /// icon and fall back to frame 0 of their animated strip while unselected,
    /// which is exactly the look the prototype wants.
    ///
    /// No row carries status text: menu.js builds every MenuLine with just a
    /// label, an icon and the active-label nudge. Submenus use the status column;
    /// the main menu does not.
    ///
    /// Files, Router and the two target apps have scenes in the prototype that this
    /// port has not taken yet. Testing goes to the prototype itself rather than
    /// porting its scene. The boot menu and the app manager live under Settings.
    #[rustfmt::skip]
    pub static MAIN: Menu = Menu {
        title: "",
        rows: &[
            Row { label: "Desktop Computer", icon: 1, frames: 1, stat: Stat::None, act: Act::Profile },
            Row { label: "Apps", icon: 3, frames: 9, stat: Stat::None, act: Act::Apps },
            Row { label: "Files", icon: 4, frames: 10, stat: Stat::None, act: Act::Unported },
            Row { label: "Network", icon: 5, frames: 10, stat: Stat::None, act: Act::Sub(&NETWORK) },
            Row { label: "Testing", icon: 6, frames: 9, stat: Stat::None, act: Act::Flipctl2 },
            Row { label: "Settings", icon: 7, frames: 10, stat: Stat::None, act: Act::Sub(&SETTINGS) },
        ],
    };

    /// The status string for a row, given the current radio state.
    ///
    /// Transcribed from the three `statusProvider` closures in networkMenu.
    pub fn row_status(stat: &Stat, net: &flipper_ui::net::Net) -> String {
        match stat {
            Stat::None => String::new(),
            // MenuLine keys its chevron layout off this exact string.
            Stat::Airplane => if net.airplane { "< ON >" } else { "< OFF >" }.into(),
            Stat::DebugMode => {
                if flipper_ui::settings::debug_mode() { "< ON >" } else { "< OFF >" }.into()
            }
            Stat::Ethernet => match flipper_ui::status::ethernet() {
                flipper_ui::Ethernet::Real => "Connected".into(),
                flipper_ui::Ethernet::Usb => "Connected (USB)".into(),
                flipper_ui::Ethernet::Down => "Not connected".into(),
            },
            Stat::Wifi => {
                if !net.wifi_enabled {
                    "OFF".into()
                } else if !net.wifi_connected {
                    "Not connected".into()
                } else if net.ssid.is_empty() {
                    "Connected".into()
                } else {
                    net.ssid.clone()
                }
            }
            // Each entry's own, set by apply_menu.
            Stat::Modem => String::new(),
            Stat::UsbPower => flipper_ui::usb_pd::Port::read()
                .filter(|p| p.powering())
                .and_then(|p| p.sets.get(p.selected).map(|s| s.short()))
                .unwrap_or_default(),
            Stat::Led(group) => flipper_ui::leds::read(*group)
                .map(|v| format!("< {} >", flipper_ui::leds::label(v)))
                .unwrap_or_default(),
            Stat::Anim(p) => format!("< {} >", flipper_ui::net_leds::label(*p)),
        }
    }

    /// Whether a row's value is at the start or the end of its range, where the
    /// chevron pointing past it goes out.
    fn row_ends(stat: &Stat) -> (bool, bool) {
        match stat {
            Stat::Led(group) => match flipper_ui::leds::read(*group) {
                Some(v) => (v == 0, v == u8::MAX),
                None => (false, false),
            },
            Stat::Anim(p) => flipper_ui::net_leds::ends(*p),
            _ => (false, false),
        }
    }

    /// Bottom-bar labels, one per physical soft key, in silkscreen order.
    ///
    /// Index i labels `FlipperKey::SOFT_ROW[i]`, so a label and the key beneath it
    /// are declared once and cannot drift apart. An empty string draws no button.
    ///
    /// The main menu shows none, matching the prototype: its MenuScene has no
    /// button bar at all, and only its power-off modal puts anything there.
    pub const SOFT_LABELS: [&str; 5] = ["", "", "", "", ""];

    /// A menu's soft keys with `row` selected: Play on an LED animation timing,
    /// which shows the effect it adjusts, and none elsewhere.
    pub fn menu_labels(row: Option<&Row>) -> [&'static str; 5] {
        match row.map(|r| &r.act) {
            Some(Act::Anim(_)) => ["", "", "", "", "Play"],
            _ => SOFT_LABELS,
        }
    }
}

/// The five detail screens: their pollers and their row builders.
///
/// Each screen owns a `Watch` at the cadence its prototype scene uses, so opening
/// a screen starts polling and leaving it stops. The row builders mirror what the
/// scenes draw, in the same order, restyled onto label/value rows.
#[cfg(feature = "slint")]
mod detail {
    use std::time::Duration;

    use flipper_ui::boot;
    use flipper_ui::component;
    use flipper_ui::profile_update::{self, Listing, Offer, Profile, Step};
    use flipper_ui::sysinfo::{self, Battery, Disk, Route, System};
    use flipper_ui::ui::DetailRow;
    use flipper_ui::update::{self, Image};
    use flipper_ui::watch::Watch;

    use super::demo::Detail;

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
        channels_rx:
            std::cell::RefCell<Option<std::sync::mpsc::Receiver<Vec<component::DirChannel>>>>,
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
                        *self.listing.borrow_mut() =
                            Some(Err("update-profile did not answer".into()));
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
            if std::thread::Builder::new()
                .name("profile-update".into())
                .spawn(move || job(&tx))
                .is_ok()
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
                .map(
                    |m| if std::env::var_os("FLIPCTL_MASK_IDS").is_some() { masked(m) } else { m },
                );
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
            if self.page == flipper_ui::modem::Page::Sim
                && self.card().is_some()
                && !self.switching()
            {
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
            let lines = flipper_ui::modem::page(
                self.page,
                m.as_ref(),
                self.card(),
                self.speed.borrow().rates,
            );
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
            let iface =
                self.modem().and_then(|m| m.bearer).filter(|b| b.connected).map(|b| b.iface);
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
        screen.set_modem_buttons(super::demo::labels(&m.buttons()));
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
                Detail::Modem => Live::modem(super::demo::modem_key(&[], 0)),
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
                Live::Revisions(_) => {
                    ["", "", "", "QR", self.next_stop(offset).map_or("", |s| s.1)]
                }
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
        let pct =
            if d.total_gb > 0.0 { (d.used_gb / d.total_gb * 100.0).round() as i32 } else { 0 };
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
    fn revisions_table(
        install: &sysinfo::Install,
    ) -> Vec<(&'static str, Vec<(DetailRow, String)>)> {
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
            out.extend(
                u.sources.iter().map(|s| format!("{} {} {}", s.codebase, s.branch, s.revision)),
            );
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
        let total =
            sections.iter().map(|(_, n)| n).sum::<usize>() + sections.len().saturating_sub(1);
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
                let said = if *total > 0 {
                    format!("{got} of {}", update::megabytes(*total))
                } else {
                    got
                };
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
}

/// The Wi-Fi screen's state machine, and the mapping onto Slint's own structs.
///
/// The rows and every measurement they need live in `flipper_ui::wifi`, where a
/// test can build them without a window. What is here is what only this binary
/// has: the pollers a page owns while it is open, which modal is over it, the
/// nmcli write that is out, and the four `From` impls that hand the rows over.
#[cfg(feature = "slint")]
mod wifi {
    pub use flipper_ui::wifi::{
        detail_layout, detail_rows, ensure_visible, fit_password, keep_row_visible,
        next_selectable, one_line, page_rows, passphrase_warning, reason, saved_content_h,
        saved_layout, saved_match, saved_names, saved_rows, selectable, visible_layout,
        visible_rows, whole, Act, DetailAct, DetailView, Layout, SAVED_TAB, VISIBLE_TAB,
    };
    use flipper_ui::wifi::{DetailRow, Details, NetRow, Row, Saved};

    /// The page's pollers, running only while the page is open.
    ///
    /// Dropping this is the prototype's `exit()`: both threads stop, and with them
    /// every `nmcli` this screen was costing.
    pub struct Live {
        pub scan: flipper_ui::wifi::ScanSource,
        pub saved: flipper_ui::watch::Watch<Option<Vec<Saved>>>,
    }

    impl Live {
        pub fn open() -> Self {
            Self {
                scan: flipper_ui::wifi::ScanSource::spawn(),
                saved: flipper_ui::wifi::saved_watch(),
            }
        }

        /// Whether either poller has something new. Both are asked, so neither
        /// keeps a change back until the other moves.
        pub fn take_dirty(&self) -> bool {
            let scan = self.scan.take_dirty();
            let saved = self.saved.take_dirty();
            scan || saved
        }
    }

    /// One of the two list modals: where the cursor is and what is scrolled away.
    #[derive(Default)]
    pub struct List {
        pub selected: i32,
        /// Rows for the visible list, pixels for the saved one. The visible list
        /// sizes its frame to a whole number of rows and so can index by them; the
        /// saved list cannot.
        pub scroll: i32,
    }

    /// The settings modal for one profile.
    pub struct Detail {
        /// The connection's name, which is what every nmcli call takes.
        pub name: String,
        /// The tab's label, which is the SSID where the two differ.
        pub title: String,
        pub selected: i32,
        /// Pixels scrolled off the top.
        pub scroll: i32,
        pub details: Option<Details>,
        /// The read, while it is out.
        pub rx: Option<std::sync::mpsc::Receiver<Details>>,
        /// Whether this profile is the live connection, which is what puts
        /// Disconnect at the top of it.
        pub active: bool,
        /// OK is being held on the passphrase row.
        pub reveal: bool,
    }

    impl Detail {
        /// Open it, and start the read.
        pub fn open(name: &str, title: &str, active: bool) -> Self {
            Self {
                name: name.to_string(),
                title: title.to_string(),
                selected: 0,
                scroll: 0,
                details: None,
                rx: Some(read_details(name)),
                active,
                reveal: false,
            }
        }

        pub fn loading(&self) -> bool {
            self.details.is_none()
        }

        /// Flip Auto Join, and tell NetworkManager.
        ///
        /// Optimistic, like the radio toggles: the row flips on the frame the key
        /// was pressed on and the command runs detached, because
        /// `nmcli connection modify` takes long enough that waiting for it would
        /// show as a stuck row. wifi.js only flips its own copy and leaves the
        /// write for later, so this is the row doing what it says.
        pub fn set_autoconnect(&mut self) {
            let Some(details) = self.details.as_mut() else {
                return;
            };
            details.autoconnect = !details.autoconnect;
            flipper_ui::wifi::set_autoconnect(&self.name, details.autoconnect);
        }

        /// The rows as they stand, for both the key handler and the frame.
        pub fn view(&self) -> DetailView {
            detail_rows(self.details.as_ref(), self.loading(), self.active, self.reveal)
        }
    }

    pub enum Modal {
        None,
        Visible(List),
        Saved(List),
        Details(Detail),
    }

    /// A write that is out, and what its failure means.
    ///
    /// nmcli takes long enough over all of these that the render loop cannot wait
    /// on any of them: a join is ten to twenty-five seconds on a slow AP.
    pub enum Op {
        /// Joining a network whose profile already exists. A failure means the
        /// saved passphrase is no longer the right one, so it asks for a new one.
        JoinSaved(String),
        /// Joining an open network. There is no passphrase to ask for, so a
        /// failure is only worth saying.
        JoinOpen,
        /// Joining with a passphrase that was just typed. A failure goes back to
        /// the keyboard with the reason on it.
        JoinKeyed(String),
        /// Leaving or deleting. Either way the modal closes when it lands.
        Profile,
    }

    /// Read one profile's settings off the render loop.
    pub fn read_details(name: &str) -> std::sync::mpsc::Receiver<Details> {
        let (tx, rx) = std::sync::mpsc::channel();
        let name = name.to_string();
        std::thread::Builder::new()
            .name("wifi-details".into())
            .spawn(move || {
                let _ = tx.send(flipper_ui::wifi::details(&name));
            })
            .ok();
        rx
    }

    /// Run one nmcli write off the render loop.
    pub fn spawn_op(
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> std::sync::mpsc::Receiver<Result<(), String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("wifi-op".into())
            .spawn(move || {
                let _ = tx.send(work());
            })
            .ok();
        rx
    }

    /// The page's rows, as Slint's own struct.
    pub fn row_model(rows: &[Row]) -> slint::ModelRc<flipper_ui::ui::WifiRow> {
        slint::ModelRc::new(slint::VecModel::from(
            rows.iter()
                .map(|r| flipper_ui::ui::WifiRow {
                    kind: r.kind,
                    y: r.y as f32,
                    text: r.text.as_str().into(),
                    value: r.value.as_str().into(),
                    text_x: r.text_x as f32,
                    chevron: r.chevron,
                })
                .collect::<Vec<_>>(),
        ))
    }

    /// A list modal's rows.
    pub fn net_model(rows: &[NetRow]) -> slint::ModelRc<flipper_ui::ui::WifiNetRow> {
        slint::ModelRc::new(slint::VecModel::from(
            rows.iter()
                .map(|r| flipper_ui::ui::WifiNetRow {
                    text: r.text.as_str().into(),
                    security: r.security.as_str().into(),
                    quality: r.quality,
                    divider: r.divider,
                })
                .collect::<Vec<_>>(),
        ))
    }

    /// The settings modal's rows.
    pub fn detail_model(rows: &[DetailRow]) -> slint::ModelRc<flipper_ui::ui::WifiDetailRow> {
        slint::ModelRc::new(slint::VecModel::from(
            rows.iter()
                .map(|r| flipper_ui::ui::WifiDetailRow {
                    kind: r.kind,
                    y: r.y as f32,
                    h: r.h as f32,
                    label: r.label.as_str().into(),
                    value: r.value.as_str().into(),
                    selectable: r.selectable,
                    in_card: r.in_card,
                    toggle: r.toggle,
                    dim: r.dim,
                    nudge: r.nudge,
                })
                .collect::<Vec<_>>(),
        ))
    }
}

/// Break one line of output into lines that fit the log body.
///
/// `[rule] overflow = "wrap"` says long text wraps wherever there is vertical
/// room, and a scrolling log has plenty. Clipping instead loses the end of exactly
/// the lines that matter: apt reports its real problem in one long sentence, and
/// "E: Unable to locate package definitely-not-a-real-packa" is not an error
/// message.
///
/// Breaks at spaces, and splits a single token that cannot fit on its own, because
/// a package name or a path is often longer than the screen and dropping the tail
/// of it would be the same bug again.
#[cfg(feature = "slint")]
fn wrap_log(line: &str) -> Vec<String> {
    use flipper_ui::font::TITLE;
    use flipper_ui::theme::metric::MARGIN_H;

    let budget = flipper_ui::theme::PANEL_W - 2 * MARGIN_H as u16;
    let fits = |s: &str| TITLE.text_width(s) <= budget;

    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in line.split_whitespace() {
        let candidate = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if fits(&candidate) {
            cur = candidate;
            continue;
        }
        if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        // A word too long for a line of its own is cut at the last character that
        // fits, and continues on the next.
        let mut rest = word;
        while !fits(rest) {
            let mut take = rest.len();
            while take > 1 && !fits(&rest[..take]) {
                take -= 1;
                while take > 1 && !rest.is_char_boundary(take) {
                    take -= 1;
                }
            }
            out.push(rest[..take].to_string());
            rest = &rest[take..];
        }
        cur = rest.to_string();
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Go back to a card: an app takes the keys, one of our screens is navigated to.
///
/// Both live in the same stack, so the switcher does not have to know the
/// difference; this is the one place that does.
#[cfg(feature = "slint")]
#[allow(clippy::too_many_arguments)]
fn launch_card(
    screen: &flipper_ui::ui::Root,
    recents: &mut flipper_ui::switcher::Recents,
    stack: &mut Vec<(&'static demo::Menu, i32, i32)>,
    name: &str,
    kind: flipper_ui::switcher::Kind,
    net: &flipper_ui::net::Net,
) {
    use flipper_ui::ui::Screen;
    if kind == flipper_ui::switcher::Kind::App {
        // An app's card is answered where its session is, by the compositor host or
        // by the console. Reaching here means the process is gone: the app was
        // started and is still waiting on a question, so going back to it means
        // going back to where the question is, which is the list.
        recents.open(name, flipper_ui::switcher::Kind::App);
        screen.set_screen(Screen::Apps);
        return;
    }
    if name == MANAGER_TITLE {
        // The list itself is redrawn by the housekeeping pass, which is where every
        // other route back into the manager leaves it too. Settings goes under it,
        // so Close lands where walking in would have.
        recents.open(name, kind);
        stack.truncate(1);
        stack.push((&demo::SETTINGS, 0, 0));
        screen.set_screen(Screen::Manager);
        return;
    }
    let Some(menu) = demo::card_menu(name) else {
        eprintln!("switcher       no screen called {name}");
        recents.close(name);
        return;
    };
    recents.open(name, kind);
    // Back out to the main menu first, so the trail reads the same as it would
    // have if the user had walked here.
    stack.truncate(1);
    stack.push((menu, 0, 0));
    demo::apply_menu(screen, menu, net);
    screen.set_screen(Screen::Menu);
}

/// This decides both what gets photographed and where the switcher's focus starts,
/// and those two have to agree or the stack lies about what you were doing.
#[cfg(feature = "slint")]
/// The card name for one of our own screens, when that is where the user is.
#[cfg(feature = "slint")]
fn open_screen(
    screen: flipper_ui::ui::Screen,
    stack: &[(&'static demo::Menu, i32, i32)],
) -> Option<&'static str> {
    // The manager is a card of its own rather than a menu, so it is named here
    // rather than found in the stack. Its info page counts as being on it: the
    // card leads back to the app you were reading about.
    if matches!(screen, flipper_ui::ui::Screen::Manager | flipper_ui::ui::Screen::ManagerInfo) {
        return Some(MANAGER_TITLE);
    }
    if screen != flipper_ui::ui::Screen::Menu {
        return None;
    }
    stack
        .last()
        .map(|(menu, _, _)| *menu)
        .filter(|menu| demo::is_card_menu(menu))
        .map(|menu| menu.title)
}

/// Which card the panel is showing, if any.
///
/// An app whose question is on screen first, then one of our tracked screens. The
/// apps themselves are hosted, and the one in front is known where the sessions
/// are.
#[cfg(feature = "slint")]
fn front_card(pending: Option<&str>, screen_card: Option<&'static str>) -> Option<String> {
    if let Some(name) = pending {
        return Some(name.to_string());
    }
    screen_card.map(str::to_string)
}

/// Keep the panel as the thumbnail of whatever card is in front.
///
/// Called wherever the front changes, and once a second while it does not: a
/// card's picture is what the user last saw of it, and a card with no picture is a
/// white rectangle with a name on it.
#[cfg(feature = "slint")]
fn stash_front(
    recents: &mut flipper_ui::switcher::Recents,
    front: Option<String>,
    frame: &[flipper_ui::pixel::Gray8],
) {
    if let Some(name) = front {
        recents.snapshot(&name, snapshot_of(frame));
    }
}

/// The panel as it stands, kept as a card's thumbnail.
#[cfg(feature = "slint")]
fn snapshot_of(frame: &[flipper_ui::pixel::Gray8]) -> flipper_ui::switcher::Snapshot {
    std::sync::Arc::new(frame.iter().map(|p| p.0).collect())
}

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
enum PanelOut {
    Kms(flipper_ui::kms::KmsSink),
    #[cfg(feature = "wayland")]
    Wl(flipper_ui::wl_sink::WlSink),
}

#[cfg(all(feature = "device", feature = "slint"))]
impl PanelOut {
    fn commit(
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

/// An app running as a client of the host compositor.
///
/// One headless output and workspace of its own in the shared sway, sized to whatever
/// the app draws at. flipctl reads that output with screencopy, fits the frames to the
/// panel and commits them itself, so the panel never changes hands and there is no
/// handover to get wrong. The app gets no DRM device, no framebuffer, no VT and no
/// input device, which is stronger isolation than the console kind could offer, and is
/// why it has no way to reach HDMI.
#[cfg(feature = "wayland")]
struct WlApp {
    name: String,
    session: flipper_ui::wl::Session,
    /// Which output shows it and which workspace holds it.
    place: flipper_ui::sway::Placement,
    /// Whether the compositor has been told which window is this app's.
    ///
    /// Not true at launch: the window does not exist yet. Asked for until it takes,
    /// which is how an app ends up on its own output rather than wherever focus
    /// happened to be when it finished starting.
    placed: bool,
    /// What it draws at, so its output can be re-moded without asking it again.
    size: (u32, u32),
    /// Whether flipctl paints its status bar over this app's frames.
    status: bool,
    /// Which edge is the app's own top, so the bar goes there rather than on ours.
    rotate: flipper_ui::Rotate,
    /// Whether Back goes to the app, which asks for the background itself.
    takes_back: bool,
}

/// Where flipctl goes when the app in front goes to the background.
#[cfg(feature = "wayland")]
#[derive(Clone, Copy)]
enum Away {
    /// Back on the app's first step: the screen it was started from.
    Back,
    /// AppSwitch: the deck, over the screen it was started from.
    Deck,
    /// An Esc the app left: the home screen.
    Home,
}

#[cfg(feature = "wayland")]
impl WlApp {
    /// Whether `pid` is this app: the process started for it, or one under it, since
    /// the program is a grandchild of that one in a bundle.
    fn owns(&self, pid: u32) -> bool {
        let started = self.session.pid();
        pid == started || flipper_ui::app::ancestors(pid).contains(&started)
    }
}

/// The arguments saved for `name`'s next start, taken so they go to that start only.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
fn take_args(saved: &mut Option<(String, Vec<String>)>, name: &str) -> Vec<String> {
    match saved.take() {
        Some((for_name, args)) if for_name == name => args,
        other => {
            *saved = other;
            Vec::new()
        }
    }
}

/// The Browser app's bundle, by its file name, which is what the catalogue names it.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
const BROWSER_BUNDLE: &str = "browser-aarch64.fap.AppImage";

/// What asking for an app from outside its list came to.
#[cfg(all(feature = "device", feature = "slint"))]
enum Opened {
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

/// Launch a Wayland app in its own compositor, or name the one already running.
/// `args` go to the app itself, after the bundle.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
fn start_hosted(
    entry: &flipper_ui::app::AppEntry,
    apps: &[flipper_ui::app::AppEntry],
    host: &mut Option<flipper_ui::sway::Host>,
    running: &mut Vec<WlApp>,
    args: &[String],
) -> Option<String> {
    // Only ever one copy. A second instance would draw on a second output that nothing
    // reads, so the app would look started and stay invisible.
    if running.iter().any(|a| a.name == entry.name) {
        eprintln!("app            front is {} (already running)", entry.name);
        return Some(entry.name.clone());
    }
    // The runtime's bundle, which begin_app! has already insisted on: this is the
    // launch, so a list that changed since then is the only way it can be missing.
    let via = match flipper_ui::app::launcher_for(apps, entry) {
        Ok(via) => via,
        Err(e) => {
            eprintln!("app            {} {e}", entry.name);
            return None;
        }
    };
    // Somewhere writable to run in: the bundle itself is a read-only image.
    let work = entry.work_dir();
    if let Err(e) = std::fs::create_dir_all(&work) {
        eprintln!("app            {}: cannot make {}: {e}", entry.name, work.display());
        return None;
    }

    // The compositor starts with the first app rather than with flipctl: a device that
    // never hosts anything should not be paying for one.
    if host.is_none() {
        match flipper_ui::sway::Host::start() {
            Ok(started) => {
                eprintln!("host           compositor up for hosted apps");
                *host = Some(started);
            }
            Err(e) => {
                eprintln!("host           no compositor ({e}); {} cannot run", entry.name);
                return None;
            }
        }
    }
    let host = host.as_mut()?;

    // Its own size if it insists on one, the panel's otherwise. Doom renders 320x200
    // and cannot be told otherwise, and here it simply gets an output that shape. A
    // portrait app asks for the panel transposed, which is what makes its page fill the
    // frame: the capture is turned on the way to the glass, so 144 by 256 becomes 256
    // by 144 with nothing resampled.
    let (w, h) = app_size(entry);
    let place = match host.place(w, h) {
        Ok(place) => place,
        Err(e) => {
            eprintln!("app            no output for {}: {e}", entry.name);
            return None;
        }
    };
    let (dir, display) = host.display();
    let (dir, display) = (dir.to_path_buf(), display.to_string());

    // The manifest's own environment last, so it can override what the launch adds.
    let mut env = flipper_ui::bundle::launch_env();
    env.extend(entry.env.iter().cloned());
    match flipper_ui::wl::Session::attach(
        &dir,
        &display,
        &place.output,
        &entry.launch_line(via, args),
        &work,
        w,
        h,
        &env,
        entry.audio,
        entry.rotate,
    ) {
        Ok(session) => {
            eprintln!(
                "app            {} started on {} at {w}x{h}{}",
                entry.name,
                place.output,
                if entry.audio { ", with sound" } else { "" }
            );
            running.push(WlApp {
                name: entry.name.clone(),
                session,
                place,
                placed: false,
                size: (w, h),
                status: entry.status,
                rotate: entry.rotate,
                takes_back: entry.takes_back(via),
            });
            Some(entry.name.clone())
        }
        Err(e) => {
            eprintln!("app            {} did not start: {e}", entry.name);
            host.release(place, w, h);
            None
        }
    }
}

/// The size a hosted app draws at, and what its output is made.
///
/// The panel's own shape unless the app asks for one. A portrait app asks for nothing
/// and gets the panel transposed: its page is 144 across and 256 down, read with the
/// device turned, so the output is that shape and the capture is turned onto the glass.
/// An app that names a size gets exactly that, rotation or not -- it has said what it
/// draws and is taken at its word.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
fn app_size(entry: &flipper_ui::app::AppEntry) -> (u32, u32) {
    let (pw, ph) = (u32::from(flipper_ui::PANEL_W), u32::from(flipper_ui::PANEL_H));
    entry.size.unwrap_or(match entry.rotate {
        flipper_ui::Rotate::None => (pw, ph),
        _ => (ph, pw),
    })
}

/// Where the portrait bar sits in flipctl's own scene, in panel coordinates.
///
/// `Root` parks a `PortraitBar` in its bottom-left corner when `portrait_strip` is set, and
/// this is that corner. The two numbers are a contract with `root.slint`: the bar is
/// `status_bar_h` tall and sits against the bottom edge, so its top is the panel's height
/// less that. A landscape `Root` is 256 wide, so the strip is read from `x` 0..143 - the
/// turned page's width - rather than to the scene's edge.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
fn portrait_strip_at() -> (usize, usize) {
    (0, usize::from(flipper_ui::PANEL_H) - flipper_ui::theme::metric::STATUS_BAR_H as usize)
}

/// The status bar a turned app wears, at the width a portrait page has.
///
/// Drawn by the framework's own `PortraitBar` - which is the same `StatusBar` the landscape
/// screen draws, at 144 columns instead of 256 - and lifted out of flipctl's scene. The
/// platform here hands out one window and `set_platform` may only be called once, so the
/// component cannot be rendered by itself; drawing it into the scene at a known corner and
/// cutting it out is the same route the landscape bar takes, where the scene is rendered and
/// its top rows are kept.
///
/// `None` when the scene would not render. A black strip is a bar nobody can read, and
/// handing one back would leave the caller thinking it had a bar to show until the status
/// next moved.
///
/// This used to be drawn by hand in Rust, in the built-in `TITLE` face on a strip of its own,
/// which made two bars that disagreed about their ground, their ink, their icons and their
/// typeface. There is one bar now, and a change to `statusbar.slint` reaches both.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
fn portrait_status(
    window: &slint::platform::software_renderer::MinimalSoftwareWindow,
    screen: &flipper_ui::ui::Root,
    long: u16,
) -> Option<Vec<flipper_ui::Gray8>> {
    use flipper_ui::theme::metric::STATUS_BAR_H;

    let (px, py) = portrait_strip_at();
    let (pw, tall) = (usize::from(long), STATUS_BAR_H as usize);

    // Ask for the bar, render the scene, and put the flag back: the scene is flipctl's own
    // screen and must not keep a bar parked in its corner.
    screen.set_portrait_strip(true);
    window.request_redraw();
    let mut frame = Vec::new();
    let drawn = flipper_ui::slint_render::render_into(window, &mut frame).is_some();
    screen.set_portrait_strip(false);
    window.request_redraw();

    if !drawn {
        return None;
    }
    let mut strip = vec![flipper_ui::Gray8::BLACK; pw * tall];
    // The render is the panel's shape, so a row of the strip is `PANEL_W` into the frame.
    let stride = usize::from(flipper_ui::PANEL_W);
    for y in 0..tall {
        for x in 0..pw {
            if let Some(px_v) = frame.get((py + y) * stride + px + x) {
                strip[y * pw + x] = *px_v;
            }
        }
    }
    Some(strip)
}

/// Paint a status strip along the edge that is the app's top.
///
/// The frame is the panel's, landscape; the strip is the app's, so for a turned app
/// every pixel moves. Written as one loop over the strip rather than three cases over
/// the frame: the strip is 13 by 144 and the arithmetic is the only difference.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
fn paint_status(
    frame: &mut [flipper_ui::Gray8],
    strip: &[flipper_ui::Gray8],
    long: u16,
    turn: flipper_ui::Rotate,
) {
    use flipper_ui::theme::metric::STATUS_BAR_H;
    let (pw, ph) = (usize::from(flipper_ui::PANEL_W), usize::from(flipper_ui::PANEL_H));
    let tall = STATUS_BAR_H as usize;
    for y in 0..tall {
        for x in 0..usize::from(long) {
            let Some(&ink) = strip.get(y * usize::from(long) + x) else {
                continue;
            };
            let (fx, fy) = match turn {
                // Landscape: the strip is the top rows as it stands.
                flipper_ui::Rotate::None => (x, y),
                // The panel's left edge is the app's top, so the strip runs down it,
                // turned the way the device is held: its start is at the bottom of the
                // panel and its rows run outward. The obvious mapping puts it upside
                // down, which is how this was found.
                flipper_ui::Rotate::Left => (y, ph - 1 - x),
                // The other edge, mirrored: `turn_from_xrgb`'s right case puts the page's
                // top on the panel's right-hand column, so the strip runs down that column
                // and its rows go across. `pw - 1 - y` is the column and `x` the row, which
                // is the same piece of frame `Left` covers, reflected. The mapping this
                // replaces turned the strip a further 180 degrees.
                flipper_ui::Rotate::Right => (pw - 1 - y, x),
            };
            if fx < pw && fy < ph {
                frame[fy * pw + fx] = ink;
            }
        }
    }
}

/// A greyscale frame as an image Slint can draw.
#[cfg(feature = "slint")]
fn grey_image(grey: &[u8], w: u16, h: u16) -> slint::Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(u32::from(w), u32::from(h));
    for (px, v) in buffer.make_mut_slice().iter_mut().zip(grey.iter()) {
        *px = slint::Rgb8Pixel { r: *v, g: *v, b: *v };
    }
    slint::Image::from_rgb8(buffer)
}

/// Put a choice popup's layout on the window.
#[cfg(feature = "slint")]
fn apply_choice(screen: &flipper_ui::ui::Root, choice: &flipper_ui::popup::Choice) {
    let v = flipper_ui::popup::view(choice);
    let lines = |lines: &[flipper_ui::popup::Line]| {
        slint::ModelRc::new(slint::VecModel::from(
            lines
                .iter()
                .map(|l| flipper_ui::ui::ChoiceLine {
                    x: l.x as f32,
                    y: l.y as f32,
                    text: l.text.as_str().into(),
                })
                .collect::<Vec<_>>(),
        ))
    };
    screen.set_choice_view(flipper_ui::ui::ChoiceView {
        x: v.x as f32,
        y: v.y as f32,
        w: v.w as f32,
        h: v.h as f32,
        title: v.title.text.as_str().into(),
        title_x: v.title.x as f32,
        title_y: v.title.y as f32,
        row_x: v.row_x as f32,
        row_w: v.row_w as f32,
        sel_y: v.sel_y as f32,
    });
    screen.set_choice_hints(lines(&v.hints));
    screen.set_choice_rows(slint::ModelRc::new(slint::VecModel::from(
        v.rows
            .iter()
            .map(|r| flipper_ui::ui::ChoiceRow {
                y: r.y as f32,
                text: r.text.as_str().into(),
                note: r.note.as_str().into(),
                note_x: r.note_x as f32,
                rule: r.rule,
            })
            .collect::<Vec<_>>(),
    )));
}

/// The question the USB-C port asks, about the port as it was read.
#[cfg(feature = "slint")]
/// One card, with its picture converted once and kept.
///
/// The cache holds the snapshot itself rather than its address. It used to key on
/// `Arc::as_ptr`, which is a bug with a memorable signature: when a snapshot is
/// dropped the allocator hands the same 36KB block to the next one, so a brand new
/// frame matched the entry holding the *previous* picture. A clock's seconds jumped
/// about and a game's card looped through a handful of old frames, for as long as the
/// addresses kept being recycled, which at ten cards a second is always. Holding the
/// `Arc` keeps the address alive, so identity means what it says.
#[cfg(feature = "slint")]
fn card_of(
    p: &flipper_ui::switcher::Placed,
    cache: &mut Vec<(flipper_ui::switcher::Snapshot, slint::Image)>,
) -> flipper_ui::ui::SwitchCard {
    use flipper_ui::theme::{PANEL_H, PANEL_W};

    let image = match p.snapshot.as_ref() {
        Some(grey) => {
            if let Some((_, image)) =
                cache.iter().find(|(held, _)| std::sync::Arc::ptr_eq(held, grey))
            {
                image.clone()
            } else {
                let image = grey_image(grey, PANEL_W, PANEL_H);
                // A couple of cards' worth is all that is ever live; anything
                // older belongs to a snapshot nothing points at any more.
                if cache.len() >= 8 {
                    cache.remove(0);
                }
                cache.push((grey.clone(), image.clone()));
                image
            }
        }
        None => slint::Image::default(),
    };

    flipper_ui::ui::SwitchCard {
        name: p.name.as_str().into(),
        x: p.state.x as f32,
        y: p.state.y as f32,
        w: p.state.w as f32,
        h: p.state.h as f32,
        r_tl: p.state.r_tl as f32,
        r_tr: p.state.r_tr as f32,
        r_bl: p.state.r_bl as f32,
        r_br: p.state.r_br as f32,
        alpha: p.alpha,
        pos_clamped: p.pos_clamped,
        image,
        image_alpha: p.image_alpha,
        img_x: p.img_x as f32,
        img_y: p.img_y as f32,
        deep: p.deep,
        killing: p.killing,
    }
}

/// Hand the boot menu's view to Slint.
///
/// The menu decided all of this; what is left here is the mapping onto Root's own
/// generated types, which the boot menu image cannot share because its components
/// are its own.
#[cfg(feature = "slint")]
fn apply_boot(screen: &flipper_ui::ui::Root, menu: &flipper_ui::boot_menu::BootMenu) {
    let view = menu.view();

    let rows: Vec<flipper_ui::ui::BootRow> = view
        .rows
        .iter()
        .map(|r| flipper_ui::ui::BootRow {
            label: r.label.as_str().into(),
            status: r.status.as_str().into(),
            icon: r.icon,
            icon_w: r.icon_w,
            icon_h: r.icon_h,
            auto: r.auto,
            medium: r.medium,
        })
        .collect();
    screen.set_boot_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    screen.set_boot_selected(view.selected);
    screen.set_boot_scroll(view.scroll);
    screen.set_boot_countdown(view.countdown);
    screen.set_boot_remaining(view.remaining);
    screen.set_boot_loading(view.loading);
    screen.set_boot_spin_frame(view.spin_frame);
    screen.set_boot_buttons(demo::labels(&view.buttons));

    screen.set_boot_popup_open(view.popup_open);
    screen.set_boot_popup_title(view.popup_title.as_str().into());
    screen.set_boot_popup_icon(view.popup_icon);
    // The popup header uses the larger 14x14 icons, not the row's.
    screen.set_boot_popup_icon_w(14.0);
    screen.set_boot_popup_icon_h(14.0);
    screen.set_boot_popup_size_number(view.size_num.as_str().into());
    screen.set_boot_popup_size_unit(view.size_unit.as_str().into());
    screen.set_boot_popup_show_size(view.show_size);
    screen.set_boot_popup_size_slot_w(view.size_slot_w);
    screen.set_boot_popup_w(view.popup_w);
    screen.set_boot_popup_body_h(view.popup_body_h);
    screen.set_boot_popup_scroll_total(view.popup_scroll_total);
    screen.set_boot_popup_scroll_visible(view.popup_scroll_visible);
    screen.set_boot_popup_scroll_offset(view.popup_scroll_offset);
    let lines: Vec<flipper_ui::ui::BootPopupRow> = view
        .popup_lines
        .iter()
        .map(|l| flipper_ui::ui::BootPopupRow {
            kind: l.kind,
            y: l.y,
            text: l.text.as_str().into(),
            selected: l.selected,
            heart: l.heart,
            at_start: l.at_start,
            at_end: l.at_end,
            value: l.value.as_str().into(),
        })
        .collect();
    screen.set_boot_popup_rows(slint::ModelRc::new(slint::VecModel::from(lines)));
    let message: Vec<slint::SharedString> =
        view.popup_message.iter().map(|m| m.as_str().into()).collect();
    screen.set_boot_popup_message(slint::ModelRc::new(slint::VecModel::from(message)));
    screen.set_boot_popup_hint(view.popup_button.as_str().into());
}

/// The width a keyboard warning wraps at.
#[cfg(feature = "slint")]
const KB_WARNING_W: i32 = flipper_ui::PANEL_W as i32 - 2 * flipper_ui::theme::metric::MARGIN_H;

/// The width of a dialog's text, and how many of its lines fit the frame.
#[cfg(feature = "slint")]
const DIALOG_TEXT_W: i32 =
    flipper_ui::theme::metric::MODAL_W - 2 * flipper_ui::theme::metric::PAD_LEFT;
#[cfg(feature = "slint")]
const DIALOG_MAX_LINES: usize =
    (flipper_ui::theme::metric::MODAL_H / flipper_ui::theme::metric::MODAL_LINE_H) as usize;

/// Hand the placed keyboard and the field to Slint.
#[cfg(feature = "slint")]
fn apply_text_input(
    screen: &flipper_ui::ui::Root,
    input: &flipper_ui::keyboard::TextInput,
    warning: &str,
    cursor_on: bool,
) {
    use flipper_ui::keyboard::{self, Focus};
    use flipper_ui::theme::metric::KB_INPUT_PAD;
    let field_w = keyboard::field_w(i32::from(flipper_ui::font::TITLE.text_width(&input.text)));
    let fitted = keyboard::fit_input(&input.text, input.cursor, field_w - 2 * KB_INPUT_PAD);
    let cells: Vec<flipper_ui::ui::KbCell> = input
        .placed()
        .into_iter()
        .map(|c| flipper_ui::ui::KbCell {
            x: c.x as f32,
            y: c.y as f32,
            w: c.w as f32,
            text: c.text.as_str().into(),
            icon: c.icon,
            icon_w: c.icon_w as f32,
            icon_h: c.icon_h as f32,
            selected: c.selected,
            pressed: c.pressed,
            clip_h: c.clip_h as f32,
        })
        .collect();
    let (cx, cy, cw, ch) = input.chrome();

    screen.set_kb_title(input.title.as_str().into());
    screen.set_kb_text(fitted.visible.as_str().into());
    screen.set_kb_field_w(field_w as f32);
    screen.set_kb_cursor_dx(fitted.cursor_dx as f32);
    screen.set_kb_cursor_on(cursor_on);
    screen.set_kb_field_focused(input.focus == Focus::Field);
    let mut warning = flipper_ui::font::wrap(warning, KB_WARNING_W, 2).into_iter();
    screen.set_kb_warning(warning.next().unwrap_or_default().into());
    screen.set_kb_warning2(warning.next().unwrap_or_default().into());
    screen.set_kb_cells(slint::ModelRc::new(slint::VecModel::from(cells)));
    screen.set_kb_chrome_x(cx as f32);
    screen.set_kb_chrome_y(cy as f32);
    screen.set_kb_chrome_w(cw as f32);
    screen.set_kb_chrome_h(ch as f32);
    screen.set_kb_lang_label(input.layout.label().into());
    screen.set_kb_tab_label(input.layout.tab_label().into());
    screen.set_kb_tab_focus(input.tab_focus());
    screen.set_kb_tab_pressed(input.tab_pressed());
    screen.set_kb_buttons(demo::labels(&["Cancel", "", "", "", "Done"]));
    screen.set_kb_discard(input.discard.map_or(-1, |at| at as i32));
}

/// The package names, wrapped to lines that fit the dialog.
///
/// Measured against the frame's inner width with the real advance table, because a
/// character count either overflows or wastes room: HaxrCorp is not fixed pitch.
/// At most three lines, so the dialog cannot grow past its frame; anything beyond
/// that is summarised.
#[cfg(feature = "slint")]
fn dialog_wrap(apt: &[String]) -> Vec<String> {
    use flipper_ui::font::TITLE;

    const MAX_LINES: usize = 3;
    let budget = DIALOG_TEXT_W as u16;
    let names: Vec<String> = apt.to_vec();

    let mut lines: Vec<String> = Vec::new();
    for name in &names {
        match lines.last_mut() {
            Some(last) if TITLE.text_width(&format!("{last} {name}")) <= budget => {
                last.push(' ');
                last.push_str(name);
            }
            _ => {
                if lines.len() == MAX_LINES {
                    let shown: usize = lines.iter().map(|l| l.split(' ').count()).sum();
                    let rest = names.len() - shown;
                    let last = lines.last_mut().expect("MAX_LINES > 0");
                    *last = format!("{} and {rest} more", last);
                    break;
                }
                lines.push(name.clone());
            }
        }
    }
    lines
}

/// One row of the app list.
///
/// Apps are grouped by the folders they sit in under `apps/`, so the list is a
/// browse rather than one long roll: a folder row is entered, an app row is started.
/// An app row carries its index into the full list, not into the visible rows, so a
/// question asked about it survives walking into another folder.
#[cfg(feature = "slint")]
enum AppRow {
    Folder(String, usize),
    App(usize),
}

/// The rows for one folder: the folders inside it first, then its own apps.
#[cfg(feature = "slint")]
fn app_rows(apps: &[flipper_ui::AppEntry], path: &[String]) -> Vec<AppRow> {
    let mut folders: Vec<(String, usize)> = Vec::new();
    let mut here = Vec::new();
    for (at, app) in apps.iter().enumerate() {
        if !app.group.starts_with(path) {
            continue;
        }
        match app.group.get(path.len()) {
            // Deeper: it belongs to a folder shown here, which is counted rather
            // than listed.
            Some(folder) => match folders.iter_mut().find(|(name, _)| name == folder) {
                Some((_, count)) => *count += 1,
                None => folders.push((folder.clone(), 1)),
            },
            None => here.push(AppRow::App(at)),
        }
    }
    folders.sort_by(|a, b| a.0.cmp(&b.0));
    let mut rows: Vec<AppRow> =
        folders.into_iter().map(|(name, count)| AppRow::Folder(name, count)).collect();
    rows.extend(here);
    rows
}

/// What each row reads as: a folder says how many apps are inside it.
#[cfg(feature = "slint")]
#[derive(Clone)]
struct AppLabel {
    label: String,
    /// The short word drawn right after the label, in the status tone: the runtime a
    /// script is run through. Empty for a bundle, which is run by nothing.
    tag: String,
    status: String,
    /// The app's own icon, a PNG kept beside its manifest or published with its
    /// catalogue entry, or a folder's. None for one without.
    icon: Option<std::path::PathBuf>,
    /// A folder, which without an icon of its own draws the list's folder icon.
    folder: bool,
}

/// A folder's own icon, which is a PNG called `icon.png` inside it.
///
/// The same shape a bundle's icon has, animated strip and all, so a folder says what
/// it is the way an app does rather than by a rule written in here about its name.
#[cfg(feature = "slint")]
fn folder_icon(path: &[String], name: &str) -> Option<std::path::PathBuf> {
    // A folder can be in either root, and so can its icon: the shipped Test Tools
    // carries one, and a folder of the user's own beside it carries its own. Asked
    // in the same order a duplicate app is resolved, so the later root answers first.
    flipper_ui::app::roots().iter().rev().find_map(|root| {
        let mut dir = root.clone();
        for step in path {
            dir.push(step);
        }
        let icon = dir.join(name).join("icon.png");
        icon.is_file().then_some(icon)
    })
}

#[cfg(feature = "slint")]
fn app_labels(apps: &[flipper_ui::AppEntry], rows: &[AppRow], path: &[String]) -> Vec<AppLabel> {
    rows.iter()
        .map(|row| match row {
            AppRow::Folder(name, count) => AppLabel {
                label: name.clone(),
                tag: String::new(),
                status: count.to_string(),
                icon: folder_icon(path, name),
                folder: true,
            },
            // An app that is run through something says so, in the dim tone the
            // status column already uses: a script is not the same kind of thing as a
            // program, and the row is where that belongs.
            AppRow::App(at) => AppLabel {
                label: apps.get(*at).map_or_else(String::new, |a| a.name.clone()),
                tag: String::new(),
                status: apps.get(*at).map_or_else(String::new, |a| a.tag().to_string()),
                icon: apps.get(*at).and_then(|a| a.icon_path()),
                folder: false,
            },
        })
        .collect()
}

/// The decoded icons, by the file they came from and when it was written.
///
/// A list is applied again on every key, and decoding six PNGs each time is work that
/// answers the same question every time. The mtime is in the key so a redeployed
/// bundle brings its new icon rather than the one already held.
#[cfg(feature = "slint")]
fn icon_cached(path: &std::path::Path) -> Option<(slint::Image, i32)> {
    use std::cell::RefCell;
    use std::collections::HashMap;

    // Thread local rather than static: a Slint image is neither Send nor Sync, and
    // the list is only ever applied from the thread that draws it.
    thread_local! {
        static ICONS: RefCell<HashMap<(std::path::PathBuf, u128), (slint::Image, i32)>> =
            RefCell::new(HashMap::new());
    }
    let stamp = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = (path.to_path_buf(), stamp);
    ICONS.with(|icons| {
        if let Some(found) = icons.borrow().get(&key) {
            return Some(found.clone());
        }
        let decoded = load_icon(path)?;
        icons.borrow_mut().insert(key, decoded.clone());
        Some(decoded)
    })
}

/// A row's icon from an app's PNG, the shape the menu's own icons have: 14px wide,
/// the alpha is the shape, and a strip of 14px frames animates while the row is
/// selected. Decoded here rather than by Slint, whose image decoders this build
/// leaves out; a 14px icon is nothing to decode on every visit to the list.
#[cfg(feature = "slint")]
fn load_icon(path: &std::path::Path) -> Option<(slint::Image, i32)> {
    let file = std::fs::File::open(path).ok()?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let pixels = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::GrayscaleAlpha => {
            pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect()
        }
        _ => return None,
    };
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &rgba,
        info.width,
        info.height,
    );
    let frames = if info.width > 0 { (info.height / info.width).max(1) } else { 1 };
    Some((slint::Image::from_rgba8(buffer), frames as i32))
}

/// Where the Apps list says you are: the folders walked into, and nothing at the top.
///
/// The same rule the menus follow. The main menu draws no trail because arriving
/// somewhere you chose from the only screen above it needs no explaining, and the
/// Apps list is that screen for its folders: empty at the top, a trail inside one.
#[cfg(feature = "slint")]
fn app_trail(path: &[String]) -> String {
    path.iter().map(|folder| format!("> {folder}")).collect::<Vec<_>>().join(" ")
}

/// The manager's own name, which is also the trail over both of its screens.
#[cfg(feature = "slint")]
const MANAGER_TITLE: &str = "App Manager";

/// The trail over the manager's info page, under Settings where the manager lives.
#[cfg(feature = "slint")]
fn manager_info_trail(app: &flipper_ui::AppEntry) -> String {
    format!("> {} > {MANAGER_TITLE} > {}", demo::SETTINGS.title, app.name)
}

/// The manager's list: every installed app, flat, whatever folder it sits in, with
/// the runtime tag beside it as the Apps list shows it so the two read alike.
#[cfg(feature = "slint")]
fn manager_labels(apps: &[flipper_ui::AppEntry]) -> Vec<AppLabel> {
    apps.iter()
        .map(|app| AppLabel {
            label: app.name.clone(),
            tag: String::new(),
            status: app.tag().to_string(),
            icon: None,
            folder: false,
        })
        .collect()
}

/// The Install tab's list: what the catalogue offers, with the size to be fetched
/// beside each, or the word for one that is already here.
///
/// The size is what the entry published rather than anything measured, since nothing
/// has been downloaded yet, and it is the number the confirmation will repeat.
#[cfg(feature = "slint")]
fn offer_labels(
    offers: &[flipper_ui::catalogue::Listing],
    roots: &[std::path::PathBuf],
) -> Vec<AppLabel> {
    offers
        .iter()
        .map(|offer| {
            let what = if offer.present(roots) {
                "installed".to_string()
            } else {
                flipper_ui::app::human_size(offer.size)
            };
            AppLabel {
                label: offer.name.clone(),
                // The runtime sits with the name, which is what it is about, rather
                // than with the size, which it is not. A bundle names none and gets
                // none, so only a script carries one.
                tag: offer.runtime.clone(),
                status: what,
                icon: offer.icon_file.clone(),
                folder: false,
            }
        })
        .collect()
}

/// One unselectable row standing in for a list: the catalogue being fetched, or the
/// reason there is nothing to show. A row rather than a caption because the list body
/// draws rows, and a person looking at the tab needs the sentence where the apps
/// would have been.
#[cfg(feature = "slint")]
fn offer_notice(say: &str) -> Vec<AppLabel> {
    vec![AppLabel {
        label: say.to_string(),
        tag: String::new(),
        status: String::new(),
        icon: None,
        folder: false,
    }]
}

/// Draw the manager's list body: the Install tab with what the catalogue offers, or
/// the View tab with every app. Run is offered only where there is something to run.
#[cfg(feature = "slint")]
fn apply_manager(
    screen: &flipper_ui::ui::Root,
    apps: &[flipper_ui::AppEntry],
    offers: &[AppLabel],
    // Whether the Install rows are apps or a notice standing in for them. A notice
    // occupies a row but is not a choice, and drawing the selection frame around it
    // would say it was one.
    pickable: bool,
    install: bool,
    selected: i32,
    scroll: i32,
) {
    let selected = if install && !pickable { -1 } else { selected };
    let rows = if install { offers.to_vec() } else { manager_labels(apps) };
    // The bar says what this list can do, which is not the same on both tabs.
    //
    // On View the right-hand pair are the two lists, Install being the one you are
    // not on. On Install there is nothing left to switch to, so the word changes
    // job: it moves to the last slot and becomes the action, the same one Ok does
    // on the selected row. Which list you are on is the trail's business, above.
    // A notice in place of the list, offline or still looking, has nothing to install.
    let buttons: Vec<String> = match (install, pickable) {
        (true, true) => ["", "", "", "", "Install"],
        (true, false) => ["", "", "", "", ""],
        (false, _) => ["", "", "", "Install", "View"],
    }
    .iter()
    .map(|s| s.to_string())
    .collect();
    let tab = if install { "Install" } else { "View" };
    apply_app_list(
        screen,
        &rows,
        selected,
        &buttons,
        scroll,
        &[demo::SETTINGS.title.into(), MANAGER_TITLE.into(), tab.into()],
    );
}

/// Where an app is, as the info page says it: the user's folder it sits in, or the
/// fact that the image put it there, which is the fact that decides whether it can go.
#[cfg(feature = "slint")]
fn manager_location(app: &flipper_ui::AppEntry) -> String {
    if app.shipped() {
        return "Part of the image".into();
    }
    let mut at = String::from("Apps");
    for folder in &app.group {
        at.push('/');
        at.push_str(folder);
    }
    at
}

/// The info page: what the app is, where it is, and what it occupies, the total first
/// and the parts under it in the dim tone. Parts that are zero are not rows.
#[cfg(feature = "slint")]
fn manager_info_rows(app: &flipper_ui::AppEntry) -> Vec<flipper_ui::ui::DetailRow> {
    use flipper_ui::app::human_size;
    let fp = app.footprint();
    let pair = |label: &str, value: String, dim: bool| flipper_ui::ui::DetailRow {
        kind: 0,
        label: label.into(),
        value: value.as_str().into(),
        percent: 0,
        dim,
    };
    let kind = if app.runtime.is_empty() {
        "AppImage".to_string()
    } else {
        format!("{} script", app.runtime)
    };
    let mut rows = vec![
        pair("Type", kind, false),
        pair("Location", manager_location(app), false),
        flipper_ui::ui::DetailRow {
            kind: 1,
            label: "".into(),
            value: "".into(),
            percent: 0,
            dim: false,
        },
        pair("Size", human_size(fp.total()), false),
        pair("App", human_size(fp.file), true),
    ];
    if fp.data > 0 {
        rows.push(pair("Data", human_size(fp.data), true));
    }
    if fp.cache > 0 {
        rows.push(pair("Cache", human_size(fp.cache), true));
    }
    rows
}

/// Show the list of apps on the shared list body.
#[cfg(feature = "slint")]
fn apply_app_list(
    screen: &flipper_ui::ui::Root,
    rows: &[AppLabel],
    selected: i32,
    buttons: &[String],
    // First visible row: the list owns every row, so it scrolls here.
    scroll: i32,
    // The folders walked into, for the trail above the list.
    path: &[String],
) {
    let scrolls = rows.len() > flipper_ui::theme::count::LIST_VISIBLE_ROWS as usize;
    let items: Vec<flipper_ui::ui::ListItem> = rows
        .iter()
        .map(|row| {
            let (picture, frames) =
                row.icon.as_deref().and_then(icon_cached).unwrap_or((Default::default(), 1));
            let icon = row.folder || picture.size().width > 0;
            let label =
                flipper_ui::layout::menu_label(&row.label, &row.tag, &row.status, icon, scrolls);
            flipper_ui::ui::ListItem {
                label: label.as_str().into(),
                tag: row.tag.as_str().into(),
                status: row.status.as_str().into(),
                // The list's own folder icon, which an icon.png of the folder's replaces
                icon: if row.folder { 14 } else { 0 },
                picture,
                frames,
                chevrons: 0,
                value: Default::default(),
                at_start: false,
                at_end: false,
                // The runtime is a label about the app, not a value of it.
                dim: true,
                bar: false,
                bar_fill: 0.0,
                bar_text_x: 0.0,
            }
        })
        .collect();
    screen.set_app_breadcrumb(app_trail(path).as_str().into());
    screen.set_app_total(items.len() as i32);
    screen.set_app_bar_total(items.len() as i32);
    screen.set_app_bar_offset(scroll);
    screen.set_app_scroll(scroll);
    screen.set_app_selected(selected);
    screen.set_app_items(slint::ModelRc::new(slint::VecModel::from(items)));
    screen.set_app_buttons(slint::ModelRc::new(slint::VecModel::from(
        buttons.iter().map(|h| slint::SharedString::from(h.as_str())).collect::<Vec<_>>(),
    )));
}

/// Put the Desktop animation on the idle screen, or take it away.
#[cfg(feature = "slint")]
fn show_idle_anim(screen: &flipper_ui::ui::Root, on: bool) {
    let a = &flipper_ui::anim::LINUX_HOME_SCREEN_ANIMATION;
    screen.set_idle_anim(on);
    screen.set_idle_anim_x(a.x);
    screen.set_idle_anim_y(a.y);
    screen.set_idle_anim_w(a.w);
    screen.set_idle_anim_h(a.h);
}

/// Copy the idle screen's own fields across, with the address list scrolled to
/// `scroll` lines, and return where it ended up once clamped.
#[cfg(feature = "slint")]
fn apply_idle(
    screen: &flipper_ui::ui::Root,
    idle: &flipper_ui::status::Idle,
    scroll: usize,
) -> usize {
    const UNKNOWN: i32 = -32768;
    screen.set_battery_temp(idle.battery_temp.unwrap_or(UNKNOWN));
    screen.set_cpu_temp(idle.cpu_temp.unwrap_or(UNKNOWN));
    screen.set_power_mw(idle.power_mw.unwrap_or(UNKNOWN));
    screen.set_hostname(idle.hostname.as_str().into());
    screen.set_profile(idle.profile.as_str().into());
    // No profiles on this machine means no row for one, and the rest moves up.
    screen.set_has_profile(flipper_ui::boot::available());
    // Desktop Computer has the animated computer and Basic the dolphin, both with the
    // widgets; every other profile keeps the readouts and the address list.
    let kind = flipper_ui::boot::icon_key(&idle.profile, "");
    show_idle_anim(screen, kind == "desktop");
    screen.set_idle_mascot(kind == "basic");
    screen.set_idle_classic(!matches!(kind, "desktop" | "basic"));
    // Clamped here as well as on a key: a cable coming out shortens the list, and a
    // window left past the end drew every line invisible and an empty screen.
    let lines = flipper_ui::idle::idle_lines(&idle.links);
    let scroll = scroll.min(flipper_ui::idle::idle_scroll_max(&lines, screen.get_links_h() as i32));
    screen.set_link_offset(lines.get(scroll).map_or(0.0, |l| l.y as f32));
    screen.set_links(slint::ModelRc::new(slint::VecModel::from(
        lines
            .iter()
            .map(|l| flipper_ui::ui::IdleLine {
                name: l.name.as_str().into(),
                label: l.label.into(),
                value: l.value.as_str().into(),
                y: l.y as f32,
            })
            .collect::<Vec<_>>(),
    )));
    scroll
}

/// Copy a status reading into the screen's properties.
/// Hand the Wi-Fi page, and whichever modal is over it, to the window.
///
/// Every modal is sized around its own content, so this is where the measuring
/// happens: how many rows fit, how wide the longest name is, how tall the settings
/// came out. The Slint side is given coordinates.
#[cfg(feature = "slint")]
fn apply_wifi(
    screen: &flipper_ui::ui::Root,
    net: &flipper_ui::net::Net,
    selected: i32,
    modal: &wifi::Modal,
    live: Option<&wifi::Live>,
    spin: i32,
    toast: &str,
    busy: bool,
    pressed: i32,
) {
    use flipper_ui::theme::metric as m;

    let page = wifi::page_rows(net);
    screen.set_wifi_rows(wifi::row_model(&page));
    screen.set_wifi_selected(selected.clamp(0, (page.len() as i32 - 1).max(0)));
    screen.set_wifi_modal_spin_frame(spin);
    screen.set_wifi_modal_toast(toast.into());
    screen.set_wifi_modal_busy(busy);
    screen.set_wifi_modal_pressed(pressed);
    // Only the visible list carries a signal column and only the saved list drills
    // in, so both are off unless the modal that wants them is the one open.
    screen.set_wifi_modal_signal(false);
    screen.set_wifi_modal_chevron(false);
    screen.set_wifi_modal_loading(false);
    screen.set_wifi_modal_placeholder(Default::default());
    screen.set_wifi_modal_placeholder_centred(false);

    let place = |l: &wifi::Layout| {
        screen.set_wifi_modal_x(l.frame_x as f32);
        screen.set_wifi_modal_w(l.frame_w as f32);
        screen.set_wifi_modal_y(l.frame_y as f32);
        screen.set_wifi_modal_h(l.frame_h as f32);
        screen.set_wifi_modal_inner_top(l.inner_top as f32);
        screen.set_wifi_modal_inner_h(l.inner_h as f32);
    };

    match modal {
        wifi::Modal::None => screen.set_wifi_overlay(0),

        wifi::Modal::Visible(list) => {
            let scan = live.map(|l| l.scan.get()).unwrap_or_default();
            let count = scan.networks.len() as i32;
            let layout = wifi::visible_layout(scan.ready, count);
            let needs_scroll = count > layout.visible;
            // The last row of the viewport, which is the one that gets no rule
            // under it.
            let last = list.scroll + layout.visible - 1;
            screen.set_wifi_net_rows(wifi::net_model(&wifi::visible_rows(
                &scan.networks,
                layout.row_w(needs_scroll),
                last,
            )));
            screen.set_wifi_modal_tab(wifi::VISIBLE_TAB.into());
            screen.set_wifi_modal_signal(true);
            // Waiting for the sweep, which is not the same as its having come back
            // with nothing: the spinner says one and the placeholder the other.
            screen.set_wifi_modal_loading(!scan.ready);
            if scan.ready && count == 0 {
                screen.set_wifi_modal_placeholder("No networks".into());
                screen.set_wifi_modal_placeholder_centred(true);
            }
            screen.set_wifi_modal_selected(list.selected.clamp(0, (count - 1).max(0)));
            screen.set_wifi_modal_offset((list.scroll * m::WIFI_ROW_PITCH) as f32);
            // This list is the one that can index by rows, since its frame is sized
            // to a whole number of them.
            screen.set_wifi_modal_bar_total(count);
            screen.set_wifi_modal_bar_visible(layout.visible);
            screen.set_wifi_modal_bar_offset(list.scroll);
            place(&layout);
            screen.set_wifi_overlay(1);
        }

        wifi::Modal::Saved(list) => {
            let saved = live.and_then(|l| l.saved.get());
            let names = wifi::saved_names(saved.as_deref().unwrap_or_default());
            let count = names.len() as i32;
            let layout = wifi::saved_layout(&names);
            let content = wifi::saved_content_h(count);
            let needs_scroll = content > layout.inner_h;
            screen.set_wifi_net_rows(wifi::net_model(&wifi::saved_rows(
                &names,
                layout.row_w(needs_scroll),
            )));
            screen.set_wifi_modal_tab(wifi::SAVED_TAB.into());
            screen.set_wifi_modal_chevron(true);
            screen.set_wifi_modal_placeholder(match &saved {
                // Nobody has looked yet, which reads differently from having looked
                // and found none.
                None => "Loading..".into(),
                Some(_) if count == 0 => "No saved networks".into(),
                Some(_) => Default::default(),
            });
            screen.set_wifi_modal_selected(list.selected.clamp(0, (count - 1).max(0)));
            screen.set_wifi_modal_offset(list.scroll as f32);
            screen.set_wifi_modal_bar_total(content);
            screen.set_wifi_modal_bar_visible(layout.inner_h);
            screen.set_wifi_modal_bar_offset(list.scroll);
            place(&layout);
            screen.set_wifi_overlay(1);
        }

        wifi::Modal::Details(d) => {
            let mut view = d.view();
            let layout = wifi::detail_layout(view.content_h);
            let needs_scroll = view.content_h > layout.inner_h;
            wifi::fit_password(&mut view.rows, layout.row_w(needs_scroll));
            screen.set_wifi_detail_rows(wifi::detail_model(&view.rows));
            screen.set_wifi_modal_tab(d.title.as_str().into());
            screen.set_wifi_modal_selected(d.selected);
            screen.set_wifi_modal_offset(d.scroll as f32);
            screen.set_wifi_modal_bar_total(view.content_h);
            screen.set_wifi_modal_bar_visible(layout.inner_h);
            screen.set_wifi_modal_bar_offset(d.scroll);
            place(&layout);
            screen.set_wifi_overlay(2);
        }
    }
}

#[cfg(feature = "slint")]
fn apply_status(screen: &flipper_ui::ui::Root, s: flipper_ui::Status) {
    use flipper_ui::Ethernet;
    use slint::ComponentHandle;
    let _ = screen.as_weak();
    screen.set_battery(s.battery);
    screen.set_charging(s.charging);
    screen.set_wifi_connected(s.wifi_connected);
    screen.set_wifi_quality(s.wifi_quality);
    screen.set_ethernet(match s.ethernet {
        Ethernet::Down => 0,
        Ethernet::Real => 1,
        Ethernet::Usb => 2,
    });
    screen.set_modem_available(s.modem_available);
    screen.set_access_tech(s.access_tech.into());
    screen.set_modem_quality(s.modem_quality);
}

#[cfg(feature = "slint")]
fn png(
    path: &str,
    press: Option<i32>,
    which: Option<String>,
    select: Option<i32>,
    modal: bool,
) -> std::io::Result<()> {
    use std::time::Duration;

    use flipper_ui::slint_render::{render_frame, FlipperSlintPlatform};
    use flipper_ui::ui::Screen;
    use flipper_ui::{PANEL_H, PANEL_W};
    use slint::ComponentHandle;

    let window = FlipperSlintPlatform::install();
    // Root defaults to the idle screen, which is what a headless render shows.
    let screen = demo::build();
    screen.show().expect("show");
    let mut status = flipper_ui::StatusSource::new(Duration::from_millis(0));
    if let Some(now) = status.poll() {
        apply_status(&screen, now);
    }
    apply_idle(&screen, &flipper_ui::status::Idle::read_all(), 0);
    if let Some(slot) = press {
        screen.set_idle_pressed_slot(slot);
    }

    // The Desktop Computer and Basic home screens, under that profile's name whatever this
    // machine booted.
    match which.as_deref() {
        Some("desktop") => {
            screen.set_idle_classic(false);
            screen.set_has_profile(true);
            screen.set_profile("Desktop Computer".into());
            show_idle_anim(&screen, true);
            screen.set_idle_anim_frame(select.unwrap_or(0));
        }
        Some("basic") => {
            let (line, _) = flipper_ui::mascot::JOKES[0];
            screen.set_idle_classic(false);
            screen.set_has_profile(true);
            screen.set_profile("Basic".into());
            screen.set_idle_mascot(true);
            screen.set_idle_talk(select.unwrap_or(0) > 0);
            screen.set_idle_mouth(select == Some(2));
            screen.set_idle_joke(line.into());
            screen.set_idle_joke_typed(line.into());
        }
        _ => {}
    }

    // Any menu level can be rendered on its own, which is the only way to check a
    // submenu's geometry without a device in front of you.
    if let Some(name) = which.as_deref().filter(|n| !matches!(*n, "desktop" | "basic")) {
        let net = flipper_ui::net::NetSource::spawn().get();
        // The Network menu's 5G Modem entries come from ModemManager, which the
        // watcher reads on a thread of its own: give it its first reading.
        if name == "network" {
            let until = std::time::Instant::now() + Duration::from_secs(3);
            let _ = flipper_ui::modem_manager::modems();
            while flipper_ui::modem_manager::generation() == 0 && std::time::Instant::now() < until
            {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let menu = match name {
            "network" => &demo::NETWORK,
            "settings" => &demo::SETTINGS,
            "leds" => &demo::LEDS,
            "power" => &demo::POWER,
            "haptics" => &demo::HAPTICS,
            "system-menu" => &demo::SYSTEM,
            _ => &demo::MAIN,
        };
        demo::apply_menu(&screen, menu, &net);
        screen.set_selected(select.unwrap_or(0));
        screen.set_screen(Screen::Menu);
    }
    // The app manager, over whatever the Apps folders hold: `manager` is the View
    // tab with `--select` on a row, `manager-info` that row's info page, and
    // `manager-install` the Install tab against whatever `FLIPCTL_APPS_URL` names.
    //
    // The catalogue is fetched here and waited for, which the render loop may never
    // do: this render is one frame and then the process ends, so there is nothing to
    // keep responsive and no thread worth starting.
    if let Some(name) =
        which.as_deref().filter(|n| matches!(*n, "manager" | "manager-info" | "manager-install"))
    {
        let apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
        let at = select.unwrap_or(0).max(0) as usize;
        if name == "manager-install" {
            let (offers, pickable) = match flipper_ui::catalogue::fetch_index() {
                Ok(offers) => (offer_labels(&offers, &flipper_ui::app::roots()), true),
                Err(e) => (offer_notice(&e.short()), false),
            };
            // Scrolled far enough to show the selected row, so a list longer than the
            // screen can be checked past its first page.
            let visible = flipper_ui::theme::count::LIST_VISIBLE_ROWS as usize;
            let scroll = (at + 1).saturating_sub(visible);
            apply_manager(&screen, &apps, &offers, pickable, true, at as i32, scroll as i32);
            screen.set_screen(Screen::Manager);
        } else if name == "manager-info" {
            if let Some(app) = apps.get(at) {
                let rows = manager_info_rows(app);
                screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
                let remove = if app.shipped() { "" } else { "Uninstall" };
                screen.set_detail_buttons(demo::labels(&["", "", "", "Run", remove]));
                screen.set_breadcrumb(manager_info_trail(app).as_str().into());
                screen.set_screen(Screen::ManagerInfo);
            }
        } else {
            apply_manager(&screen, &apps, &[], false, false, at as i32, 0);
            screen.set_screen(Screen::Manager);
        }
    }
    // Any detail screen can be rendered on its own, with whatever the host it
    // runs on actually reports.
    if let Some(name) = which.as_deref() {
        let want = match name {
            "system" | "system-qr" => Some(demo::Detail::System),
            "revisions" | "revisions-qr" => Some(demo::Detail::Revisions),
            "ethernet" => Some(demo::Detail::Ethernet),
            "routing" => Some(demo::Detail::Routing),
            "disk" => Some(demo::Detail::Disk),
            "battery" => Some(demo::Detail::Battery),
            "modem" | "modem-device" | "modem-sim" | "modem-signal" | "modem-network"
            | "modem-config" => Some(demo::Detail::Modem),
            "update" => Some(demo::Detail::Update),
            "profile" => Some(demo::Detail::Profile),
            _ => None,
        };
        if let Some(want) = want {
            let mut open = detail::Live::open(want);
            // The 5G Modem app's pages by name, and its main page's cursor by --select.
            if let detail::Live::Modem(m) = &mut open {
                use flipper_ui::modem::Page;
                m.page = match name {
                    "modem-device" => Page::Device,
                    "modem-sim" => Page::Sim,
                    "modem-signal" => Page::Signal,
                    "modem-network" => Page::Network,
                    "modem-config" => Page::Config,
                    _ => Page::Main,
                };
                if m.page == Page::Main {
                    m.selected = select.unwrap_or(0).max(0) as usize;
                }
            }
            // The pollers are threads; give the first fetch a moment to land. The
            // modem's: its focus asks ModemManager for the SIM, the bearer and the
            // cells, and the speed needs two readings a second apart.
            std::thread::sleep(Duration::from_millis(1200));
            if let detail::Live::Modem(m) = &open {
                m.take_dirty();
                std::thread::sleep(Duration::from_millis(1100));
                m.take_dirty();
            }
            let applying = detail::Applying::No;
            // Ethernet draws cards on its own screen rather than rows.
            if let detail::Live::Ethernet(w) = &open {
                screen.set_eth_links(slint::ModelRc::new(slint::VecModel::from(
                    detail::eth_links(&w.get()),
                )));
                screen.set_eth_selected(select.unwrap_or(0));
                screen.set_breadcrumb("> Network > Ethernet".into());
                screen.set_screen(Screen::Ethernet);
            }
            // The two update screens read the build server in a thread. A frame of
            // one saying so is not the frame worth looking at, so this waits for the
            // answer, bounded: a server that is down still gets its frame.
            let loading = |open: &detail::Live| match open {
                detail::Live::Update(u) => u.loading(),
                detail::Live::Profile(p) => p.loading() || p.checking_parts(),
                _ => false,
            };
            let until = std::time::Instant::now() + Duration::from_secs(30);
            while loading(&open) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
                open.take_dirty();
            }
            let rows = open.rows(&applying);
            if name.ends_with("-qr") {
                screen.set_detail_qr(
                    open.qr_lines().and_then(|l| detail::qr_image(&l)).unwrap_or_default(),
                );
                screen.set_detail_buttons(demo::labels(&["", "", "", "", ""]));
            } else {
                screen.set_detail_buttons(demo::labels(
                    &open.buttons(&applying, select.unwrap_or(0)),
                ));
            }
            screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
            screen.set_detail_selected(open.selected_row());
            screen.set_detail_asides(open.asides());
            screen.set_detail_offset(select.unwrap_or(0));
            let (at_start, at_end) = open.chevron_ends();
            screen.set_detail_at_start(at_start);
            screen.set_detail_at_end(at_end);
            // Routing info and 5G Modem live under Network, the rest under
            // Settings, which is what the real breadcrumb derives from the stack.
            let parent = match want {
                demo::Detail::Routing | demo::Detail::Modem | demo::Detail::Ethernet => "Network",
                demo::Detail::Battery => "Settings > Power",
                _ => "Settings > System",
            };
            let leaf = match want {
                demo::Detail::Revisions => {
                    format!("{} > {}", demo::Detail::System.title(), want.title())
                }
                _ => want.title().to_string(),
            };
            let leaf = match &open {
                detail::Live::Modem(m) if m.page != flipper_ui::modem::Page::Main => {
                    format!("{leaf} > {}", m.page.title())
                }
                _ => leaf,
            };
            if let Some(m) = open.modem_main() {
                detail::apply_modem(&screen, m);
                screen.set_breadcrumb(format!("> {parent} > {leaf}").as_str().into());
                screen.set_screen(Screen::Modem);
            } else if !matches!(open, detail::Live::Ethernet(_)) {
                screen.set_breadcrumb(format!("> {parent} > {leaf}").as_str().into());
                screen.set_screen(Screen::Detail);
            }
        }
    }
    // The passphrase keyboard as a failed join brings it back, with nmcli's reason.
    // `passphrase-long` is one too long for it, read first in a dialog over it, and
    // `passphrase-new` the keyboard as it opens, before anything is typed.
    if let Some(name) = which.as_deref().filter(|n| n.starts_with("passphrase")) {
        let input = flipper_ui::keyboard::TextInput::new("Password for cybercats", "");
        let stderr = if name == "passphrase-long" {
            "Warning: password for '802-11-wireless-security.psk' not given in 'passwd-file' \
             and nmcli cannot ask without '--ask' option.\n\
             Error: Connection activation failed: Secrets were required, but not provided.\n"
        } else {
            "Error: 802-11-wireless-security.key-mgmt: property is missing.\n"
        };
        let warning = match name {
            "passphrase-new" => wifi::passphrase_warning("").to_string(),
            _ => wifi::reason(stderr),
        };
        apply_text_input(&screen, &input, &warning, true);
        if name == "passphrase-long" {
            let lines =
                flipper_ui::font::wrap(&wifi::whole(stderr), DIALOG_TEXT_W, DIALOG_MAX_LINES);
            let lines: Vec<slint::SharedString> = lines.iter().map(|l| l.as_str().into()).collect();
            screen.set_modal_lines(slint::ModelRc::new(slint::VecModel::from(lines)));
            screen.set_modal_left("Back".into());
        }
        screen.set_screen(Screen::TextInput);
    }
    if modal {
        screen.set_modal_lines(slint::ModelRc::new(slint::VecModel::from(vec![
            slint::SharedString::from("To use 5G Modem you need"),
            slint::SharedString::from("to turn off Airplane Mode"),
        ])));
        screen.set_modal_left("Cancel".into());
        screen.set_modal_right("Turn Off".into());
    }
    slint::platform::update_timers_and_animations();

    let frame = render_frame(&window).expect("the first frame always paints");
    let bytes: Vec<u8> = frame.iter().map(|p| p.0).collect();

    let file = std::fs::File::create(path)?;
    let mut encoder =
        png::Encoder::new(std::io::BufWriter::new(file), u32::from(PANEL_W), u32::from(PANEL_H));
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .map_err(std::io::Error::other)?
        .write_image_data(&bytes)
        .map_err(std::io::Error::other)?;

    eprintln!("wrote {path}");
    Ok(())
}

#[cfg(not(feature = "slint"))]
fn png(
    _path: &str,
    _press: Option<i32>,
    _which: Option<String>,
    _select: Option<i32>,
    _modal: bool,
) -> std::io::Result<()> {
    Err(std::io::Error::other("rebuild with --features slint"))
}

#[cfg(all(feature = "device", feature = "slint"))]
fn panel(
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

    let mut sink = if headless {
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
    let mut pad =
        if headless || wayland { None } else { flipper_ui::evdev::TouchpadSource::open().ok() };
    let mut buzz = if headless || wayland { None } else { flipper_ui::haptic::Haptic::open().ok() };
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
    let mut web = match remote.clone() {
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

    let window = FlipperSlintPlatform::install();
    let screen = demo::build();
    screen.show().expect("show");
    // The bench makes frames by walking the menu selection, so it has to be on the
    // menu: on the idle dashboard the selection is not drawn, nothing is damaged, and
    // the run committed two frames and then waited out its timeout.
    if bench {
        screen.set_screen(Screen::Menu);
    }
    // Three cadences, by what actually moves: sensors every 5s as desktop.js
    // does, addresses every 30s because a cable or a lease can change them, and
    // hostname and profile once because the booted subvol cannot change without a
    // reboot.
    let mut idle = flipper_ui::status::Idle::read_all();
    // The idle screen's address list, scrolled this many lines down.
    let mut link_scroll = apply_idle(&screen, &idle, 0);
    let mut sensor_poll = Instant::now();
    let mut link_poll = Instant::now();
    // The charger's power reading, polled only while the idle screen is up: every
    // read is I2C on the bus the Type-C controller shares.
    let mut power_live: Option<flipper_ui::watch::Watch<Option<i32>>> = None;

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

    // The bundles in the user's Apps folder. Re-read whenever the Apps screen opens,
    // so a file copied onto the device shows up without restarting this. Discovery
    // is a directory listing and a stat per bundle, which is nothing next to opening
    // a menu: a bundle is opened only the first time it is seen.
    let mut apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
    eprintln!(
        "apps           {} found: {:?}",
        apps.len(),
        apps.iter().map(|a| &a.name).collect::<Vec<_>>()
    );
    let mut app_selected = 0i32;
    // The folder the app list is showing, empty at the top. Apps live in folders
    // under apps/ and the list browses them, so this is where Back goes to.
    let mut app_path: Vec<String> = Vec::new();
    // First visible row of the app list. More apps than the viewport holds means
    // the list scrolls and shows a bar, exactly as the menu does.
    let mut app_scroll = 0i32;
    // The switcher's own stack, which outlives any one switcher session, and the
    // session itself while it is open.
    let mut recents = flipper_ui::switcher::Recents::default();
    let mut switcher: Option<flipper_ui::switcher::Switcher> = None;

    // Snapshots turned into images, keyed by the buffer they came from: an
    // animation asks for the same four images thirty times a second, and building
    // them each time would allocate a megabyte a frame for nothing.
    let mut card_images: Vec<(flipper_ui::switcher::Snapshot, slint::Image)> = Vec::new();
    // The screen the deck was opened over, to go back to when it is dismissed.
    // Leaving always landed on the menu, which is a level above the Apps list and so
    // not where the user was: dismissing a deck should undo opening it and nothing
    // else.
    // The screen an app was started from, which is where Back goes: from an app, or
    // from the deck opened over it. Never the deck itself, which is not a place the
    // user was.
    let mut before_switcher = Screen::Menu;
    let mut launched_from = Screen::Apps;
    // The app manager: which tab, which row, and which app the info page is about.
    // `mgr_dirty` asks for its list to be drawn again on the next turn it is on
    // screen, which is how it comes back right after an app started from it has run:
    // the list body is shared with the Apps screen, and whatever was drawn into it
    // in between is not the manager's.
    let mut mgr_install = false;
    let mut mgr_selected = 0i32;
    let mut mgr_scroll = 0i32;
    let mut mgr_info: Option<usize> = None;
    let mut mgr_dirty = false;
    // The same for the Apps list, and true to start with because that body holds
    // nothing until somebody walks into it.
    //
    // Its rows are only built on the way in, which was fine while the only way to
    // reach it was to walk there. An app started from the browser has no list
    // behind it, so closing one handed the screen back to an Apps list that had
    // never been drawn, and it came back empty.
    let mut apps_dirty = true;

    // What the catalogue offers, and how far along asking is.
    //
    // Asked in a thread every time the Install tab is opened, because it is a network
    // round trip and the render loop cannot wait on one. Not asked at startup: most
    // of the time nobody opens the tab, and a device with no network should not spend
    // twenty seconds of every boot finding that out.
    //
    // Every time rather than once, because the catalogue is somebody else's file and
    // it changes. An index held for the life of the process goes on naming a download
    // that has been renamed or withdrawn, and what the person sees for that is the
    // server refusing a URL they cannot see and no way to ask again.
    enum Shop {
        /// Nobody has opened the tab yet.
        Closed,
        /// A thread is fetching the index.
        Opening(
            std::sync::mpsc::Receiver<
                Result<Vec<flipper_ui::catalogue::Listing>, flipper_ui::catalogue::Unavailable>,
            >,
        ),
        /// What is on offer.
        Open(Vec<flipper_ui::catalogue::Listing>),
        /// Asked, and the answer was no. Why is on the notice row that replaced the
        /// list, so it is not held twice.
        Shut,
    }
    let mut shop = Shop::Closed;
    // The Install tab's rows, rebuilt when the catalogue arrives or an install
    // finishes rather than on every draw: building them stats every file, and
    // whether they can be chosen at all.
    let mut mgr_offers: Vec<AppLabel> = Vec::new();
    let mut mgr_pickable = false;

    // What an install sends back as it runs. One thread takes the whole queue, so a
    // script and the runtime it needs are one operation that either finishes or does
    // not, rather than two a person has to sequence.
    enum Step {
        /// Starting on this one, of a queue this long.
        Begin(String, usize, usize),
        /// Bytes so far and bytes expected, for the file in hand.
        Fetching(u64, u64),
        Failed(String),
        /// Every file in the queue arrived and passed its checksum.
        Done,
    }
    /// An install under way: what it is fetching and how far it has got.
    struct Installing {
        /// The name on the dialog, which is the file being fetched right now.
        name: String,
        /// Which of how many, so a two-file install says so.
        at: usize,
        of: usize,
        so_far: u64,
        total: u64,
        rx: std::sync::mpsc::Receiver<Step>,
    }
    let mut installing: Option<Installing> = None;
    // A key whose release belongs to nobody: the one that opened the deck.
    //
    // The deck acts on releases, so the release of the very press that opened it
    // was arriving as "choose the focused card", and one Tab both opened the deck
    // and relaunched what was already in front. Every complaint today about the
    // switcher hanging or landing in the wrong place came from that.
    let mut swallow_release: Option<FlipperKey> = None;

    // Whether the switcher's cards need handing over again. Slint compares a
    // scalar but not a model, so a fresh model every pass marks the whole window
    // dirty every pass: opening the switcher pinned the panel at its frame cap
    // and 18% of a core while nothing moved.
    let mut switch_dirty = false;

    // The last frame a hosted app put on the glass, kept only while one owns the
    // panel.
    //
    // A browser that connects is primed with the frame flipctl last drew for
    // itself, which is right on any of our own screens and wrong under an app: our
    // buffer still holds whatever was up before the app took over, so a viewer
    // arriving after an app had gone quiet was shown the starting spinner and
    // nothing after it. The app's own frames are not in that buffer, so they are
    // kept here.
    #[cfg(feature = "remote")]
    let mut app_frame_seen: Vec<flipper_ui::pixel::Gray8> = Vec::new();

    // Frame buffer is allocated once and reused, so the steady state does not
    // allocate. flipctl inherits this requirement; the boot menu and the
    // installer benefit from it.
    let mut frame = Vec::new();

    // The menu navigation stack: one entry per level, holding that level's
    // selection and scroll. Pushing a submenu starts it at the top, which is what
    // the prototype does by constructing a fresh SubMenuScene; popping restores
    // the parent's position, which it gets for free by keeping the scene object.
    let mut stack: Vec<(&'static demo::Menu, i32, i32)> = vec![(&demo::MAIN, 0, 0)];
    // The top level's position, kept out of the stack while it is being edited so
    // the hot path is not a Vec index. Written back on push, read back on pop.
    let mut selected = 0i32;
    let mut scroll = 0i32;

    // Radio state for the Network rows. Polled off-thread: `nmcli` takes tens of
    // milliseconds at best and the render loop cannot wait on it.
    let net = flipper_ui::net::NetSource::spawn();
    let mut net_now = net.get();
    // The Network menu's `5G Modem` entries as last drawn, so a change in what
    // ModemManager says redraws the menu only when an entry reads differently: the
    // signal moving every few seconds is not one.
    let mut modem_entries = demo::modem_entries();

    // The blocking dialog, when one is open. `right` is what the run key does; the
    // left key always just closes.
    struct Dialog {
        lines: Vec<String>,
        left: &'static str,
        right: &'static str,
        act: DialogAct,
    }
    // What the dialog's right button does. Only one dialog has one so far: the
    // airplane block, whose "Turn Off" clears airplane mode and then proceeds to
    // the row that was blocked.
    #[derive(PartialEq)]
    enum DialogAct {
        None,
        /// No buttons drawn, Back closes it (the Not implemented stub). The opening row's icon.
        Notice(i32),
        ClearAirplane,
        InstallDeps,
        /// Remove the app at this index of the list, once the person has said so.
        Uninstall(usize),
        /// Fetch the catalogue entry at this index, and whatever it needs with it.
        Install(usize),
        /// Put back the build the last profile update kept.
        Rollback,
        /// Update a modified profile, losing its changes outside /etc.
        ForceUpdate,
        /// Move the M.2 modem to the other SIM card and restart it.
        SimSwitch,
    }
    let mut dialog: Option<Dialog> = None;
    // A dialog that only reports, and when it closes by itself: the lines it was
    // opened with, so a different dialog shown since is never the one closed.
    let mut notice: Option<(Vec<String>, Instant)> = None;
    // What was last pushed to the window, so an unchanged dialog is not pushed
    // again. See the note at the push site.
    // The dialog as it was last handed over, plus whether the switcher was up:
    // the cards hide it, and closing them has to put it back.
    // The dialog as it was last handed over, plus whether anything is covering
    // it: the switcher's cards, or an app in front. Both hide the question
    // without answering it, and uncovering has to bring it back.
    let mut last_dialog: (bool, Option<(Vec<String>, &'static str, &'static str)>) = (false, None);

    // Which chevron of a selected toggle row is flashing, and until when.
    let mut arrow: Option<(i32, Instant)> = None;

    // The open detail screen and its poller, or None on a menu. Dropping this is
    // the equivalent of the prototype's `exit()`: the polling thread stops.
    let mut live: Option<detail::Live> = None;
    let mut detail_offset = 0i32;
    // Whether the detail page is showing as its QR code.
    let mut detail_qr = false;
    // System info while Software Revisions is open over it, with where it was
    // scrolled to. Kept rather than reopened, so its poller stays warm and Back
    // lands on the same line.
    let mut parked: Option<(detail::Live, i32)> = None;
    // Installing an app's dependencies.
    //
    // Three stages, each off the render loop because dpkg-query, apt and pip all
    // block for a long time: a check when the app is opened, a dialog asking the
    // user, then the install itself with its output on a log screen.
    enum Deps {
        /// A check is running for the app at this index.
        Checking(i32, std::sync::mpsc::Receiver<flipper_ui::app::Missing>),
        /// The dialog is up, waiting for an answer.
        Asking(i32, flipper_ui::app::Missing),
        /// Installing, with output arriving and a result at the end.
        Installing(
            i32,
            std::sync::mpsc::Receiver<String>,
            std::sync::mpsc::Receiver<Result<(), String>>,
        ),
        /// Finished, with the log left on screen.
        Done(i32, Result<(), String>),
    }
    let mut deps: Option<Deps> = None;
    let mut deps_log: Vec<String> = Vec::new();
    let mut deps_offset = 0i32;
    // Stick to the tail while output arrives, until the user scrolls back. Same
    // behaviour as an app's own log: watch it live, or read what went past.
    let mut deps_follow = true;
    // Whether the user has walked away from the install's log. apt keeps running and
    // its lines keep arriving; this only says the panel is showing something else, which
    // is what makes a long install survivable. The app's card in the deck brings it back,
    // and so does its row.
    let mut deps_detached = false;
    // What the install was asked to do, kept so it can be asked again. An install that
    // failed is the case: the answer has not changed, and making the user walk back out
    // to the list and in again to say the same thing is a worse answer than a key on the
    // screen they are already looking at.
    let mut deps_missing: Option<flipper_ui::app::Missing> = None;

    // The boot menu, while it is open. All of it -- the profiles, the cursor, the
    // countdown, the popups and their actions -- lives in flipper-ui, because the
    // boot menu image draws the same screen and neither copy would stay the same as
    // the other for long. What is left here is the keyboard a rename asks for, and
    // where Back goes.
    let mut boot: Option<flipper_ui::boot_menu::BootMenu> = None;
    // The text-input screen, open only while something is being named. It carries
    // the name it will rename, because the list can be re-read while it is up.
    let mut kb: Option<flipper_ui::keyboard::TextInput> = None;
    // Whether what the menu has committed to -- a boot, or the reboot a factory
    // reset of the running profile ends with -- has been acknowledged with the motor.
    let mut buzzed_boot = false;
    // What the keyboard is collecting. A profile's new name is checked as it is
    // typed, and the line under the field says why it is refused; a passphrase is
    // never refused by us, so that line carries the AP's own last refusal instead.
    enum KbFor {
        Profile(String),
        Passphrase {
            ssid: String,
            error: String,
        },
        /// The app in front asked: its name, its request to answer, and the screen of
        /// ours the keyboard went up over.
        #[cfg(feature = "wayland")]
        App {
            name: String,
            asked: flipper_ui::ipc::Pending,
            over: Screen,
        },
    }
    let mut kb_for = KbFor::Profile(String::new());
    let mut kb_dirty = false;
    let mut kb_cursor_shown = false;
    // When the card in front was last photographed. Cards are refreshed as the
    // user works, not only when they switch away, so opening the switcher shows
    // what each app is doing now rather than what it was doing when it lost focus.
    let mut card_stash = Instant::now();
    // The app a pending question belongs to, by name. Its card is what the user is
    // looking at while the question is up.
    // Start the install for one app, from the answer already given. Both the dialog's
    // Install and the log's Retry come through here, so a retry cannot drift from a
    // first attempt.
    macro_rules! start_install {
        ($idx:expr, $missing:expr) => {{
            let (log_tx, log_rx) = std::sync::mpsc::channel();
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let m = $missing;
            let mine = m.clone();
            std::thread::Builder::new()
                .name("dep-install".into())
                .spawn(move || {
                    let r = flipper_ui::app::install(&m, |line| {
                        let _ = log_tx.send(line);
                    });
                    let _ = done_tx.send(r);
                })
                .ok();
            deps_log.clear();
            deps_offset = 0;
            deps_follow = true;
            deps_detached = false;
            deps_missing = Some(mine);
            deps = Some(Deps::Installing($idx, log_rx, done_rx));
        }};
    }

    // The pending install, but only while its log is what the panel is showing. An
    // install whose log has been put aside is not in front of anything, and treating it
    // as the front card is how its tile ended up holding a picture of the menu: the
    // frame is stashed under the front card's name, here and once a second after.
    macro_rules! pending_front {
        () => {
            if deps_detached {
                None
            } else {
                pending_app!()
            }
        };
    }

    macro_rules! pending_app {
        () => {
            match deps.as_ref() {
                Some(
                    Deps::Checking(i, _)
                    | Deps::Asking(i, _)
                    | Deps::Installing(i, ..)
                    | Deps::Done(i, _),
                ) => apps.get(*i as usize).map(|a| a.name.as_str()),
                None => None,
            }
        };
    }

    // Set the app at this index going: check what it needs, on a thread, and put its
    // card in the deck. Ok on its row and a desktop handing its bundle over both come
    // through here, so the two cannot drift.
    macro_rules! begin_app {
        ($at:expr) => {{
            let at: i32 = $at;
            // The runtime an app is run through has to be there before anything else
            // happens: checked here rather than at the launch, so the answer is a
            // question on the panel and not a key that does nothing. Said the way the
            // unported rows say it, since it is the same kind of answer.
            let refused = apps.get(at as usize).and_then(|entry| {
                flipper_ui::app::launcher_for(&apps, entry)
                    .err()
                    .map(|why| (entry.name.clone(), why))
            });
            if let Some((name, why)) = refused {
                eprintln!("app            {name} {why}");
                let mut lines = vec![name];
                lines.extend(dialog_wrap(&why.split(' ').map(str::to_string).collect::<Vec<_>>()));
                dialog = Some(Dialog { lines, left: "Back", right: "", act: DialogAct::None });
            } else if let Some(entry) = apps.get(at as usize).cloned() {
                let (tx, rx) = std::sync::mpsc::channel();
                let for_check = entry.clone();
                std::thread::Builder::new()
                    .name("dep-check".into())
                    .spawn(move || {
                        let _ = tx.send(flipper_ui::app::missing(&for_check));
                    })
                    .ok();
                let front = front_card(pending_front!(), open_screen(screen.get_screen(), &stack));
                stash_front(&mut recents, front, &frame);
                // In the stack from the moment it is started, not from the moment it
                // succeeds: an app waiting on an install is something the user set
                // going, and its card is how they get back to the question.
                recents.open(&entry.name, flipper_ui::switcher::Kind::App);
                // Where Back from the app, or from its install, comes back to: the
                // step it was started from, which in the manager is the info page.
                launched_from = match screen.get_screen() {
                    from @ (Screen::Manager | Screen::ManagerInfo) => from,
                    _ => Screen::Apps,
                };
                deps = Some(Deps::Checking(at, rx));
                deps_log.clear();
                deps_offset = 0;
            }
            deps.is_some()
        }};
    }

    // The Wi-Fi page: where the cursor is, what is polling for it, and whichever
    // modal is over it. The pollers live in `wifi_live` so that leaving the page
    // drops them, which is what the prototype's exit() does.
    let mut wifi_selected = 0i32;
    let mut wifi_live: Option<wifi::Live> = None;
    let mut wifi_modal = wifi::Modal::None;
    let mut wifi_dirty = true;
    // The nmcli write that is out, and what its failure means.
    let mut wifi_op: Option<(wifi::Op, std::sync::mpsc::Receiver<Result<(), String>>)> = None;
    // A pill at the foot of the open modal, and when it goes.
    let mut wifi_toast: Option<(String, Instant)> = None;
    let mut wifi_spin = 0i32;

    // Back to the menu a screen was opened from, with that level's own crumb.
    //
    // Every screen that is not the menu leaves it the same way, and the trail has
    // to come back with it: the main menu draws none and a submenu draws its own.
    macro_rules! menu_again {
        () => {{
            let menu = stack.last().unwrap().0;
            demo::apply_menu(&screen, menu, &net_now);
            screen.set_breadcrumb(demo::menu_trail(menu).as_str().into());
            screen.set_screen(Screen::Menu);
        }};
    }

    // Closing the boot menu discards whatever it armed.
    //
    // An arm is a whole kernel and initrd loaded into the kexec staging area, ready
    // for a boot that is now not happening, and the kernel holds one image at a
    // time. Leaving it there costs that memory until something boots or arms again.
    macro_rules! close_boot {
        () => {
            if let Some(menu) = boot.take() {
                if menu.holds_an_arm() {
                    flipper_ui::boot::disarm();
                    // The same sink as everything else the boot menu says, which is
                    // /dev/kmsg: the initramfs menu has no journal, and a story told
                    // half in dmesg and half in the journal is one nobody finds.
                    flipper_ui::logline!("boot menu      closed, disarming");
                }
            }
        };
    }

    // The line under the text field, for whatever the keyboard is collecting.
    macro_rules! kb_warning {
        ($input:expr) => {
            match &kb_for {
                KbFor::Profile(name) => {
                    let being =
                        flipper_ui::boot::Profile { name: name.clone(), ..Default::default() };
                    let existing = boot.as_ref().map(|m| m.profiles()).unwrap_or(&[]);
                    flipper_ui::boot::rename_warning(&$input.text, &being, existing)
                }
                KbFor::Passphrase { error, .. } if !error.is_empty() => error.clone(),
                KbFor::Passphrase { .. } => wifi::passphrase_warning(&$input.text).into(),
                #[cfg(feature = "wayland")]
                KbFor::App { .. } => String::new(),
            }
        };
    }

    // The Ethernet page's selected card, and its open dump.
    let mut eth_selected = 0i32;
    let mut eth_open = false;
    let mut eth_scroll = 0.0f32;
    let mut eth_content_h = 0.0f32;
    // Set when a key moved the scroll, so the rows are rebuilt on the next frame
    // even though the poller has nothing new.
    let mut detail_dirty = true;
    let mut applying = detail::Applying::No;
    let mut apply_rx: Option<std::sync::mpsc::Receiver<flipper_ui::update::Progress>> = None;
    // Animated icons advance while a row is selected. Driven here rather than by
    // Slint's animation-tick so the loop knows a repaint is due.
    let mut tick = 0i32;
    let mut icon_tick = Instant::now();
    let mut last_selected = -1i32;
    // Set when a key is handled, cleared by the next commit, so the log shows the
    // real key-to-frame delay rather than a guess.
    let mut key_at: Option<Instant> = None;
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
    #[derive(Default)]
    struct Flash {
        until: Option<Instant>,
        key: Option<FlipperKey>,
        /// Which soft slot inverts, when the press was a soft key rather than a
        /// row. `None` means the selected row inverts instead.
        slot: Option<usize>,
        /// True when the flash belongs to a dialog's buttons, which are drawn by
        /// the dialog rather than the screen underneath.
        dialog: bool,
    }

    impl Flash {
        /// Flash the selected row, then act.
        fn row(&mut self, key: FlipperKey, now: Instant) {
            *self = Flash { until: Some(now), key: Some(key), slot: None, dialog: false };
        }
        /// Flash one soft-key slot, then act.
        fn soft(&mut self, key: FlipperKey, slot: usize, now: Instant) {
            *self = Flash { until: Some(now), key: Some(key), slot: Some(slot), dialog: false };
        }
        /// Flash one slot and act on nothing: the key has already been handled
        /// elsewhere, which is the case for a key an app owns.
        fn only(&mut self, slot: usize, now: Instant) {
            *self = Flash { until: Some(now), key: None, slot: Some(slot), dialog: false };
        }
        /// Flash one of a dialog's buttons, then act.
        fn button(&mut self, key: FlipperKey, slot: usize, now: Instant) {
            *self = Flash { until: Some(now), key: Some(key), slot: Some(slot), dialog: true };
        }
        /// Drop a flash without acting on it, for a screen change that has already
        /// happened.
        fn cancel(&mut self) {
            *self = Flash::default();
        }
        fn showing(&self) -> bool {
            self.until.is_some()
        }
        /// The selected row inverts only for a row press.
        fn row_pressed(&self) -> bool {
            self.showing() && self.slot.is_none()
        }
        /// The slot to invert on a screen's own soft bar, or -1.
        fn soft_slot(&self) -> i32 {
            match self.slot {
                Some(i) if !self.dialog => i as i32,
                _ => -1,
            }
        }
        /// The slot to invert on a dialog's buttons, or -1.
        fn dialog_slot(&self) -> i32 {
            match self.slot {
                Some(i) if self.dialog => i as i32,
                _ => -1,
            }
        }
        /// Once the flash has been seen, the key to act on and the slot it was.
        fn expired(&mut self, now: Instant) -> Option<(FlipperKey, Option<usize>)> {
            if self.until.is_some_and(|until| now >= until) {
                let taken = std::mem::take(self);
                return taken.key.map(|k| (k, taken.slot));
            }
            None
        }
    }

    let flash = Duration::from_millis(timing::PRESS_FLASH_MS as u64);
    let mut press = Flash::default();
    // The menu's soft key labels as last drawn, which follow the selected row.
    let mut menu_labels_shown = demo::SOFT_LABELS;
    // Which soft slot is showing its pressed state, and what to do when the flash
    // ends. The prototype flashes first and acts after: `btn.press()`, then a 30ms
    // timer calls `release()` and the handler. Acting immediately would switch the
    // screen before the inverted button was ever drawn.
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
    let mut hdmi_live: Option<flipper_ui::watch::Watch<String>> = None;
    let mut talk = flipper_ui::mascot::Talk::new(0);
    let mut talk_fresh = true;
    // Merged queue so panel buttons and browser clicks take the same path.
    let mut pending_input: Vec<flipper_ui::KeyEvent> = Vec::new();
    // The browser view's presses, kept apart only so a console app in front can tell
    // them from the buttons: those it has to be handed, these the kernel has already
    // delivered. Everywhere else the two are the same thing and are read together.
    let mut pending_remote: Vec<flipper_ui::KeyEvent> = Vec::new();
    let keylog = std::env::var_os("FLIPCTL_KEYLOG").is_some();
    // The per-second cost probes. Off by default: they are how hosting was measured
    // and they are worth having, but a line a second for as long as an app is in
    // front is 86400 a day into a journal on flash, to say a number nobody is reading.
    // FLIPCTL_PERFLOG=1 turns them back on.
    #[cfg(feature = "wayland")]
    let perflog = std::env::var_os("FLIPCTL_PERFLOG").is_some();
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
    fn pace(bench: bool) {
        if !bench {
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    // Set when an app is launched, so the keys pressed before it existed are dropped
    // rather than acted on as if they were aimed at it.
    let mut drop_pending = false;
    // Which workspace the compositor's keyboard is on, so it is asked to move only
    // when the front app changes rather than every turn.
    #[cfg(feature = "wayland")]
    let mut focused_place: Option<u32> = None;
    // Apps hosted by the compositor, and which of them is in front. The IPC
    // connection is opened once and kept: a switch should cost one write.
    #[cfg(feature = "wayland")]
    let mut wl_apps: Vec<WlApp> = Vec::new();
    // Arguments for the next start of the app with this name, and only that start:
    // what a network behind a captive portal hands the Browser, the page to open.
    #[cfg(feature = "wayland")]
    let mut launch_args: Option<(String, Vec<String>)> = None;
    #[cfg(feature = "wayland")]
    let mut wl_front: Option<String> = None;
    // When the front app was launched, so an app that never manages to put a window
    // on its workspace gives the panel back rather than holding it dark.
    #[cfg(feature = "wayland")]
    let mut wl_since = Instant::now();
    // The panel as the compositor sees it, which is our own surface when nothing is
    // in front and the app's when one is. Attached lazily, because reading the output
    // is only worth doing while a browser view or the deck is watching.
    // When the front app's card was last refreshed. Once a second while it is in
    // front, so the deck shows what it looked like a moment ago rather than
    // whenever it was last left.
    #[cfg(feature = "wayland")]
    let mut carded = Instant::now();
    // How often every running app's card is photographed while the deck is open, which
    // is the only time it happens. Measured, with three apps running: a refresh costs
    // about 10ms per app, so 10Hz is 30% of a core and, because the captures are
    // serial in this loop, it took Doom from 21.9 fps to 14.8. Nothing is in front
    // while the deck is open, so that cost falls on nothing at all.
    #[cfg(feature = "wayland")]
    let card_watched = std::env::var("FLIPCTL_CARD_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_millis(100));

    // What the cards have cost since the last report: how many, and how long in
    // capture and in fitting.
    #[cfg(feature = "wayland")]
    let mut card_count: u32 = 0;
    #[cfg(feature = "wayland")]
    let mut card_time = Duration::ZERO;
    #[cfg(feature = "wayland")]
    let mut card_reported = Instant::now();
    // When the front app's own frame was last kept as its card.
    #[cfg(feature = "wayland")]
    let mut front_carded = Instant::now();
    #[cfg(feature = "remote")]
    let mut rebind = Instant::now();
    // One compositor for every hosted app, started with the first of them. flipctl owns
    // the panel throughout: sway runs headless and its frames reach the panel only
    // because they are captured.
    #[cfg(feature = "wayland")]
    let mut host: Option<flipper_ui::sway::Host> = None;
    // What each app's output was last set to, so an unchanged one is not re-moded on
    // every turn of the loop.
    #[cfg(feature = "wayland")]
    let mut attention: std::collections::HashMap<String, flipper_ui::sway::Attention> =
        std::collections::HashMap::new();

    // What it costs to put a hosted app's frame on the panel. A buffer of our own only
    // when the app asked for the status bar, since painting it means owning the copy.
    #[cfg(feature = "wayland")]
    let mut app_view =
        vec![flipper_ui::pixel::Gray8::BLACK; usize::from(PANEL_W) * usize::from(PANEL_H)];
    // The status bar as an app borrows it, and how long it is: the panel's width for a
    // landscape app, the panel's height for one that is turned. Refreshed on a clock
    // rather than per frame, since the battery and the radios do not change at 60Hz.
    #[cfg(feature = "wayland")]
    let mut status_strip = vec![
        flipper_ui::pixel::Gray8::WHITE;
        usize::from(PANEL_W)
            * flipper_ui::theme::metric::STATUS_BAR_H as usize
    ];
    #[cfg(feature = "wayland")]
    let mut status_long = PANEL_W;
    #[cfg(feature = "wayland")]
    // Which app's top edge the status strip was drawn for, or None when there is no
    // strip yet. A landscape bar is 256 long and a turned one 144, so wearing one on
    // the wrong app is a garbled bar at best; the name is here too because two apps
    // can be turned the same way and still want their own.
    #[cfg(feature = "wayland")]
    let mut strip_for: Option<(String, flipper_ui::Rotate)> = None;
    // The app recording the panel, while one is: every frame committed goes to it too.
    #[cfg(feature = "wayland")]
    let mut rec_tap: Option<flipper_ui::screen_rec::Tap> = None;
    // What a canvas app costs, per second while one is sending. The pixels arrive in
    // the panel's own format, are expanded to RGB for Slint and reduced again on the
    // way out, and the question is what that is worth.
    #[cfg(feature = "wayland")]
    let mut app_frames: u32 = 0;
    #[cfg(feature = "wayland")]
    let mut app_capture = Duration::ZERO;
    #[cfg(feature = "wayland")]
    let mut app_commit = Duration::ZERO;
    #[cfg(feature = "wayland")]
    let mut app_counted = Instant::now();
    // Whether the app in front has ever drawn. An app that starts and shows nothing
    // must not keep the panel, and "nothing yet" is not the same as "never".
    #[cfg(feature = "wayland")]
    let mut wl_drawn = false;
    // The spinner shown while an app starts, and which frame of it is up.
    #[cfg(feature = "wayland")]
    let mut app_starting = false;
    #[cfg(feature = "wayland")]
    let mut app_spin = 0i32;
    // Whether an app had the panel on the previous turn, so the turn it stops having
    // it can be committed in full.
    let mut was_app_panel = false;
    // Set when an app comes to the front, cleared by its first frame. A static app
    // produces no damage, so waiting for some leaves whatever was on the panel: the
    // deck, complete with its Kill button, until the app was touched.
    #[cfg(feature = "wayland")]
    let mut wl_fresh = false;
    // The keys the front app has been sent a press for and not yet the release. A
    // release that arrives while flipctl has the keys still goes to the app: one it
    // never got leaves the key held there, and its client repeats it.
    #[cfg(feature = "wayland")]
    let mut wl_held: Vec<FlipperKey> = Vec::new();

    // The USB-C power question: asked once for each thing plugged in that speaks PD
    // and takes power from the Flipper, and from the Settings row whenever someone
    // wants it. The kernel's events are only a signal. The port is read once they
    // settle, which is after the contract is in place.
    let usb_watch = flipper_ui::usb_pd::Watch::spawn();
    // Steers the source while charging; paused while the popup changes the port.
    let charging = flipper_ui::charging::Charging::spawn();
    const USB_SETTLE: Duration = Duration::from_millis(500);
    // Off for now: the question is only asked from the Settings row.
    const USB_ASK_ON_PLUG: bool = false;
    // Read at startup too: a reboot puts the port back on the 5V set, so whatever
    // is plugged in at boot is asked about again.
    let mut usb_settle: Option<Instant> = Some(Instant::now());
    let mut usb_asked = false;
    let mut usb_ask: Option<(flipper_ui::popup::Choice, flipper_ui::usb_pd::Port)> = None;
    let mut usb_dirty = false;
    let mut usb_applying: Option<std::sync::mpsc::Receiver<Result<(), String>>> = None;

    // Put the question up, over whatever is on the panel. Over an app, the app's
    // last frame goes under the wash and the panel is ours until it is answered.
    macro_rules! ask_usb_power {
        ($port:expr) => {{
            let port: flipper_ui::usb_pd::Port = $port;
            #[cfg(feature = "wayland")]
            {
                let backdrop = wl_front
                    .as_ref()
                    .filter(|_| wl_drawn)
                    .and_then(|front| wl_apps.iter_mut().find(|a| &a.name == front))
                    .and_then(|a| a.session.latest());
                screen.set_choice_has_backdrop(backdrop.is_some());
                if let Some(grey) = backdrop {
                    screen.set_choice_backdrop(grey_image(&grey, PANEL_W, PANEL_H));
                }
            }
            press.cancel();
            usb_ask = Some((flipper_ui::usb_power::choice(&port), port));
            usb_dirty = true;
        }};
    }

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

    // An app asked for from outside the list, by a desktop handing its bundle over or
    // by a network that wants signing in: to the front if it is already on the panel,
    // left alone if its install is under way, and otherwise started from the list open
    // on its own folder with it selected, so an install question lands where a press
    // on its row would have put it.
    macro_rules! open_app {
        ($at:expr, $why:expr) => {'open: {
            let at: usize = $at;
            let name = apps[at].name.clone();
            #[cfg(feature = "wayland")]
            if wl_apps.iter().any(|a| a.name == name) {
                switcher = None;
                wl_front = Some(name.clone());
                wl_since = Instant::now();
                wl_drawn = false;
                wl_fresh = true;
                screen.set_screen(Screen::Apps);
                launched_from = Screen::Apps;
                recents.open(&name, flipper_ui::switcher::Kind::App);
                eprintln!("app            front is {name} (opened {})", $why);
                break 'open Opened::Front;
            }
            if deps.is_some() && pending_app!() == Some(name.as_str()) {
                deps_detached = false;
                break 'open Opened::Queued;
            }
            switcher = None;
            app_path = apps[at].group.clone();
            let rows = app_rows(&apps, &app_path);
            app_selected =
                rows.iter().position(|r| matches!(r, AppRow::App(i) if *i == at)).unwrap_or(0)
                    as i32;
            app_scroll = 0;
            apply_app_list(
                &screen,
                &app_labels(&apps, &rows, &app_path),
                app_selected,
                &EMPTY_BUTTONS,
                app_scroll,
                &app_path,
            );
            screen.set_screen(Screen::Apps);
            eprintln!("app            {name} opened {}", $why);
            if begin_app!(at as i32) {
                Opened::Starting
            } else {
                Opened::Refused
            }
        }};
    }

    // The keyboard an app asked for, put away: the app gets what was typed, or None
    // for a cancel, and the panel back with its current frame. Our own screen goes
    // back to the one it was over, unless something else has changed it since.
    #[cfg(feature = "wayland")]
    macro_rules! app_kb_done {
        ($typed:expr) => {
            if let KbFor::App { name, asked, over } =
                std::mem::replace(&mut kb_for, KbFor::Profile(String::new()))
            {
                let typed: Option<String> = $typed;
                eprintln!(
                    "app            {name} text {}",
                    if typed.is_some() { "typed" } else { "cancelled" }
                );
                asked.typed(typed.as_deref());
                kb = None;
                press.cancel();
                if screen.get_screen() == Screen::TextInput {
                    screen.set_screen(over);
                }
                wl_fresh = true;
                window.request_redraw();
            }
        };
    }

    // Open one of the detail screens from the menu row under the cursor.
    macro_rules! open_detail {
        ($which:expr) => {{
            let which: demo::Detail = $which;
            // A `5G Modem` entry opens its own modem.
            live = Some(if which == demo::Detail::Modem {
                detail::Live::modem(demo::modem_key(&demo::rows(stack.last().unwrap().0), selected))
            } else {
                detail::Live::open(which)
            });
            parked = None;
            detail_offset = 0;
            detail_qr = false;
            // Build the rows now rather than waiting for the poller: its first fetch
            // can equal the value the watch started with, in which case it never
            // reports dirty and the previous screen's rows would stay.
            detail_dirty = true;
            applying = detail::Applying::No;
            apply_rx = None;
            // Push the crumb so the trail reads "> Settings > Battery info", which is
            // what the prototype's stack-derived breadcrumb gives.
            stack.last_mut().unwrap().1 = selected;
            stack.last_mut().unwrap().2 = scroll;
            let trail = demo::crumb(&stack, which.title());
            screen.set_breadcrumb(trail.as_str().into());
            screen.set_screen(match which {
                demo::Detail::Ethernet => Screen::Ethernet,
                demo::Detail::Modem => Screen::Modem,
                _ => Screen::Detail,
            });
            eprintln!("detail         {}", which.title());
        }};
    }

    // Turn Debug Mode, which adds or drops rows above its own and in the main menu, so
    // each level of the stack, the open one included, is pointed back at the row it
    // had selected. The Debug Mode row and the System Update page both come here.
    macro_rules! set_debug {
        ($on:expr) => {{
            let on: bool = $on;
            let top = stack.last_mut().unwrap();
            (top.1, top.2) = (selected, scroll);
            let held: Vec<_> = stack
                .iter()
                .map(|(menu, sel, _)| demo::rows(menu).get(*sel as usize).copied())
                .collect();
            flipper_ui::settings::set_debug_mode(on);
            eprintln!("settings       debug mode {}", if on { "on" } else { "off" });
            for ((menu, sel, scroll), row) in stack.iter_mut().zip(held) {
                let Some(row) = row else { continue };
                if let Some(at) = demo::rows(menu).iter().position(|r| std::ptr::eq(*r, row)) {
                    let moved = at as i32 - *sel;
                    *sel += moved;
                    *scroll = (*scroll + moved).max(0);
                }
            }
            (_, selected, scroll) = *stack.last().unwrap();
            demo::apply_menu(&screen, stack.last().unwrap().0, &net_now);
        }};
    }

    // Flip a toggle row. Debug Mode adds or drops rows above it and in the main menu,
    // so each level of the stack, the open one included, is pointed back at the row
    // it had selected.
    macro_rules! toggle {
        ($row:expr) => {{
            match $row.act {
                demo::Act::DebugMode => set_debug!(!flipper_ui::settings::debug_mode()),
                _ => {
                    net.set_airplane(!net_now.airplane);
                    // Back on, every modem starts its search afresh.
                    if net_now.airplane {
                        flipper_ui::modem_manager::reset_all_after(
                            flipper_ui::modem_manager::RADIO_SETTLE,
                        );
                    }
                }
            }
        }};
    }

    // The home screen, from wherever we are: what Back would drop on the way out of
    // each screen, dropped at once, and the menu back to its top. Esc does this from
    // our own screens, and an app does it with `POST /home` for an Esc it leaves.
    macro_rules! go_home {
        () => {{
            close_boot!();
            live = None;
            parked = None;
            detail_qr = false;
            eth_open = false;
            eth_scroll = 0.0;
            wifi_live = None;
            wifi_op = None;
            wifi_toast = None;
            wifi_modal = wifi::Modal::None;
            app_path.clear();
            app_selected = 0;
            app_scroll = 0;
            mgr_info = None;
            // An install keeps going and its card leads back to the log, as when Back
            // leaves it; a finished one goes, with the card of a failure.
            match deps.take() {
                Some(stage @ Deps::Installing(..)) if !deps_detached => {
                    deps = Some(stage);
                    stash_front(&mut recents, pending_app!().map(str::to_string), &frame);
                    deps_detached = true;
                }
                Some(Deps::Done(idx, Err(_))) if !deps_detached => {
                    if let Some(entry) = apps.get(idx as usize) {
                        recents.close(&entry.name);
                    }
                }
                Some(Deps::Done(..)) if !deps_detached => {}
                other => deps = other,
            }
            stack.truncate(1);
            (_, selected, scroll) = stack[0];
            demo::apply_menu(&screen, stack[0].0, &net_now);
            screen.set_breadcrumb("".into());
            screen.set_screen(Screen::Idle);
            window.request_redraw();
        }};
    }

    loop {
        // The app in front asked for the background: for Back on its first step, or,
        // when true, for an Esc it left, which lands on the home screen.
        #[cfg(feature = "wayland")]
        let mut asked_leave: Option<bool> = None;
        // A desktop handing a bundle over: list it, start it or front it, and answer.
        // The reply says what was accepted, not what came of it: the outcome shows on
        // the panel as it does for a launch from the list.
        while let Some(req) = ipc.as_mut().and_then(|l| l.poll()) {
            let path = match req.request.clone() {
                flipper_ui::ipc::Request::Ping => {
                    req.ok("flipctl");
                    continue;
                }
                flipper_ui::ipc::Request::Open(path) => path,
                flipper_ui::ipc::Request::Keyboard { title, text, pid } => {
                    // Over the app that asked, and only while it is the one in front:
                    // the keys are going to it, so it is the only one that can expect
                    // them to come back as text.
                    #[cfg(feature = "wayland")]
                    {
                        let asker = wl_front
                            .as_deref()
                            .filter(|_| wl_drawn && kb.is_none() && usb_ask.is_none())
                            .and_then(|name| wl_apps.iter().find(|a| a.name == name))
                            .filter(|a| a.owns(pid));
                        if let Some(app) = asker {
                            eprintln!("app            {} asks for text", app.name);
                            kb = Some(flipper_ui::keyboard::TextInput::new(&title, &text));
                            kb_for = KbFor::App {
                                name: app.name.clone(),
                                asked: req,
                                over: screen.get_screen(),
                            };
                            kb_dirty = true;
                            press.cancel();
                            screen.set_screen(Screen::TextInput);
                            window.request_redraw();
                        } else {
                            req.refused("only the app in front can ask, one at a time");
                        }
                    }
                    #[cfg(not(feature = "wayland"))]
                    {
                        let _ = (title, text, pid);
                        req.refused("no app is in front");
                    }
                    continue;
                }
                flipper_ui::ipc::Request::Leave { pid, home } => {
                    // Only from the app in front, the one the Back it answers went to.
                    #[cfg(feature = "wayland")]
                    {
                        let asker = wl_front
                            .as_deref()
                            .and_then(|name| wl_apps.iter().find(|a| a.name == name))
                            .filter(|a| a.owns(pid));
                        if asker.is_some() {
                            asked_leave = Some(home);
                            req.done();
                        } else {
                            req.refused("only the app in front can leave");
                        }
                    }
                    #[cfg(not(feature = "wayland"))]
                    {
                        let _ = (pid, home);
                        req.refused("no app is in front");
                    }
                    continue;
                }
                flipper_ui::ipc::Request::ScreenRecord { pid } => {
                    // From the app in front, which goes to the background as it is
                    // answered so that what it records is the screen underneath.
                    #[cfg(feature = "wayland")]
                    {
                        let asker = wl_front
                            .as_deref()
                            .filter(|_| rec_tap.is_none())
                            .and_then(|name| wl_apps.iter().find(|a| a.name == name))
                            .filter(|a| a.owns(pid))
                            .map(|a| a.name.clone());
                        match asker {
                            Some(name) => match req
                                .stream()
                                .and_then(|s| flipper_ui::screen_rec::Tap::new(s, name.clone()))
                            {
                                Ok(tap) => {
                                    eprintln!("app            {name} records the panel");
                                    rec_tap = Some(tap);
                                    asked_leave = Some(false);
                                    screen.set_recording(true);
                                    strip_for = None;
                                }
                                Err(e) => eprintln!("app            {name} cannot record: {e}"),
                            },
                            None => req.refused("only the app in front can record, one at a time"),
                        }
                    }
                    #[cfg(not(feature = "wayland"))]
                    {
                        let _ = pid;
                        req.refused("no app is in front");
                    }
                    continue;
                }
            };
            if !demo::can_host_apps() {
                req.err("cannot host apps");
                continue;
            }
            // A file copied a second ago is listed too.
            apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
            apps_dirty = true;
            let at = match apps.iter().position(|a| a.bundle == path) {
                Some(at) => at,
                None => match flipper_ui::bundle::read(&path, &[]) {
                    Ok(entry) => {
                        apps.push(entry);
                        apps.len() - 1
                    }
                    Err(flipper_ui::app::Skip::NotOurs) => {
                        req.err("not a flipctl app");
                        continue;
                    }
                    Err(flipper_ui::app::Skip::NotAppImage) => {
                        req.err("not an AppImage");
                        continue;
                    }
                    Err(flipper_ui::app::Skip::Unreadable(_)) => {
                        req.err("not found");
                        continue;
                    }
                },
            };
            let name = apps[at].name.clone();
            match open_app!(at, "from a desktop") {
                #[cfg(feature = "wayland")]
                Opened::Front => req.ok(&format!("front {name}")),
                Opened::Queued => req.ok(&format!("queued {name}")),
                Opened::Starting => req.ok(&format!("starting {name}")),
                Opened::Refused => req.err(&format!("{name} cannot start; the panel says why")),
            }
        }

        // A recording ends when its app hangs up or quits. Its app coming back to the
        // front holds it, before that app's first frame is committed, so the recorder
        // never films itself.
        #[cfg(feature = "wayland")]
        if let Some(tap) = rec_tap.as_mut() {
            let quit = !wl_apps.iter().any(|a| a.name == tap.owner());
            if quit || tap.over() {
                eprintln!("app            {} stops recording the panel", tap.owner());
                rec_tap = None;
                screen.set_recording(false);
                strip_for = None;
            } else {
                tap.front(wl_front.as_deref());
            }
        }

        // An app's keyboard outlives nothing: the app that asked has gone, or is no
        // longer the one in front, so nobody is waiting for the text.
        #[cfg(feature = "wayland")]
        if matches!(&kb_for, KbFor::App { name, .. } if wl_front.as_deref() != Some(name.as_str()))
        {
            app_kb_done!(None);
        }

        #[cfg(feature = "remote")]
        if let Some(view) = web.as_mut() {
            // A browser opening mid-idle needs the screen as it stands; nothing
            // has changed, so nothing would otherwise be sent.
            if view.take_new_viewer() {
                // Whichever of the two is actually on the glass. Under an app that
                // is the app's last frame; our own buffer holds the screen it
                // covered, and sending that is how a viewer ended up watching a
                // spinner over an app that had already started.
                let showing: &[flipper_ui::pixel::Gray8] =
                    if app_frame_seen.is_empty() { &frame } else { &app_frame_seen };
                if !showing.is_empty() {
                    eprintln!(
                        "remote viewer  connected, sending the current {} frame",
                        if app_frame_seen.is_empty() { "panel" } else { "app" }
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
        if let Some(sink) = sink.as_mut() {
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
        if let Some(host) = host.as_mut() {
            for app in wl_apps.iter_mut().filter(|a| !a.placed) {
                let pid = app.session.pid();
                match host.claim(&app.place, pid) {
                    Ok(true) => {
                        app.placed = true;
                        // Moving a container focuses it, and an app that takes seconds
                        // to draw is placed long after the user has moved on: Doom
                        // finishing its startup took the keyboard off whatever was in
                        // front. Forgetting where the focus was sends it back there on
                        // this same turn.
                        focused_place = None;
                        eprintln!(
                            "app            {} placed on {} (pid {pid})",
                            app.name, app.place.output
                        );
                    }
                    Ok(false) => {}
                    Err(e) => eprintln!("app            {} cannot be placed: {e}", app.name),
                }
            }
        }

        // An app that has ended, whether it was asked to or crashed on its own: its
        // card goes, its output goes back, and the panel returns to whatever the app
        // was opened from. A card that leads to a dead process is worse than no card.
        #[cfg(feature = "wayland")]
        {
            let mut at = 0;
            while at < wl_apps.len() {
                if wl_apps[at].session.alive() {
                    at += 1;
                    continue;
                }
                let gone = wl_apps.remove(at);
                eprintln!("app            {} ended", gone.name);
                if let Some(host) = host.as_mut() {
                    host.release(gone.place.clone(), gone.size.0, gone.size.1);
                }
                attention.remove(&gone.name);
                recents.close(&gone.name);
                if let Some(sw) = switcher.as_mut() {
                    if sw.drop_card(&gone.name) {
                        switch_dirty = true;
                        if sw.is_empty() {
                            switcher = None;
                            screen.set_screen(launched_from);
                        }
                    }
                }
                if wl_front.as_deref() == Some(gone.name.as_str()) {
                    wl_front = None;
                    screen.set_screen(launched_from);
                    window.request_redraw();
                }
            }
        }

        // The keyboard goes to the workspace that is focused, and placing a window
        // does not focus it: an app moved onto its own output stayed unfocused, so
        // every key went to whichever app had the focus before. Checked here rather
        // than at each launch, because a card coming forward and a window being placed
        // are two ways into the same state, and one IPC call per change is the cost.
        #[cfg(feature = "wayland")]
        if let Some(host) = host.as_mut() {
            let want = wl_front
                .as_deref()
                .and_then(|name| wl_apps.iter().find(|a| a.name == name))
                .filter(|a| a.placed)
                .map(|a| a.place.clone());
            if let Some(place) = want {
                if focused_place.as_ref() != Some(&place.workspace) {
                    match host.focus(&place) {
                        Ok(()) => {
                            focused_place = Some(place.workspace);
                            eprintln!("app            keys go to {}", place.output);
                        }
                        Err(e) => eprintln!("app            cannot focus {}: {e}", place.output),
                    }
                }
            } else {
                focused_place = None;
            }
        }

        // How fast each app's output runs, by what is looking at it: the panel, the
        // deck, or nothing. One IPC call per change, and none when nothing changed.
        #[cfg(feature = "wayland")]
        if let Some(host) = host.as_mut() {
            // Every app the deck is showing, since every one of them is on screen.
            let watched: Vec<String> = switcher
                .as_ref()
                .map(|sw| sw.shown().into_iter().map(str::to_string).collect())
                .unwrap_or_default();
            for app in wl_apps.iter() {
                let typing = matches!(kb_for, KbFor::App { .. });
                let want = if wl_front.as_deref() == Some(app.name.as_str()) && !typing {
                    // An app in front that has drawn the same picture for a while is
                    // not worth sixty repaints a second. Half a second of stillness at
                    // the front rate, so a pause between frames is not mistaken for an
                    // app that has settled.
                    if app.session.still() > 30 {
                        flipper_ui::sway::Attention::Calm
                    } else {
                        flipper_ui::sway::Attention::Front
                    }
                } else if watched.iter().any(|name| name == &app.name) {
                    flipper_ui::sway::Attention::Card
                } else {
                    flipper_ui::sway::Attention::Idle
                };
                if attention.get(&app.name) != Some(&want) {
                    if host.attend(&app.place, want, app.size.0, app.size.1).is_ok() {
                        attention.insert(app.name.clone(), want);
                    }
                }
            }
        }

        // A launch on the last turn means everything still queued predates the app that
        // now has the panel: dropped rather than delivered, because Back and AppSwitch
        // put the front app away and would have retired this one before it ever drew.
        // Emptied here, above the block that consumes the queue: below it, which is
        // where this started, the keys had already been delivered.
        if drop_pending {
            drop_pending = false;
            pending_input.clear();
            pending_remote.clear();
        }

        // The battery, the radios and the modem. Above the front-app block, because
        // an app that borrows the status bar wears what this reads: polled below it,
        // the borrowed bar was lifted once at launch and then said the same thing for
        // as long as the app was in front.
        if let Some(now) = status.poll() {
            #[cfg(feature = "wayland")]
            {
                // The bar an app wears over its own frame is drawn from the scene's own
                // numbers, so it is worth lifting again once they have changed.
                strip_for = None;
            }
            apply_status(&screen, now);
            // The Ethernet row follows the bar: no watcher says when a cable goes in.
            if std::ptr::eq(stack.last().unwrap().0, &demo::NETWORK)
                && screen.get_screen() == Screen::Menu
            {
                demo::apply_menu(&screen, &demo::NETWORK, &net_now);
            }
            eprintln!(
                "status         battery {}% charging={} eth={:?} wifi={} modem={}",
                now.battery, now.charging, now.ethernet, now.wifi_connected, now.modem_available
            );
        }
        // The Desktop card follows the HDMI cable. Started while the card is up, kept
        // under the deck, dropped anywhere else.
        match screen.get_screen() {
            Screen::Menu if screen.get_menu_head_card() => {
                let w = hdmi_live.get_or_insert_with(|| {
                    flipper_ui::watch::Watch::spawn(
                        "watch-hdmi",
                        Duration::from_secs(1),
                        String::new(),
                        demo::hdmi_info,
                    )
                });
                if w.take_dirty() {
                    screen.set_menu_head_info(w.get().as_str().into());
                }
            }
            Screen::Switcher => {}
            _ => hdmi_live = None,
        }

        // The browser view's retry is machine work too: a port busy at startup frees
        // up on its own, and waiting for the panel to come back before noticing meant
        // a long app session ran deaf to the end of it.
        // A port that was taken at startup will not stay taken: the usual cause is
        // an older instance still shutting down, and the endpoint carries the two
        // keys the compositor reserves for us, so keep trying rather than running on
        // half deaf.
        #[cfg(feature = "remote")]
        if web.is_none() && remote.is_some() && rebind.elapsed() >= Duration::from_secs(5) {
            rebind = Instant::now();
            let addr = remote.clone().unwrap_or_default();
            let dir = assets_dir.clone();
            if let Ok(view) =
                flipper_ui::remote::RemoteView::bind_with_peer(&addr, dir, peer.clone())
            {
                eprintln!("remote view    http://{}/ (bound on retry)", view.addr());
                web = Some(view);
            }
        }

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
        if host.as_mut().is_some_and(|h| !h.alive()) {
            let lost: Vec<String> = wl_apps.iter().map(|a| a.name.clone()).collect();
            eprintln!(
                "host           the compositor died, taking {} with it",
                if lost.is_empty() { "no apps".into() } else { lost.join(", ") }
            );
            for name in &lost {
                recents.close(name);
            }
            wl_apps.clear();
            host = None;
            if wl_front.is_some() {
                wl_front = None;
                screen.set_screen(launched_from);
                window.request_redraw();
            }
        }

        // The USB-C port, whoever owns the panel: a phone plugged in is news over
        // an app as much as over the menu.
        if usb_watch.take_dirty() {
            usb_settle = Some(Instant::now() + USB_SETTLE);
        }
        if usb_settle.is_some_and(|at| Instant::now() >= at) {
            usb_settle = None;
            if let Some(port) = flipper_ui::usb_pd::Port::read() {
                if port.partner.is_none() {
                    usb_asked = false;
                    // Unplugged mid-question: nothing is left to answer it about.
                    if usb_ask.take().is_some() {
                        press.cancel();
                        usb_dirty = true;
                        #[cfg(feature = "wayland")]
                        {
                            wl_fresh = true;
                        }
                    }
                } else if USB_ASK_ON_PLUG
                    && port.worth_asking()
                    && !usb_asked
                    && usb_ask.is_none()
                    && usb_applying.is_none()
                {
                    usb_asked = true;
                    eprintln!("usb power      something to power is plugged in, asking");
                    ask_usb_power!(port);
                }
                // The Settings row shows the set on offer.
                if screen.get_screen() == Screen::Menu {
                    demo::apply_menu(&screen, stack.last().unwrap().0, &net_now);
                }
            }
        }
        if let Some(rx) = usb_applying.as_ref() {
            match rx.try_recv() {
                Ok(result) => {
                    usb_applying = None;
                    usb_settle = Some(Instant::now());
                    if let Err(e) = result {
                        eprintln!("usb power      not changed: {e}");
                        dialog = Some(Dialog {
                            lines: vec!["Could not change".into(), "USB-C1 power output".into()],
                            left: "Back",
                            right: "",
                            act: DialogAct::None,
                        });
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => usb_applying = None,
            }
        }

        match deps.take() {
            Some(Deps::Checking(idx, rx)) => match rx.try_recv() {
                Ok(m) if m.is_empty() => {
                    // Nothing missing: start it, no questions.
                    if let Some(entry) = apps.get(idx as usize) {
                        {
                            let _ = entry;
                            // Back comes back to where begin_app! said it was started.
                            if matches!(launched_from, Screen::Manager | Screen::ManagerInfo) {
                                mgr_dirty = true;
                            }
                            #[cfg(feature = "wayland")]
                            {
                                let args = take_args(&mut launch_args, &entry.name);
                                wl_front =
                                    start_hosted(entry, &apps, &mut host, &mut wl_apps, &args);
                                wl_since = Instant::now();
                                wl_drawn = false;
                                wl_fresh = true;
                                // As above: a press that predates the app is not a
                                // request to leave it.
                                drop_pending = true;
                                if wl_front.is_some() {
                                    recents.open(&entry.name, flipper_ui::switcher::Kind::App);
                                    continue;
                                }
                            }
                            continue;
                        }
                    }
                }
                Ok(m) => {
                    eprintln!(
                        "app            {} needs {}",
                        apps.get(idx as usize).map_or("?", |a| a.name.as_str()),
                        m.summary()
                    );
                    // Name what is being agreed to: consenting to an install
                    // without being told what is not consent.
                    let count = m.apt.len();
                    let mut lines = vec![format!(
                        "Install {count} package{}?",
                        if count == 1 { "" } else { "s" }
                    )];
                    lines.extend(dialog_wrap(&m.apt));
                    dialog = Some(Dialog {
                        lines,
                        left: "Cancel",
                        right: "Install",
                        act: DialogAct::InstallDeps,
                    });
                    deps = Some(Deps::Asking(idx, m));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    deps = Some(Deps::Checking(idx, rx));
                }
                Err(_) => {}
            },
            Some(Deps::Installing(idx, log_rx, done_rx)) => {
                while let Ok(line) = log_rx.try_recv() {
                    deps_log.extend(wrap_log(&line));
                }
                match done_rx.try_recv() {
                    Ok(result) => {
                        if let Err(e) = &result {
                            eprintln!("app            install failed: {e}");
                            // Only when it is not already there: stderr is
                            // streamed into the log, so the reason for a failed
                            // apt run has usually been shown once already and the
                            // title says it failed.
                            if !deps_log.iter().any(|l| e.contains(l.trim())) {
                                deps_log.extend(wrap_log(e));
                            }
                        }
                        if deps_detached {
                            // Done, so the log is worth seeing again: this is where Ready or
                            // Failed is said, and where the Run key sits. Not over a hosted
                            // app, though -- taking the panel from something the user is
                            // using, to announce a build, is worse than letting them come
                            // back to it through the card.
                            #[cfg(feature = "wayland")]
                            let busy = wl_front.is_some();
                            #[cfg(not(feature = "wayland"))]
                            let busy = false;
                            eprintln!(
                                "app            {} finished while its log was hidden: {}{}",
                                apps.get(idx as usize).map_or("?", |a| a.name.as_str()),
                                if result.is_ok() { "ok" } else { "failed" },
                                if busy { ", staying hidden" } else { ", showing it" }
                            );
                            deps_detached = busy;
                        }
                        deps = Some(Deps::Done(idx, result));
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        deps = Some(Deps::Installing(idx, log_rx, done_rx));
                    }
                    Err(_) => deps = Some(Deps::Done(idx, Err("install thread died".into()))),
                }
            }
            other => deps = other,
        }

        // The browser page can install and remove too, and it is a different thread
        // with no idea what is on the panel. It is told what is running, so it
        // refuses to delete one of those, and it says when it has changed the
        // folder, so the list here is looked at again rather than going stale.
        #[cfg(feature = "remote")]
        if let Some(view) = web.as_ref() {
            #[cfg(feature = "wayland")]
            view.set_running(wl_apps.iter().map(|a| a.name.clone()).collect());
            #[cfg(not(feature = "wayland"))]
            view.set_running(Vec::new());
            if view.take_apps_changed() {
                apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
                apps_dirty = true;
                if let Shop::Open(offers) = &shop {
                    mgr_offers = offer_labels(offers, &flipper_ui::app::roots());
                }
                mgr_dirty = true;
                eprintln!("apps           {} found after a change from the page", apps.len());
            }
        }

        // Debug Mode, from the System Update page.
        #[cfg(feature = "remote")]
        if let Some(on) = web.as_ref().and_then(|view| view.take_debug()) {
            if on != flipper_ui::settings::debug_mode() {
                set_debug!(on);
                window.request_redraw();
            }
        }

        // An app the page asked to start. Taken out of the borrow first, because
        // starting one touches half the loop's state, and then run through exactly
        // the path a key press takes: the runtime check and the question about
        // missing packages are the same whoever pressed it.
        #[cfg(feature = "remote")]
        {
            let from_page = web.as_ref().and_then(|view| view.take_launch());
            if let Some(key) = from_page {
                match apps.iter().position(|a| a.key == key) {
                    Some(at) => {
                        eprintln!("apps           starting {key} from the page");
                        let _ = begin_app!(at as i32);
                    }
                    None => {
                        eprintln!("apps           the page asked for {key}, which is not here")
                    }
                }
            }
        }

        // The catalogue, whenever the thread that asked for it has an answer. Here
        // rather than in the key handler because it arrives on its own schedule and
        // the tab is showing a notice until it does.
        if let Shop::Opening(rx) = &shop {
            use std::sync::mpsc::TryRecvError;
            match rx.try_recv() {
                Ok(Ok(offers)) => {
                    eprintln!("apps           catalogue: {} on offer", offers.len());
                    mgr_offers = offer_labels(&offers, &flipper_ui::app::roots());
                    mgr_pickable = true;
                    shop = Shop::Open(offers);
                    mgr_dirty = true;
                }
                Ok(Err(e)) => {
                    eprintln!("apps           catalogue: {e:?}");
                    mgr_offers = offer_notice(&e.short());
                    mgr_pickable = false;
                    shop = Shop::Shut;
                    mgr_dirty = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    mgr_offers = offer_notice("the app catalogue did not answer");
                    mgr_pickable = false;
                    shop = Shop::Shut;
                    mgr_dirty = true;
                }
            }
        }

        // An install under way. The dialog it was confirmed in is also where it
        // reports, so the question turns into progress in place.
        if let Some(inst) = &mut installing {
            use flipper_ui::app::human_size;
            use std::sync::mpsc::TryRecvError;
            let mut ended = None;
            loop {
                match inst.rx.try_recv() {
                    Ok(Step::Begin(name, at, of)) => {
                        inst.name = name;
                        inst.at = at;
                        inst.of = of;
                        inst.so_far = 0;
                    }
                    Ok(Step::Fetching(so_far, total)) => {
                        inst.so_far = so_far;
                        inst.total = total;
                    }
                    Ok(Step::Failed(e)) => {
                        ended = Some(Err(e));
                        break;
                    }
                    Ok(Step::Done) => {
                        ended = Some(Ok(()));
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        ended = Some(Err("the install stopped".into()));
                        break;
                    }
                }
            }
            match ended {
                None => {
                    let which = if inst.of > 1 {
                        format!("{} ({} of {})", inst.name, inst.at + 1, inst.of)
                    } else {
                        inst.name.clone()
                    };
                    dialog = Some(Dialog {
                        lines: vec![
                            which,
                            format!(
                                "{} of {}",
                                human_size(inst.so_far),
                                human_size(inst.total.max(inst.so_far))
                            ),
                        ],
                        left: "",
                        right: "",
                        act: DialogAct::None,
                    });
                }
                Some(outcome) => {
                    let name = inst.name.clone();
                    installing = None;
                    // Whatever happened, something may now be on disk that was not
                    // before: a queue can fail on its second file with its first one
                    // installed, so the lists are rebuilt either way.
                    apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
                    apps_dirty = true;
                    if let Shop::Open(offers) = &shop {
                        mgr_offers = offer_labels(offers, &flipper_ui::app::roots());
                    }
                    mgr_dirty = true;
                    dialog = match outcome {
                        Ok(()) => {
                            eprintln!("apps           {name} installed");
                            // Said rather than implied. The row behind this changes
                            // to "installed" either way, but a download that ends in
                            // the dialog simply vanishing reads as one that gave up.
                            // It closes by itself once read, since nothing is asked.
                            let lines = vec![name, "installed".into()];
                            notice = Some((
                                lines.clone(),
                                Instant::now() + Duration::from_millis(timing::NOTICE_MS as u64),
                            ));
                            Some(Dialog { lines, left: "Back", right: "", act: DialogAct::None })
                        }
                        Err(e) => {
                            eprintln!("apps           {name} not installed: {e}");
                            let words: Vec<String> =
                                e.split(' ').map(str::to_string).collect::<Vec<_>>();
                            let mut lines = vec![name];
                            lines.extend(dialog_wrap(&words));
                            Some(Dialog { lines, left: "Back", right: "", act: DialogAct::None })
                        }
                    };
                }
            }
        }

        // The Apps list, drawn again once it is the screen: after a rediscovery, or
        // the first time it is shown at all. Flag-driven rather than every pass,
        // because handing Slint a fresh model is a change even when the rows are
        // identical, and doing that on a still screen repaints the panel forever.
        if apps_dirty && screen.get_screen() == Screen::Apps {
            apps_dirty = false;
            let rows = app_rows(&apps, &app_path);
            app_selected = app_selected.min((rows.len() as i32 - 1).max(0));
            app_scroll = app_scroll.min(app_selected);
            apply_app_list(
                &screen,
                &app_labels(&apps, &rows, &app_path),
                app_selected,
                &EMPTY_BUTTONS,
                app_scroll,
                &app_path,
            );
        }

        // The manager's list, drawn again when it comes back from behind an app it
        // started: the body it draws into is the Apps screen's too.
        if mgr_dirty && screen.get_screen() == Screen::Manager {
            mgr_dirty = false;
            apply_manager(
                &screen,
                &apps,
                &mgr_offers,
                mgr_pickable,
                mgr_install,
                mgr_selected,
                mgr_scroll,
            );
        }

        // The host compositor runs with no input devices at all: flipctl holds the
        // buttons, so every press is forwarded, physical and simulated alike, but for
        // AppSwitch, and Back to an app that does not take it. Those two are what
        // sends an app to the background, and an app that takes Back asks for that
        // itself when it has no step left to go back.
        // Not while the USB-C question is up: it has the panel and the keys.
        #[cfg(feature = "wayland")]
        if let Some(front) =
            wl_front.clone().filter(|_| usb_ask.is_none() && !matches!(kb_for, KbFor::App { .. }))
        {
            let mut leave = asked_leave.map(|home| if home { Away::Home } else { Away::Back });
            let takes_back = wl_apps.iter().any(|a| a.name == front && a.takes_back);
            for event in pending_input.drain(..).chain(pending_remote.drain(..)) {
                if keylog {
                    eprintln!("key            {:?} down={} to {front}", event.key, event.down);
                }
                match event.key {
                    FlipperKey::AppSwitch => {
                        if event.down {
                            leave = Some(Away::Deck);
                        }
                    }
                    FlipperKey::Back if !takes_back => {
                        if event.down {
                            leave.get_or_insert(Away::Back);
                        }
                    }
                    key => {
                        if let Some(app) = wl_apps.iter_mut().find(|a| a.name == front) {
                            // A portrait app's directions are its own: the compositor turns
                            // its frame onto the glass, so the panel's up is the page's
                            // right and the d-pad has to turn with it. `Ok` and the soft
                            // row are named buttons and pass through untouched.
                            let sent = app.rotate.turn_key(key);
                            app.session.key(u32::from(sent.to_evdev()), event.down);
                            // What the app was given is what has to come back up: a held
                            // direction is tracked turned, or the release lands on a key
                            // the app never saw held.
                            wl_held.retain(|k| *k != sent);
                            if event.down {
                                wl_held.push(sent);
                            }
                            // The frame this press causes is the one being waited for,
                            // so the app is quick again before it draws rather than a
                            // tenth of a second afterwards.
                            app.session.stir();
                        }
                    }
                }
            }

            // Read, fit, commit. The app draws into its own compositor, we take the
            // frame, scale it to the panel and put it there ourselves, which is what
            // makes chrome over an app, a transition between two of them and a live
            // card for one in the background all possible at all.
            for app in wl_apps.iter_mut() {
                let on = app.name == front;
                app.session.stream(on);
            }

            if let Some(app) = wl_apps.iter_mut().find(|a| a.name == front) {
                let read = Instant::now();
                // Read on the app's own thread, so the next frame is being fetched
                // while this one goes out over SPI. The first frame after coming to
                // the front is taken as it is: an app that is not changing is still
                // what should be on the panel.
                let taken = if wl_fresh { app.session.latest() } else { app.session.fresh() };
                if let Some(bytes) = taken {
                    let captured = read.elapsed();
                    wl_fresh = false;
                    // Nothing to convert and nothing to scale: the reader hands over a
                    // panel-sized greyscale frame, which is exactly what the sink takes.
                    // An app that asked for the status bar gets a copy with our own top
                    // rows painted in, which is the one case worth 36KB.
                    let (wants_status, turn) = (app.status, app.rotate);
                    let ready: &[flipper_ui::pixel::Gray8] = if wants_status {
                        app_view.copy_from_slice(flipper_ui::pixel::from_bytes(&bytes));
                        paint_status(&mut app_view, &status_strip, status_long, turn);
                        &app_view
                    } else {
                        flipper_ui::pixel::from_bytes(&bytes)
                    };
                    let put = Instant::now();
                    let all = flipper_ui::pixel::Rect::new(0, 0, PANEL_W, PANEL_H);
                    if let Some(sink) = sink.as_mut() {
                        if let Err(e) =
                            sink.commit(flipper_ui::Frame::new(ready, PANEL_W, PANEL_H), all)
                        {
                            eprintln!("app            frame not shown: {e}");
                        }
                    }
                    if let Some(tap) = rec_tap.as_mut() {
                        tap.frame(Some(&front), ready, PANEL_W, PANEL_H);
                    }
                    // The browser view shows the panel, so it gets the same frame, and
                    // only while somebody is looking.
                    #[cfg(feature = "remote")]
                    if let Some(view) = web.as_mut() {
                        if view.viewers() > 0 {
                            let _ =
                                view.commit(flipper_ui::Frame::new(ready, PANEL_W, PANEL_H), all);
                        }
                    }
                    // Kept for a viewer who has not connected yet. Only while the
                    // browser view is up at all, since it is a panel-sized copy.
                    #[cfg(feature = "remote")]
                    if web.is_some() {
                        app_frame_seen.clear();
                        app_frame_seen.extend_from_slice(ready);
                    }
                    app_frames += 1;
                    app_capture += captured;
                    app_commit += put.elapsed();
                    wl_drawn = true;
                    // Its card is the frame itself, shared rather than copied.
                    if front_carded.elapsed() >= Duration::from_secs(1) {
                        front_carded = Instant::now();
                        recents.snapshot(&front, bytes.clone());
                        switch_dirty = true;
                    }
                }
            }

            // The status bar the app is borrowing, refreshed once a second. Rendered
            // from flipctl's own scene rather than assembled here, so it is the same
            // bar, in the same font, saying the same things as everywhere else. The
            // app draws nothing and has nothing to ask for: it loses its top 13 pixels
            // and gains a clock, a battery and the radios.
            // Lifted when the status has actually moved, not on a clock. The bar has
            // no seconds hand: it shows the battery, the radios and the modem, and the
            // poller says when any of those changed. A second's worth of rendering a
            // frame of our own to copy thirteen rows out of it, every second an app is
            // in front, bought nothing.
            if let Some(turn) = wl_apps
                .iter()
                .find(|a| a.name == front && a.status)
                .map(|a| a.rotate)
                .filter(|turn| strip_for.as_ref() != Some(&(front.clone(), *turn)))
            {
                // Recorded only once there is a strip to show for it, so a render
                // that failed is tried again on the next turn rather than leaving the
                // app wearing whatever the last app's bar said.
                let lifted = if turn == flipper_ui::Rotate::None {
                    // Landscape: flipctl's own bar, taken from its own scene, so it is
                    // the same bar in the same font rather than a copy of the idea.
                    window.request_redraw();
                    render_into(&window, &mut frame).is_some() && {
                        let rows =
                            usize::from(PANEL_W) * flipper_ui::theme::metric::STATUS_BAR_H as usize;
                        status_long = PANEL_W;
                        // Rebuilt rather than truncated: a turned app leaves a strip as
                        // long as the panel's height, and truncate cannot grow it back
                        // to the panel's width for a landscape one.
                        status_strip.clear();
                        status_strip.extend_from_slice(&frame[..rows]);
                        true
                    }
                } else {
                    // Turned: the bar has to be drawn to the length it will occupy,
                    // which is the panel's height, so the rendered one cannot be reused.
                    // Nothing is replaced when the render fails, so the pair stays whole
                    // and the next turn tries again.
                    match portrait_status(&window, &screen, PANEL_H) {
                        Some(strip) => {
                            status_long = PANEL_H;
                            status_strip = strip;
                            true
                        }
                        None => false,
                    }
                };
                if lifted {
                    strip_for = Some((front.clone(), turn));
                }
            }

            // What hosting costs, once a second, because it is the number that decides
            // whether compositing every app is the right trade. Counted always and
            // said only when asked: the counters are cheap and the line is not.
            if app_frames > 0 && app_counted.elapsed() >= Duration::from_secs(1) {
                let secs = app_counted.elapsed().as_secs_f32();
                if perflog {
                    eprintln!(
                        "app            {front} {:.1} fps, capture {:.1} ms, fit and commit {:.1} ms",
                        app_frames as f32 / secs,
                        app_capture.as_secs_f32() * 1000.0 / app_frames as f32,
                        app_commit.as_secs_f32() * 1000.0 / app_frames as f32,
                    );
                }
                app_frames = 0;
                app_capture = Duration::ZERO;
                app_commit = Duration::ZERO;
                app_counted = Instant::now();
            }

            // An app that has gone, or one that has shown nothing at all since it
            // started, must not keep the panel: flipctl would go on committing the
            // last frame with no way back.
            let alive =
                wl_apps.iter_mut().find(|a| a.name == front).is_some_and(|a| a.session.alive());
            let silent = !wl_drawn && wl_since.elapsed() > Duration::from_secs(10);
            if !alive || silent {
                if alive {
                    eprintln!("app            {front} drew nothing in 10s, giving the panel back");
                } else {
                    eprintln!("app            {front} exited, giving the panel back");
                    if let Some(at) = wl_apps.iter().position(|a| a.name == front) {
                        let gone = wl_apps.remove(at);
                        if let Some(host) = host.as_mut() {
                            host.release(gone.place.clone(), gone.size.0, gone.size.1);
                        }
                        attention.remove(&gone.name);
                        // And its card, which the reaper further up would have closed
                        // had it still been in wl_apps: this branch takes it out first,
                        // so an app that ended while it was in front used to leave a
                        // card behind that led nowhere.
                        recents.close(&gone.name);
                    }
                }
                wl_front = None;
                screen.set_screen(launched_from);
                window.request_redraw();
            }

            if let Some(away) = leave {
                // Left running, not stopped: an app in the background is the point of
                // a switcher, and its output keeps drawing for its card.
                eprintln!("app            {front} to the background");
                // Released before it goes: the Back it asked to leave on is usually
                // still down, and a release that came to us instead would leave the
                // key held in the app, which its client repeats.
                if let Some(app) = wl_apps.iter_mut().find(|a| a.name == front) {
                    for key in wl_held.drain(..) {
                        app.session.key(u32::from(key.to_evdev()), false);
                    }
                }
                wl_front = None;
                window.request_redraw();
                match away {
                    // The deck opens over the screen the app was started from, not
                    // over the app: Back from the deck is the way out, and it must
                    // not land back inside what it was opened over.
                    Away::Deck => {
                        before_switcher = launched_from;
                        swallow_release = Some(FlipperKey::AppSwitch);
                        switcher = Some(flipper_ui::switcher::Switcher::open(&recents, true));
                        switch_dirty = true;
                        screen.set_screen(Screen::Switcher);
                    }
                    Away::Back => screen.set_screen(launched_from),
                    Away::Home => go_home!(),
                }
            }

            // Anything that exited in the background, so its card stops claiming it
            // is running and its output goes back to the host rather than being
            // leaked, since sway can create an output and cannot destroy one.
            let mut ended: Vec<(flipper_ui::sway::Placement, (u32, u32), String)> = Vec::new();
            wl_apps.retain_mut(|a| {
                if a.session.alive() {
                    true
                } else {
                    eprintln!("app            {} exited", a.name);
                    ended.push((a.place.clone(), a.size, a.name.clone()));
                    false
                }
            });
            for (place, size, name) in ended {
                if let Some(host) = host.as_mut() {
                    host.release(place, size.0, size.1);
                }
                attention.remove(&name);
            }

            // With an app on the panel, none of flipctl's own screens are visible: not
            // on the panel, which has the app's frame, and not in the browser view,
            // which gets the same. So the rest of the loop, some two thousand lines of
            // deck rebuilds, dialog models, screen pollers and timers, is work nobody
            // can see, and it measured at about 9ms of every 29ms frame.
            //
            // Keys are collected further up, and everything else waits until the panel
            // is ours again, where taking it back forces a full repaint anyway.
            //
            // Paced before leaving, because the sleep that paces a turn is at the far
            // end of the loop and this skips it. On the panel the SPI transfer hides
            // that; headless there is nothing to wait on, and the loop spun a whole
            // core for as long as an app was in front.
            //
            // Waiting on the app's next frame rather than on the clock: a frame reaches
            // the panel as soon as it exists instead of up to a pace late, and an app
            // that has settled wakes the loop thirty times a second instead of a
            // hundred and twenty. The wait is short while frames are flowing, because
            // this is also the loop that serves the buttons, and a key cannot wait
            // longer than the frame it is meant to cause.
            // Nothing below this may be work the loop owes every turn: this `continue`
            // skips the whole rest of the body, and what has to happen whoever owns the
            // panel goes in the housekeeping section above instead.
            if leave.is_none() && wl_front.is_some() && wl_drawn {
                if bench {
                    continue;
                }
                if let Some(app) =
                    wl_apps.iter().find(|a| Some(a.name.as_str()) == wl_front.as_deref())
                {
                    let cap = if app.session.still() > 30 { 33 } else { 8 };
                    app.session.wait_ready(Duration::from_millis(cap));
                } else {
                    pace(bench);
                }
                continue;
            }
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
                    screen.get_screen(),
                    switcher.is_some(),
                    {
                        #[cfg(feature = "wayland")]
                        {
                            wl_front.as_deref()
                        }
                        #[cfg(not(feature = "wayland"))]
                        {
                            Option::<&str>::None
                        }
                    }
                );
            }
            // The USB-C question owns every key while it is up, over anything at all.
            // The key that answers it has its release swallowed too, so the screen
            // underneath never sees half a press.
            if usb_ask.is_some() {
                if !event.down {
                    if swallow_release == Some(event.key) {
                        swallow_release = None;
                    }
                    continue;
                }
                match event.key {
                    FlipperKey::Up => usb_ask.as_mut().unwrap().0.up(),
                    FlipperKey::Down => usb_ask.as_mut().unwrap().0.down(),
                    FlipperKey::Escape | FlipperKey::Back => {
                        swallow_release = Some(event.key);
                        press.button(FlipperKey::Escape, 0, Instant::now() + flash);
                    }
                    FlipperKey::Ok | FlipperKey::Run => {
                        swallow_release = Some(event.key);
                        press.button(FlipperKey::Run, 4, Instant::now() + flash);
                    }
                    _ => {}
                }
                usb_dirty = true;
                continue;
            }

            // The keyboard an app asked for owns every key, as the question above
            // does: AppSwitch would leave it up with nobody looking, and Back is
            // the keyboard's own. Done and Cancel answer the app.
            #[cfg(feature = "wayland")]
            if matches!(kb_for, KbFor::App { .. }) {
                if !event.down {
                    let front = wl_front.as_deref();
                    if let Some(app) = wl_apps.iter_mut().find(|a| Some(a.name.as_str()) == front) {
                        let sent = app.rotate.turn_key(event.key);
                        if wl_held.contains(&sent) {
                            wl_held.retain(|k| *k != sent);
                            app.session.key(u32::from(sent.to_evdev()), false);
                            continue;
                        }
                    }
                }
                let Some(input) = kb.as_mut() else { continue };
                if !event.down {
                    if input.release(event.key) {
                        kb_dirty = true;
                    }
                    continue;
                }
                match event.key {
                    FlipperKey::Escape => press.only(0, Instant::now() + flash),
                    FlipperKey::Run => press.only(4, Instant::now() + flash),
                    _ => {}
                }
                match input.key(event.key, true) {
                    Some(flipper_ui::keyboard::Exit::Save(text)) => app_kb_done!(Some(text)),
                    Some(flipper_ui::keyboard::Exit::Cancel) => app_kb_done!(None),
                    None => kb_dirty = true,
                }
                continue;
            }

            // The keyboard is the one screen that cares when a key is let go: a
            // held OK on the shift key latches caps lock.
            if !event.down {
                if swallow_release == Some(event.key) {
                    swallow_release = None;
                    continue;
                }
                if let Some(sw) = switcher.as_mut() {
                    switch_dirty = true;
                    match sw.key(event.key) {
                        Some(flipper_ui::switcher::Action::Close) => {
                            eprintln!("switcher       closing back to {:?}", before_switcher);
                            switcher = None;
                            // Back to the screen the deck was opened over. Nothing is
                            // focused and the recents order is untouched, so every app
                            // that was running still is, one Tab away. A question that
                            // was waiting when the deck opened is still waiting, so that
                            // comes back instead, wherever it was asked.
                            screen.set_screen(
                                if (deps.is_some() && !deps_detached) || dialog.is_some() {
                                    Screen::Apps
                                } else {
                                    before_switcher
                                },
                            );
                        }
                        Some(flipper_ui::switcher::Action::Launch(name, kind)) => {
                            switcher = None;
                            // A card for an app that is still being installed has nothing to
                            // launch: what it leads back to is the log.
                            if deps.is_some() && pending_app!() == Some(name.as_str()) {
                                deps_detached = false;
                                eprintln!("app            back to the install log (card)");
                                continue;
                            }
                            launch_card(&screen, &mut recents, &mut stack, &name, kind, &net_now);
                            mgr_dirty |= name == MANAGER_TITLE;
                        }
                        Some(flipper_ui::switcher::Action::Kill(name, _)) => {
                            // Dropping the session signals the app's process group, so a
                            // game and the shell that launched it go together. The host
                            // compositor stays up for the other apps, so its output and
                            // workspace are handed back separately, just below.
                            #[cfg(feature = "wayland")]
                            if let Some(at) = wl_apps.iter().position(|a| a.name == name) {
                                let gone = wl_apps.remove(at);
                                // The output goes back to the host rather than being
                                // abandoned: sway can create an output and cannot destroy
                                // one, so an afternoon of launching and killing would climb
                                // to HEADLESS-40.
                                if let Some(host) = host.as_mut() {
                                    host.release(gone.place.clone(), gone.size.0, gone.size.1);
                                }
                                attention.remove(&gone.name);
                                drop(gone);
                                if wl_front.as_deref() == Some(name.as_str()) {
                                    wl_front = None;
                                    screen.set_screen(launched_from);
                                    window.request_redraw();
                                }
                                recents.close(&name);
                                eprintln!("app            {name} killed");
                                continue;
                            }
                            // Nothing to stop: a screen leaves the stack and that is the
                            // whole of it.
                            recents.close(&name);
                        }
                        None => {}
                    }
                    continue;
                }

                if screen.get_screen() == Screen::TextInput {
                    if let Some(input) = kb.as_mut() {
                        if input.release(event.key) {
                            kb_dirty = true;
                        }
                    }
                }
                // The passphrase is shown for as long as OK is down and no longer:
                // it is on screen in plain text, and a key that had to be pressed
                // twice to hide it again would be a way to leave it there.
                if screen.get_screen() == Screen::Wifi && event.key == FlipperKey::Ok {
                    if let wifi::Modal::Details(d) = &mut wifi_modal {
                        if d.reveal {
                            d.reveal = false;
                            wifi_dirty = true;
                        }
                    }
                }
                continue;
            }
            // With the deck open, nothing underneath sees a press.
            //
            // The switcher acts on releases, so a press went straight past it to
            // whatever it was drawn over: Back closed the deck on its release and
            // popped a menu level on its press, landing a level above where the
            // user had been. Everything the deck does with a key it does on the way
            // up, so a press has nowhere else to go.
            if switcher.is_some() {
                continue;
            }

            key_at = Some(Instant::now());
            // Report which on-screen slot a soft key sits under, so the log
            // proves the labels line up with the hardware instead of us
            // assuming it.
            let slot = FlipperKey::SOFT_ROW.iter().position(|k| *k == event.key);
            let menu_labels = demo::menu_labels(
                demo::rows(stack.last().unwrap().0).get(selected as usize).copied(),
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
                screen.get_screen(),
                if switcher.is_some() { "open" } else { "closed" },
                stack.len()
            );

            // A labelled soft key must do something, or the label is a lie.
            let on_menu_now = screen.get_screen() == Screen::Menu;
            let labels: &[&str; 5] = if on_menu_now { &menu_labels } else { &demo::IDLE_LABELS };
            let labelled_soft = slot.is_some_and(|i| !labels[i].is_empty());

            // Tab belongs to the system, not to whatever is in front. It is
            // handled before the focused app is offered the key, which is what
            // lets a second app be brought forward at all. With nothing running
            // there is nothing to switch between, so it does nothing.
            // Say why nothing happened: an empty stack is a state the user cannot
            // see, and a key that silently does nothing is the hardest kind of
            // thing to report.
            if event.key == FlipperKey::AppSwitch && switcher.is_none() && recents.is_empty() {
                eprintln!("switcher       nothing running to switch to");
            }
            if event.key == FlipperKey::AppSwitch && switcher.is_none() && !recents.is_empty() {
                // A question stays asked. Switching away hides it, dismissing the
                // switcher brings it back, and it is still waiting for the same
                // answer: an install that needed approving is not something to lose
                // because the user looked at something else first.
                let inside_app = matches!(screen.get_screen(), Screen::AppLog);
                // What the user is looking at is the top card when it is a focused
                // app or one of our tracked screens, and either way that is what
                // the panel is showing right now.
                let front = front_card(pending_front!(), open_screen(screen.get_screen(), &stack));
                // Something of ours in front means the focus starts one below it,
                // which is what makes Tab twice a switch to the previous app. An
                // app waiting on a question counts: it is what the user is looking
                // at.
                let on_top = front.is_some() || inside_app;
                // And it is the most recent thing by definition. Without this the
                // stack keeps whatever order it had, so a card that was in front
                // without being launched sat in the second slot: the very slot the
                // focus starts on, which made every switch land back on it.
                if let Some(name) = front.as_deref() {
                    let kind = recents.kind(name).unwrap_or(flipper_ui::switcher::Kind::App);
                    recents.open(name, kind);
                }
                stash_front(&mut recents, front, &frame);
                // Where dismissing the deck lands: the last screen of ours the user
                // was on, which is never an app and never the deck itself. Recording
                // the screen as it stands sent Back into the app the deck had been
                // opened over, which is the one thing Back from the deck must not do:
                // it is the way out, and the app stays running either way.
                before_switcher = match screen.get_screen() {
                    Screen::AppLog | Screen::Switcher => launched_from,
                    other => other,
                };
                eprintln!("switcher       opened over {:?}", before_switcher);
                swallow_release = Some(FlipperKey::AppSwitch);
                switcher = Some(flipper_ui::switcher::Switcher::open(&recents, on_top));
                switch_dirty = true;
                press.cancel();
                screen.set_screen(Screen::Switcher);
                continue;
            }

            // Esc goes home from any of our screens, at any depth, where Back goes one
            // step. It drops at once what Back would drop on the way out of each. A
            // dialog answers Esc with its own button, and nothing still running is
            // left: a profile update, a dependency check, a boot menu action or a boot
            // under way. Acted on at once:
            // the slot carries no label, so there is no press to show first.
            if event.key == FlipperKey::Escape
                && dialog.is_none()
                && matches!(
                    screen.get_screen(),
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
                && !matches!(&live, Some(detail::Live::Profile(p)) if p.busy())
                && !matches!(deps.as_ref().filter(|_| !deps_detached), Some(Deps::Checking(..)))
                && (screen.get_screen() != Screen::Boot
                    || boot.as_ref().is_some_and(|m| m.can_leave()))
            {
                go_home!();
                eprintln!("screen         idle (esc)");
                continue;
            }

            // The dependency flow owns the keys while it is on screen. Its dialog
            // goes through the normal dialog path below; the log does not, because
            // it scrolls.
            if let Some(stage) = deps.as_ref().filter(|_| !deps_detached) {
                match stage {
                    Deps::Checking(..) => continue,
                    Deps::Installing(..) => {
                        // Scroll, or leave. What must not happen is cancelling: an apt run
                        // stopped halfway leaves packages half configured. Leaving is not
                        // cancelling -- the install has its own thread and keeps sending
                        // lines into deps_log -- and a slow install cannot hold the panel
                        // for its whole length. Back is labelled on this screen, so it has
                        // to do something.
                        match event.key {
                            FlipperKey::Down => deps_offset += 1,
                            FlipperKey::Up => {
                                deps_offset = (deps_offset - 1).max(0);
                                deps_follow = false;
                            }
                            FlipperKey::Escape | FlipperKey::Back => {
                                // The card is what leads back here, so it gets the log as
                                // it looked when it was put aside. Without this the tile
                                // carries whatever it was last given -- nothing at all for
                                // an install started from the row, since the app has no
                                // output to draw one from yet.
                                stash_front(
                                    &mut recents,
                                    pending_app!().map(str::to_string),
                                    &frame,
                                );
                                deps_detached = true;
                                screen.set_screen(launched_from);
                                eprintln!("app            left the install log; it keeps going");
                            }
                            _ => {}
                        }
                        continue;
                    }
                    Deps::Done(idx, result) => {
                        let idx = *idx;
                        let ok = result.is_ok();
                        match event.key {
                            FlipperKey::Down => deps_offset += 1,
                            FlipperKey::Up => deps_offset = (deps_offset - 1).max(0),
                            // A failed install, started again from here under the same
                            // word the dialog used. Without it the way back is out to the
                            // list and in again, answering a question already answered.
                            FlipperKey::Run if !ok => {
                                match (apps.get(idx as usize).cloned(), deps_missing.clone()) {
                                    (Some(entry), Some(m)) => {
                                        eprintln!(
                                            "app            installing for {} again",
                                            entry.name
                                        );
                                        start_install!(idx, m);
                                    }
                                    // Nothing kept to repeat, so ask from the top rather
                                    // than guess at what was needed.
                                    _ => {
                                        deps = None;
                                        screen.set_screen(launched_from);
                                    }
                                }
                            }
                            FlipperKey::Escape | FlipperKey::Back => {
                                deps = None;
                                // Leaving without starting it: the card goes with
                                // the question. A card is something the user has
                                // running or a question they still owe an answer
                                // to, and this is neither.
                                if !ok {
                                    if let Some(entry) = apps.get(idx as usize) {
                                        recents.close(&entry.name);
                                    }
                                }
                                screen.set_screen(launched_from);
                            }
                            // A successful install runs the app it was for.
                            FlipperKey::Ok | FlipperKey::Run if ok => {
                                deps = None;
                                if let Some(entry) = apps.get(idx as usize) {
                                    {
                                        let _ = entry;
                                        // Back comes back to where begin_app! said it
                                        // was started, not to this log.
                                        if matches!(
                                            launched_from,
                                            Screen::Manager | Screen::ManagerInfo
                                        ) {
                                            mgr_dirty = true;
                                        }
                                        #[cfg(feature = "wayland")]
                                        {
                                            let args = take_args(&mut launch_args, &entry.name);
                                            wl_front = start_hosted(
                                                entry,
                                                &apps,
                                                &mut host,
                                                &mut wl_apps,
                                                &args,
                                            );
                                            wl_since = Instant::now();
                                            wl_drawn = false;
                                            wl_fresh = true;
                                            // Anything pressed before the app existed
                                            // was not aimed at it. Back and AppSwitch
                                            // put the front app away, so a press left
                                            // in the queue sent the app that had just
                                            // started straight to the background,
                                            // which read as "it shows nothing until I
                                            // switch to it and back".
                                            drop_pending = true;
                                            if wl_front.is_some() {
                                                recents.open(
                                                    &entry.name,
                                                    flipper_ui::switcher::Kind::App,
                                                );
                                            }
                                        }
                                        continue;
                                    }
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }
                    Deps::Asking(..) => {}
                }
            }

            // A dialog owns every key while it is open, exactly as the
            // prototype's modal does: `handleInput` returns before the scene sees
            // anything. Both buttons flash for 30ms before acting.
            if dialog.is_some() {
                match event.key {
                    // Not with no button to say so: that is a download showing its
                    // progress, and it is still running.
                    FlipperKey::Escape | FlipperKey::Back
                        if !dialog.as_ref().unwrap().left.is_empty()
                            || matches!(dialog.as_ref().unwrap().act, DialogAct::Notice(_)) =>
                    {
                        press.button(FlipperKey::Escape, 0, Instant::now() + flash);
                    }
                    FlipperKey::Ok | FlipperKey::Run
                        if !dialog.as_ref().unwrap().right.is_empty() =>
                    {
                        press.button(FlipperKey::Run, 4, Instant::now() + flash);
                    }
                    // A dialog with one button is telling you something rather than
                    // asking, and Ok is the key a person reaches for to say they
                    // have read it. It acts on the only button there is.
                    //
                    // A dialog with no buttons at all is not one of those: a
                    // download reports its progress in this frame, and Ok there
                    // would dismiss the transfer's own display while it ran.
                    FlipperKey::Ok
                        if dialog.as_ref().unwrap().right.is_empty()
                            && !dialog.as_ref().unwrap().left.is_empty() =>
                    {
                        press.button(FlipperKey::Escape, 0, Instant::now() + flash);
                    }
                    _ => {}
                }
                continue;
            }

            // A detail screen owns its keys: up and down scroll, esc returns to
            // the menu that opened it, and Update's run key starts the update.
            if let Some(detail::Live::Ethernet(w)) = live.as_ref() {
                let ifaces = w.get();
                let count = ifaces.len() as i32;
                // The dump owns every key while it is open, and scrolls a row at a
                // time rather than a pixel: landing between rows would clip the
                // text at both ends of the viewport.
                if eth_open {
                    let step = flipper_ui::theme::metric::ETH_MODAL_LINE_H as f32;
                    let max = (eth_content_h
                        - (flipper_ui::theme::metric::ETH_MODAL_H
                            - 2 * flipper_ui::theme::metric::ETH_MODAL_PAD_Y)
                            as f32)
                        .max(0.0);
                    match event.key {
                        FlipperKey::Down => {
                            eth_scroll = (eth_scroll + step).min(max);
                            detail_dirty = true;
                        }
                        FlipperKey::Up => {
                            eth_scroll = (eth_scroll - step).max(0.0);
                            detail_dirty = true;
                        }
                        FlipperKey::Escape | FlipperKey::Back => {
                            eth_open = false;
                            eth_scroll = 0.0;
                            detail_dirty = true;
                        }
                        _ => {}
                    }
                    continue;
                }
                match event.key {
                    FlipperKey::Down if count > 0 => {
                        eth_selected = (eth_selected + 1).rem_euclid(count);
                        detail_dirty = true;
                    }
                    FlipperKey::Up if count > 0 => {
                        eth_selected = (eth_selected - 1).rem_euclid(count);
                        detail_dirty = true;
                    }
                    // Only a connected card opens: a disconnected one has nothing
                    // to show, which is also why its chevron is suppressed.
                    FlipperKey::Ok | FlipperKey::Run => {
                        if ifaces.get(eth_selected as usize).is_some_and(|i| i.connected) {
                            eth_open = true;
                            eth_scroll = 0.0;
                            detail_dirty = true;
                        }
                    }
                    FlipperKey::Escape | FlipperKey::Back => {
                        press.soft(FlipperKey::Escape, 0, Instant::now() + flash);
                    }
                    _ => {}
                }
                continue;
            }

            // The Wi-Fi page owns its keys, and a modal over it owns them first:
            // the prototype's handleInput hands everything to the modal and returns
            // before the page sees any of it.
            //
            // Opening a modal is immediate rather than flashed. These rows have no
            // pressed state to show -- the page draws no fill under them -- so there
            // would be nothing for a deferral to make visible. A modal's own rows do
            // invert, and those go through the flash.
            if screen.get_screen() == Screen::Wifi {
                let page = wifi::page_rows(&net_now);
                let dir = match event.key {
                    FlipperKey::Down => 1,
                    FlipperKey::Up => -1,
                    _ => 0,
                };
                let leaving = matches!(event.key, FlipperKey::Escape | FlipperKey::Back);
                // Assigned after the match rather than inside it: the arms hold a
                // borrow of the modal they would be replacing.
                let mut next: Option<wifi::Modal> = None;
                match &mut wifi_modal {
                    wifi::Modal::None => {
                        let act = page.get(wifi_selected as usize).map(|r| r.act);
                        let radio = act == Some(wifi::Act::Radio);
                        match event.key {
                            FlipperKey::Down | FlipperKey::Up => {
                                let reachable: Vec<bool> =
                                    page.iter().map(|r| r.act != wifi::Act::Divider).collect();
                                let at = wifi::next_selectable(&reachable, wifi_selected, dir);
                                if at >= 0 {
                                    wifi_selected = at;
                                }
                                wifi_dirty = true;
                            }
                            // Left, right and ok all flip the radio: wifi.js wires
                            // onToggle to all three. Only the chevron flashes -
                            // nothing is opening, so the selector must not fill.
                            FlipperKey::Left | FlipperKey::Right if radio => {
                                net.set_wifi_enabled(!net_now.wifi_enabled);
                                arrow = Some((
                                    if event.key == FlipperKey::Left { 1 } else { 2 },
                                    Instant::now()
                                        + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                                ));
                                wifi_dirty = true;
                            }
                            FlipperKey::Ok | FlipperKey::Run if radio => {
                                net.set_wifi_enabled(!net_now.wifi_enabled);
                                wifi_dirty = true;
                            }
                            FlipperKey::Ok | FlipperKey::Run => {
                                next = match act {
                                    Some(wifi::Act::Connected) => Some(wifi::Modal::Details(
                                        wifi::Detail::open(&net_now.ssid, &net_now.ssid, true),
                                    )),
                                    Some(wifi::Act::Visible) => {
                                        Some(wifi::Modal::Visible(wifi::List::default()))
                                    }
                                    Some(wifi::Act::Saved) => {
                                        Some(wifi::Modal::Saved(wifi::List::default()))
                                    }
                                    // wifi.js has no flow behind the hidden-network
                                    // row either. Say so, as the menu does for its
                                    // unported rows: a row that swallows the key
                                    // looks like a bug.
                                    Some(wifi::Act::Hidden) => {
                                        let row = &page[wifi_selected as usize];
                                        dialog = Some(Dialog {
                                            lines: vec![
                                                row.text.clone().into(),
                                                "Not implemented".into(),
                                            ],
                                            left: "",
                                            right: "",
                                            // The Wi-Fi row's icon.
                                            act: DialogAct::Notice(12),
                                        });
                                        None
                                    }
                                    _ => None,
                                };
                                wifi_dirty = true;
                            }
                            _ if leaving => {
                                // Leaving gives up what the page was waiting on as
                                // well as what it was polling. The command itself
                                // carries on -- nmcli is not ours to stop -- but a
                                // result nobody is looking at must not sit here
                                // blocking the next one.
                                wifi_live = None;
                                wifi_op = None;
                                wifi_toast = None;
                                menu_again!();
                            }
                            _ => {}
                        }
                    }
                    wifi::Modal::Visible(list) => {
                        let scan = wifi_live.as_ref().map(|l| l.scan.get()).unwrap_or_default();
                        let count = scan.networks.len() as i32;
                        let layout = wifi::visible_layout(scan.ready, count);
                        match event.key {
                            FlipperKey::Down | FlipperKey::Up if count > 0 => {
                                list.selected = (list.selected + dir).rem_euclid(count);
                                list.scroll = wifi::keep_row_visible(
                                    list.selected,
                                    list.scroll,
                                    layout.visible,
                                    count,
                                );
                                wifi_dirty = true;
                            }
                            // One join at a time: a spinner is already up because
                            // nmcli is busy with the last one.
                            FlipperKey::Ok | FlipperKey::Run if count > 0 && wifi_op.is_none() => {
                                press.row(FlipperKey::Ok, Instant::now() + flash);
                                wifi_dirty = true;
                            }
                            _ if leaving => {
                                next = Some(wifi::Modal::None);
                                wifi_toast = None;
                                wifi_dirty = true;
                            }
                            _ => {}
                        }
                    }
                    wifi::Modal::Saved(list) => {
                        let saved = wifi_live.as_ref().and_then(|l| l.saved.get());
                        let names = wifi::saved_names(saved.as_deref().unwrap_or(&[]));
                        let count = names.len() as i32;
                        let layout = wifi::saved_layout(&names);
                        match event.key {
                            FlipperKey::Down | FlipperKey::Up if count > 0 => {
                                list.selected = (list.selected + dir).rem_euclid(count);
                                list.scroll = wifi::ensure_visible(
                                    list.selected * flipper_ui::theme::metric::WIFI_ROW_PITCH,
                                    flipper_ui::theme::metric::WIFI_ROW_H,
                                    layout.inner_h,
                                    wifi::saved_content_h(count),
                                    list.scroll,
                                );
                                wifi_dirty = true;
                            }
                            FlipperKey::Ok | FlipperKey::Run if count > 0 => {
                                press.row(FlipperKey::Ok, Instant::now() + flash);
                                wifi_dirty = true;
                            }
                            _ if leaving => {
                                next = Some(wifi::Modal::None);
                                wifi_dirty = true;
                            }
                            _ => {}
                        }
                    }
                    wifi::Modal::Details(d) => {
                        let view = d.view();
                        let layout = wifi::detail_layout(view.content_h);
                        let act = view
                            .rows
                            .get(d.selected as usize)
                            .map(|r| r.act)
                            .unwrap_or(wifi::DetailAct::None);
                        match event.key {
                            FlipperKey::Down | FlipperKey::Up => {
                                let reachable = wifi::selectable(&view.rows);
                                let at = wifi::next_selectable(&reachable, d.selected, dir);
                                if at >= 0 {
                                    d.selected = at;
                                    let row = &view.rows[at as usize];
                                    d.scroll = wifi::ensure_visible(
                                        row.y as i32,
                                        row.h as i32,
                                        layout.inner_h,
                                        view.content_h,
                                        d.scroll,
                                    );
                                }
                                wifi_dirty = true;
                            }
                            FlipperKey::Left | FlipperKey::Right
                                if act == wifi::DetailAct::AutoJoin =>
                            {
                                d.set_autoconnect();
                                wifi_dirty = true;
                            }
                            FlipperKey::Ok | FlipperKey::Run => match act {
                                // Held, not pressed: the reveal lasts as long as the
                                // key is down, and since there is nothing for a
                                // press to do the row does not flash either.
                                wifi::DetailAct::Password => {
                                    d.reveal = true;
                                    wifi_dirty = true;
                                }
                                wifi::DetailAct::None => {}
                                _ if wifi_op.is_none() => {
                                    press.row(FlipperKey::Ok, Instant::now() + flash);
                                    wifi_dirty = true;
                                }
                                _ => {}
                            },
                            _ if leaving => {
                                next = Some(wifi::Modal::None);
                                wifi_dirty = true;
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(modal) = next {
                    wifi_modal = modal;
                }
                continue;
            }

            // Back closes the dolphin's bubble on Basic.
            if screen.get_screen() == Screen::Idle
                && matches!(event.key, FlipperKey::Back | FlipperKey::Escape)
                && screen.get_idle_mascot()
            {
                let now = started.elapsed();
                if talk.close(now.as_millis() as u64, now.as_nanos() as u64 / 1000) {
                    screen.set_idle_talk(false);
                    screen.set_idle_mouth(false);
                    window.request_redraw();
                    continue;
                }
            }

            // The idle screen's interface cards, which can outnumber the room for
            // them: a machine with several ports, a gadget and a VPN has more than
            // fits, so the keys move the window. How many fit comes from the screen,
            // which is where the geometry lives. Only the classic screen has them.
            if screen.get_screen() == Screen::Idle
                && screen.get_idle_classic()
                && matches!(event.key, FlipperKey::Up | FlipperKey::Down)
            {
                let lines = flipper_ui::idle::idle_lines(&idle.links);
                let last = flipper_ui::idle::idle_scroll_max(&lines, screen.get_links_h() as i32);
                link_scroll = match event.key {
                    FlipperKey::Down => (link_scroll + 1).min(last),
                    _ => link_scroll.saturating_sub(1),
                };
                screen.set_link_offset(lines.get(link_scroll).map_or(0.0, |l| l.y as f32));
                window.request_redraw();
                continue;
            }

            // The 5G Modem app's main page: a cursor over its four items, Ok to open
            // or throw the one it is on, and its own soft keys. Its pages are rows on
            // the detail screen and take the keys below like any other.
            if let Some(detail::Live::Modem(m)) = live.as_mut().filter(|l| l.modem_main().is_some())
            {
                let count = m.items().len();
                let buttons = m.buttons();
                match event.key {
                    FlipperKey::Down if count > 0 => {
                        m.selected = (m.selected + 1) % count;
                        detail_dirty = true;
                    }
                    FlipperKey::Up if count > 0 => {
                        m.selected = (m.selected + count - 1) % count;
                        detail_dirty = true;
                    }
                    FlipperKey::Ok if count > 0 => {
                        press.row(FlipperKey::Ok, Instant::now() + flash)
                    }
                    FlipperKey::Escape | FlipperKey::Back => {
                        press.soft(FlipperKey::Escape, 0, Instant::now() + flash)
                    }
                    FlipperKey::View if !buttons[1].is_empty() => {
                        press.soft(FlipperKey::View, 1, Instant::now() + flash)
                    }
                    FlipperKey::Edit if !buttons[3].is_empty() => {
                        press.soft(FlipperKey::Edit, 3, Instant::now() + flash)
                    }
                    _ => {}
                }
                continue;
            }

            // Five PTT taps on Reinstall add the build server's dev builds.
            if let Some(detail::Live::Update(u)) = live.as_mut().filter(|_| !detail_qr) {
                if event.key != FlipperKey::Ptt {
                    u.reset_taps();
                } else if event.down && applying == detail::Applying::No && u.ptt(Instant::now()) {
                    eprintln!("action         reinstall unlocked for build server builds");
                    detail_dirty = true;
                }
            }
            if let Some(open) = live.as_ref() {
                // The code covers the page, so only the key that closes it does
                // anything while it is up.
                if detail_qr {
                    if matches!(event.key, FlipperKey::Escape | FlipperKey::Back) {
                        press.soft(FlipperKey::Escape, 0, Instant::now() + flash);
                    }
                    continue;
                }
                let total = open.rows(&applying).len() as i32;
                let max = (total - flipper_ui::theme::count::DETAIL_VISIBLE_ROWS).max(0);
                if let detail::Live::Profile(p) = open {
                    if event.key != FlipperKey::Ptt {
                        p.reset_taps();
                    } else if event.down && p.ptt(Instant::now()) {
                        eprintln!("action         profile update unlocked for --force");
                        detail_dirty = true;
                    }
                }
                match event.key {
                    FlipperKey::Down => {
                        detail_offset = (detail_offset + 1).min(max);
                        detail_dirty = true;
                    }
                    FlipperKey::Up => {
                        detail_offset = (detail_offset - 1).max(0);
                        detail_dirty = true;
                    }
                    // A page's action row, while it is on screen: the SIM switch.
                    FlipperKey::Ok
                        if open.selected_row() >= 0 && detail_offset <= open.selected_row() =>
                    {
                        press.row(FlipperKey::Ok, Instant::now() + flash);
                    }
                    FlipperKey::Run | FlipperKey::Ok
                        if !open.buttons(&applying, detail_offset)[4].is_empty() =>
                    {
                        press.soft(FlipperKey::Run, 4, Instant::now() + flash);
                    }
                    FlipperKey::Escape | FlipperKey::Back => {
                        press.soft(FlipperKey::Escape, 0, Instant::now() + flash);
                    }
                    // An adjustable row, acted on here rather than after a flash:
                    // nothing is being opened, so the chevron blinks and the value
                    // moves at once, as the Wi-Fi page's toggle does. A detail
                    // screen has no cursor, so these reach the one row that takes
                    // them wherever they are pressed.
                    FlipperKey::View if !open.buttons(&applying, detail_offset)[1].is_empty() => {
                        press.soft(FlipperKey::View, 1, Instant::now() + flash);
                    }
                    FlipperKey::Edit if !open.buttons(&applying, detail_offset)[3].is_empty() => {
                        press.soft(FlipperKey::Edit, 3, Instant::now() + flash);
                    }
                    FlipperKey::Left | FlipperKey::Right => {
                        let forward = event.key == FlipperKey::Right;
                        if live.as_mut().is_some_and(|l| l.step_version(forward)) {
                            arrow = Some((
                                if forward { 2 } else { 1 },
                                Instant::now()
                                    + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                            ));
                            detail_dirty = true;
                        }
                    }
                    _ => {}
                }
                continue;
            }

            // The app manager: two tabs on the soft keys, a list to walk, and the
            // D-pad's Back to leave.
            if screen.get_screen() == Screen::Manager {
                // A notice is a row but not a choice, so the Install tab counts only
                // what is actually on offer.
                let count = if mgr_install {
                    if mgr_pickable {
                        mgr_offers.len() as i32
                    } else {
                        0
                    }
                } else {
                    apps.len() as i32
                };
                match event.key {
                    FlipperKey::Down if count > 0 => {
                        mgr_selected = (mgr_selected + 1).rem_euclid(count);
                    }
                    FlipperKey::Up if count > 0 => {
                        mgr_selected = (mgr_selected - 1).rem_euclid(count);
                    }
                    // A tab acts at once and flashes its own key: nothing is being
                    // opened, so there is no flash to wait out. Only from View:
                    // the Install tab has no button on this slot.
                    FlipperKey::Edit if !mgr_install => {
                        mgr_install = true;
                        mgr_selected = 0;
                        mgr_scroll = 0;
                        // Opening the tab is what asks the server, and opening it
                        // again asks again: the catalogue is a file on a server and a
                        // copy of it held from an earlier visit can name a download
                        // that has since moved. A thread already running is left alone
                        // rather than joined by a second one.
                        if !matches!(shop, Shop::Opening(_)) {
                            let (tx, rx) = std::sync::mpsc::channel();
                            std::thread::spawn(move || {
                                let _ = tx.send(flipper_ui::catalogue::fetch_index());
                            });
                            shop = Shop::Opening(rx);
                            mgr_offers = offer_notice("Looking for apps");
                            mgr_pickable = false;
                        }
                        press.only(3, Instant::now() + flash);
                    }
                    // The last slot acts on the selected row, and the bar names what
                    // that is: Install asks about fetching it, View opens what is
                    // known about it. Either way it is what Ok does, reached by the
                    // key the button sits over.
                    FlipperKey::Run if count > 0 => {
                        press.soft(FlipperKey::Run, 4, Instant::now() + flash);
                    }
                    FlipperKey::Ok if count > 0 => {
                        press.row(FlipperKey::Ok, Instant::now() + flash);
                    }
                    // Back out of Install to the list it was reached from, and out
                    // of View to the menu. Without the first step the Install tab
                    // would be somewhere you can only leave by leaving the manager.
                    FlipperKey::Back if mgr_install => {
                        mgr_install = false;
                        mgr_selected = 0;
                        mgr_scroll = 0;
                        press.only(0, Instant::now() + flash);
                    }
                    FlipperKey::Back => {
                        menu_again!();
                        eprintln!("screen         menu");
                    }
                    _ => {}
                }
                if screen.get_screen() == Screen::Manager {
                    // Recounted: a tab key has just changed which list this is.
                    let count = match (mgr_install, mgr_pickable) {
                        (true, true) => mgr_offers.len() as i32,
                        (true, false) => 0,
                        (false, _) => apps.len() as i32,
                    };
                    let visible = flipper_ui::theme::count::LIST_VISIBLE_ROWS;
                    mgr_selected = mgr_selected.min((count - 1).max(0));
                    mgr_scroll = mgr_scroll.clamp(
                        (mgr_selected - visible + 1).max(0),
                        mgr_selected.min((count - visible).max(0)),
                    );
                    apply_manager(
                        &screen,
                        &apps,
                        &mgr_offers,
                        mgr_pickable,
                        mgr_install,
                        mgr_selected,
                        mgr_scroll,
                    );
                }
                continue;
            }

            // The manager's info page: Back leaves it, and the run key asks to remove
            // the app, where the image did not put it there.
            if screen.get_screen() == Screen::ManagerInfo {
                let removable = mgr_info.and_then(|i| apps.get(i)).is_some_and(|a| !a.shipped());
                match event.key {
                    FlipperKey::Back | FlipperKey::Escape => {
                        press.soft(FlipperKey::Escape, 0, Instant::now() + flash);
                    }
                    // Starting the app is the info page's business now: the list
                    // screen's slots are spoken for by the two tabs.
                    FlipperKey::Edit => {
                        press.soft(FlipperKey::Edit, 3, Instant::now() + flash);
                    }
                    FlipperKey::Run if removable => {
                        press.soft(FlipperKey::Run, 4, Instant::now() + flash);
                    }
                    _ => {}
                }
                continue;
            }

            // The app list, which is a browse: folders are entered and apps are
            // started.
            if screen.get_screen() == Screen::Apps {
                let rows = app_rows(&apps, &app_path);
                let count = rows.len() as i32;
                match event.key {
                    FlipperKey::Down if count > 0 => {
                        app_selected = (app_selected + 1).rem_euclid(count);
                    }
                    FlipperKey::Up if count > 0 => {
                        app_selected = (app_selected - 1).rem_euclid(count);
                    }
                    // Flash the row first and act when the flash ends, which is
                    // what a menu row does. Without it the only feedback was the
                    // screen changing, so an app that opens a dialog instead
                    // looked like it had ignored the key.
                    FlipperKey::Ok | FlipperKey::Run if count > 0 => {
                        press.row(FlipperKey::Ok, Instant::now() + flash);
                    }
                    // Out of a folder first, and out of the list only from the top:
                    // Back is one step up whatever it is standing in.
                    FlipperKey::Back | FlipperKey::Escape => {
                        if app_path.pop().is_some() {
                            app_selected = 0;
                            app_scroll = 0;
                        } else {
                            screen.set_screen(Screen::Menu);
                        }
                    }
                    _ => {}
                }
                let rows = app_rows(&apps, &app_path);
                let visible = flipper_ui::theme::count::LIST_VISIBLE_ROWS;
                app_selected = app_selected.min((rows.len() as i32 - 1).max(0));
                app_scroll = app_scroll.clamp(
                    (app_selected - visible + 1).max(0),
                    app_selected.min((rows.len() as i32 - visible).max(0)),
                );
                apply_app_list(
                    &screen,
                    &app_labels(&apps, &rows, &app_path),
                    app_selected,
                    &EMPTY_BUTTONS,
                    app_scroll,
                    &app_path,
                );
                continue;
            }

            if screen.get_screen() == Screen::TextInput {
                if let Some(input) = kb.as_mut() {
                    // The two labelled keys invert their own button. The action is
                    // not deferred: this screen answers every key itself, so there
                    // is nothing for the flash to hand back.
                    match event.key {
                        FlipperKey::Escape => press.only(0, Instant::now() + flash),
                        FlipperKey::Run => press.only(4, Instant::now() + flash),
                        _ => {}
                    }
                    let warning = kb_warning!(input);
                    // A passphrase of a length WPA takes is sent even under the
                    // AP's last refusal, which typing clears: only the AP can say
                    // it is wrong.
                    let saveable = match &kb_for {
                        KbFor::Passphrase { .. } => {
                            wifi::passphrase_warning(&input.text).is_empty()
                        }
                        KbFor::Profile(_) => warning.is_empty(),
                        // Answered in a block of its own, before this one.
                        #[cfg(feature = "wayland")]
                        KbFor::App { .. } => true,
                    };
                    let typed = match input.key(event.key, saveable) {
                        Some(flipper_ui::keyboard::Exit::Save(text)) => Some(Some(text)),
                        Some(flipper_ui::keyboard::Exit::Cancel) => Some(None),
                        None => None,
                    };
                    if let KbFor::Passphrase { error, .. } = &mut kb_for {
                        if !error.is_empty() {
                            error.clear();
                            kb_dirty = true;
                        }
                    }
                    match (typed, &kb_for) {
                        (None, _) => kb_dirty = true,
                        // A profile's rename, committed or abandoned: the menu is
                        // told either way, since it is showing the name being
                        // edited while this is up.
                        (Some(text), KbFor::Profile(name)) => {
                            if let Some(menu) = boot.as_mut() {
                                menu.renamed(name, text.as_deref());
                                apply_boot(&screen, menu);
                            }
                            kb = None;
                            press.cancel();
                            screen.set_screen(Screen::Boot);
                        }
                        // A passphrase. Joining takes as long as it takes, so the
                        // page comes back with the spinner over its list rather
                        // than the keyboard sitting there under a wash.
                        (Some(text), KbFor::Passphrase { ssid, .. }) => {
                            if let Some(password) = text {
                                let ssid = ssid.clone();
                                let joining = ssid.clone();
                                wifi_op = Some((
                                    wifi::Op::JoinKeyed(ssid),
                                    wifi::spawn_op(move || {
                                        flipper_ui::wifi::connect(&joining, &password)
                                    }),
                                ));
                            }
                            kb = None;
                            press.cancel();
                            wifi_dirty = true;
                            screen.set_screen(Screen::Wifi);
                        }
                        #[cfg(feature = "wayland")]
                        (Some(_), KbFor::App { .. }) => {}
                    }
                }
                continue;
            }

            if screen.get_screen() == Screen::Boot {
                let Some(menu) = boot.as_mut() else { continue };
                let outcome = menu.key(event);
                // Push what the key changed. Only tick() did this before, which is
                // every landing but no key at all: the cursor moved, the popup
                // opened, and the panel went on showing the frame before it, which
                // reads exactly like a screen ignoring its buttons.
                if !matches!(outcome, flipper_ui::boot_menu::Outcome::Leave) {
                    apply_boot(&screen, menu);
                }
                match outcome {
                    flipper_ui::boot_menu::Outcome::Stay => {}
                    // Back out to the menu this was opened from. The selection there
                    // is left as it was: this screen never moved it, so restoring the
                    // stack's copy would put the cursor wherever the last drill-in
                    // happened to store.
                    flipper_ui::boot_menu::Outcome::Leave => {
                        close_boot!();
                        let menu = stack.last().unwrap().0;
                        demo::apply_menu(&screen, menu, &net_now);
                        screen.set_screen(Screen::Menu);
                    }
                    // A rename needs a name, and the keyboard is this program's.
                    flipper_ui::boot_menu::Outcome::Rename { name, label } => {
                        kb = Some(flipper_ui::keyboard::TextInput::new("Profile name", &label));
                        kb_for = KbFor::Profile(name);
                        kb_dirty = true;
                        screen.set_screen(Screen::TextInput);
                    }
                }
                continue;
            }

            let visible = demo::rows(stack.last().unwrap().0);
            let rows = visible.len() as i32;
            let Some(row) = visible.get(selected as usize).copied() else {
                continue;
            };
            let is_toggle = matches!(row.act, demo::Act::Airplane | demo::Act::DebugMode);
            let led = match row.act {
                demo::Act::Led(group) => Some(group),
                _ => None,
            };
            let anim = match row.act {
                demo::Act::Anim(p) => Some(p),
                _ => None,
            };

            match (on_menu_now, event.key) {
                // Back leaves the menu rather than the program: the menu is not
                // the root screen any more. Inside a submenu it pops one level,
                // which is what SubMenuScene returns 'pop' for.
                //
                // No panel key quits. This runs as a service, so a button that
                // kills the UI is a footgun: `esc` used to exit, which meant one
                // press of the leftmost soft key took the whole screen down.
                // systemctl stop, or --frames, ends it instead.
                (true, FlipperKey::Back) | (true, FlipperKey::Escape) => {
                    if stack.len() > 1 {
                        stack.pop();
                        let (menu, sel, scr) = *stack.last().unwrap();
                        selected = sel;
                        scroll = scr;
                        demo::apply_menu(&screen, menu, &net_now);
                        eprintln!(
                            "menu           back to {}",
                            if menu.title.is_empty() { "main" } else { menu.title }
                        );
                    } else {
                        screen.set_screen(Screen::Idle);
                        eprintln!("screen         idle");
                    }
                }
                (true, FlipperKey::Down) => selected = (selected + 1).rem_euclid(rows),
                (true, FlipperKey::Up) => selected = (selected - 1).rem_euclid(rows),
                // Left and right adjust a toggle row and are ignored elsewhere.
                // The chevron flashes rather than the whole row: nothing is being
                // opened, so the selector must not fill.
                (true, FlipperKey::Left) | (true, FlipperKey::Right) if is_toggle => {
                    toggle!(row);
                    arrow = Some((
                        if event.key == FlipperKey::Left { 1 } else { 2 },
                        Instant::now() + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                    ));
                }
                // An LED group steps through leds::STEPS. The chevron flashes only when the
                // value moved: at an end that chevron is not drawn.
                (true, FlipperKey::Left) | (true, FlipperKey::Right) if led.is_some() => {
                    let group = led.unwrap();
                    let up = event.key == FlipperKey::Right;
                    if let Some(now) = flipper_ui::leds::read(group) {
                        let next = flipper_ui::leds::step(now, up);
                        if next != now {
                            flipper_ui::leds::set(group, next);
                            arrow = Some((
                                if up { 2 } else { 1 },
                                Instant::now()
                                    + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                            ));
                            demo::apply_menu(&screen, stack.last().unwrap().0, &net_now);
                        }
                    }
                }
                (true, FlipperKey::Ok) | (true, FlipperKey::Run) if led.is_some() => {}
                (true, FlipperKey::Left) | (true, FlipperKey::Right) if anim.is_some() => {
                    let up = event.key == FlipperKey::Right;
                    if flipper_ui::net_leds::step(anim.unwrap(), up) {
                        arrow = Some((
                            if up { 2 } else { 1 },
                            Instant::now() + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                        ));
                        demo::apply_menu(&screen, stack.last().unwrap().0, &net_now);
                    }
                }
                (true, FlipperKey::Ok) if anim.is_some() => {}
                (true, FlipperKey::Run) if anim.is_some() => {
                    press.soft(FlipperKey::Run, 4, Instant::now() + flash)
                }
                // A toggle flips on ok too, with no press flash and no scene
                // change, matching the onToggle branch in submenu.js.
                (true, FlipperKey::Ok) | (true, FlipperKey::Run) if is_toggle => toggle!(row),
                (true, FlipperKey::Ok) | (true, FlipperKey::Run) => {
                    // The 30ms flash comes first and the row acts when it ends,
                    // so the inverted row is always drawn at least once.
                    press.row(FlipperKey::Ok, Instant::now() + flash);
                }
                (_, FlipperKey::Ok) => press.row(FlipperKey::Ok, Instant::now() + flash),
                // A labelled soft key inverts first and acts when the flash ends.
                _ if labelled_soft => match slot {
                    Some(i) => press.soft(event.key, i, Instant::now() + flash),
                    None => press.row(event.key, Instant::now() + flash),
                },
                _ => {}
            }
        }

        if let Some((pressed_key, pressed_slot)) = press.expired(Instant::now()) {
            let slot = pressed_slot;
            // The flash has been seen; now do what the button says.
            {
                let key = pressed_key;
                // A dialog's own buttons, resolved before anything else since it
                // was holding every key. Only while it is actually on screen: with
                // an app or the switcher in front it is covered, not asked, and a
                // soft key pressed over there is not an answer to it.
                let covered = switcher.is_some();
                if let Some((choice, port)) = usb_ask.take() {
                    usb_dirty = true;
                    // The app underneath, if any, takes the panel back with its
                    // current frame rather than waiting for its next one.
                    #[cfg(feature = "wayland")]
                    {
                        wl_fresh = true;
                    }
                    if slot == Some(4) {
                        if let Some(pick) = flipper_ui::usb_power::pick(&port, choice.selected) {
                            eprintln!("usb power      {pick:?}");
                            let (tx, rx) = std::sync::mpsc::channel();
                            let charging = charging.handle();
                            std::thread::spawn(move || {
                                // Past two PD requests, each of which may take 10s.
                                let applied = if charging.pause(Duration::from_secs(25)) {
                                    flipper_ui::usb_pd::apply(&port, &pick)
                                } else {
                                    Err("the charging policy did not hand the port back".into())
                                };
                                charging.resume();
                                let _ = tx.send(applied);
                            });
                            usb_applying = Some(rx);
                        }
                    }
                } else if let Some(d) = dialog.take().filter(|_| !covered) {
                    if d.act == DialogAct::InstallDeps {
                        match (slot, deps.take()) {
                            // Install: run it, streaming output to the log.
                            (Some(4), Some(Deps::Asking(idx, m))) => start_install!(idx, m),
                            // Cancel, or a dialog with nothing behind it. The app
                            // never started, so its card goes: a card that leads
                            // back to a question nobody is asking any more is a
                            // dead end.
                            (_, stage) => {
                                if let Some(idx) = stage.as_ref().map(|s| match s {
                                    Deps::Checking(i, _)
                                    | Deps::Asking(i, _)
                                    | Deps::Installing(i, ..)
                                    | Deps::Done(i, _) => *i,
                                }) {
                                    if let Some(entry) = apps.get(idx as usize) {
                                        recents.close(&entry.name);
                                    }
                                }
                                screen.set_screen(launched_from);
                            }
                        }
                    } else if d.act == DialogAct::ForceUpdate {
                        if let Some(detail::Live::Profile(p)) =
                            live.as_ref().filter(|_| slot == Some(4))
                        {
                            if p.start_update() {
                                eprintln!("action         forced profile update starting");
                                detail_dirty = true;
                            }
                        }
                    } else if d.act == DialogAct::SimSwitch {
                        // The selector first, then the restart that makes the modem
                        // read the card: it does not notice the swap by itself. The
                        // main page then says "Restarting modem" until it is back.
                        if let Some(detail::Live::Modem(m)) =
                            live.as_mut().filter(|_| slot == Some(4))
                        {
                            if let Some(card) = m.card() {
                                let switched = flipper_ui::simsel::set(card.other());
                                m.forget_card();
                                match switched {
                                    Ok(()) => {
                                        eprintln!("modem          sim {}", card.other().name());
                                        m.switched();
                                        if let Some(dev) = m.physdev() {
                                            flipper_ui::modem_manager::reset(&dev);
                                        }
                                        m.page = flipper_ui::modem::Page::Main;
                                        let trail =
                                            demo::crumb(&stack, demo::Detail::Modem.title());
                                        screen.set_breadcrumb(trail.as_str().into());
                                        screen.set_screen(Screen::Modem);
                                    }
                                    Err(e) => eprintln!("modem          sim switch: {e}"),
                                }
                                detail_dirty = true;
                            }
                        }
                    } else if d.act == DialogAct::Rollback {
                        if let Some(detail::Live::Profile(p)) =
                            live.as_ref().filter(|_| slot == Some(4))
                        {
                            if p.start_rollback() {
                                eprintln!("action         profile rollback starting");
                                detail_dirty = true;
                            }
                        }
                    } else if slot == Some(4) && d.act == DialogAct::ClearAirplane {
                        net.set_airplane(false);
                        flipper_ui::modem_manager::reset_all_after(
                            flipper_ui::modem_manager::RADIO_SETTLE,
                        );
                        // menu.js proceeds to the action the dialog interrupted.
                        open_detail!(demo::Detail::Modem);
                        if let Some(detail::Live::Modem(m)) = live.as_ref() {
                            m.switched();
                        }
                    } else if let DialogAct::Install(idx) = d.act {
                        // Confirmed, or backed out of. The queue is the runtime first
                        // and the app second, so a script is never on the device
                        // ahead of the thing that starts it.
                        if let Some(offer) = match &shop {
                            Shop::Open(o) => o.get(idx),
                            _ => None,
                        }
                        .filter(|_| slot == Some(4))
                        {
                            use flipper_ui::catalogue::{needs, Needs};
                            let offers = match &shop {
                                Shop::Open(offers) => offers.as_slice(),
                                _ => &[],
                            };
                            let mut queue = Vec::new();
                            if let Needs::Runtime(runtime) = needs(offer, &apps, offers) {
                                queue.push(runtime.clone());
                            }
                            queue.push(offer.clone());
                            let total: u64 = queue.iter().map(|q| q.size).sum();
                            let of = queue.len();
                            let first = queue[0].name.clone();
                            let (tx, rx) = std::sync::mpsc::channel();
                            let root = flipper_ui::app::root();
                            std::thread::spawn(move || {
                                for (i, item) in queue.iter().enumerate() {
                                    let _ = tx.send(Step::Begin(item.name.clone(), i, of));
                                    let mut failed = None;
                                    flipper_ui::catalogue::install(item, &root, |p| {
                                        match p {
                                            flipper_ui::fetch::Progress::Fetching(so_far, all) => {
                                                let _ = tx.send(Step::Fetching(so_far, all));
                                            }
                                            flipper_ui::fetch::Progress::Failed(e) => {
                                                failed = Some(e)
                                            }
                                            flipper_ui::fetch::Progress::Ready(_) => {}
                                        };
                                    });
                                    if let Some(e) = failed {
                                        let _ = tx.send(Step::Failed(e));
                                        return;
                                    }
                                }
                                let _ = tx.send(Step::Done);
                            });
                            eprintln!("apps           installing {first}");
                            installing = Some(Installing {
                                name: first.clone(),
                                at: 0,
                                of,
                                so_far: 0,
                                total,
                                rx,
                            });
                            // The same dialog frame carries the progress, so the
                            // question becomes the answer in place rather than
                            // closing and reopening under the person's hands.
                            dialog = Some(Dialog {
                                lines: vec![first, "starting".into()],
                                left: "",
                                right: "",
                                act: DialogAct::None,
                            });
                        }
                    } else if let DialogAct::Uninstall(idx) = d.act {
                        // Confirmed, or backed out of: Back leaves the info page up.
                        if let Some(app) = apps.get(idx).cloned().filter(|_| slot == Some(4)) {
                            // A running app holds its files open and its window on the
                            // panel; removing it under itself is not what anyone meant.
                            #[cfg(feature = "wayland")]
                            let running = wl_apps.iter().any(|a| a.name == app.name);
                            #[cfg(not(feature = "wayland"))]
                            let running = false;
                            if running {
                                dialog = Some(Dialog {
                                    lines: vec![
                                        app.name.clone(),
                                        "is running: close it first".into(),
                                    ],
                                    left: "Back",
                                    right: "",
                                    act: DialogAct::None,
                                });
                            } else {
                                match app.uninstall() {
                                    Ok(()) => {
                                        eprintln!("apps           {} uninstalled", app.name);
                                        recents.close(&app.name);
                                        apps = flipper_ui::bundle::discover_all(
                                            &flipper_ui::app::roots(),
                                        );
                                        apps_dirty = true;
                                        // The Install tab marks what is already here,
                                        // so removing something makes its rows wrong:
                                        // the app would still read as installed, with
                                        // no way offered to get it back.
                                        if let Shop::Open(offers) = &shop {
                                            mgr_offers =
                                                offer_labels(offers, &flipper_ui::app::roots());
                                        }
                                        mgr_info = None;
                                        mgr_selected =
                                            mgr_selected.min((apps.len() as i32 - 1).max(0));
                                        mgr_scroll = 0;
                                        apply_manager(
                                            &screen,
                                            &apps,
                                            &mgr_offers,
                                            mgr_pickable,
                                            mgr_install,
                                            mgr_selected,
                                            mgr_scroll,
                                        );
                                        screen.set_screen(Screen::Manager);
                                        // The list it returns to is one row shorter,
                                        // which is evidence but not an answer: the
                                        // dialog says which app went, then goes.
                                        let lines = vec![app.name.clone(), "uninstalled".into()];
                                        notice = Some((
                                            lines.clone(),
                                            Instant::now()
                                                + Duration::from_millis(timing::NOTICE_MS as u64),
                                        ));
                                        dialog = Some(Dialog {
                                            lines,
                                            left: "Back",
                                            right: "",
                                            act: DialogAct::None,
                                        });
                                    }
                                    Err(e) => {
                                        eprintln!("apps           {} kept: {e}", app.name);
                                        let words: Vec<String> =
                                            e.to_string().split(' ').map(str::to_string).collect();
                                        let mut lines = vec![app.name.clone()];
                                        lines.extend(dialog_wrap(&words));
                                        dialog = Some(Dialog {
                                            lines,
                                            left: "Back",
                                            right: "",
                                            act: DialogAct::None,
                                        });
                                    }
                                }
                            }
                        }
                    }
                // A modal's row has shown its press; now do what it says. Every one
                // of these hands the work to a thread: nmcli takes ten to
                // twenty-five seconds over a join on a slow AP.
                } else if screen.get_screen() == Screen::Wifi {
                    let toast_for = Duration::from_millis(timing::TOAST_MS as u64);
                    let mut next: Option<wifi::Modal> = None;
                    match &mut wifi_modal {
                        wifi::Modal::Visible(list) => {
                            let scan = wifi_live.as_ref().map(|l| l.scan.get()).unwrap_or_default();
                            let saved =
                                wifi_live.as_ref().and_then(|l| l.saved.get()).unwrap_or_default();
                            if let Some(picked) = scan.networks.get(list.selected as usize) {
                                let ssid = picked.ssid.clone();
                                let known = wifi::saved_match(&saved, &ssid);
                                if net_now.wifi_connected && net_now.ssid == ssid {
                                    // Nothing to do, said out loud: without this the
                                    // press looks like it was swallowed.
                                    wifi_toast = Some((
                                        "Already connected".into(),
                                        Instant::now() + toast_for,
                                    ));
                                } else if let Some(profile) = known {
                                    // A profile for it already exists, so nmcli has
                                    // the passphrase and there is nothing to ask.
                                    let name = profile.clone();
                                    wifi_op = Some((
                                        wifi::Op::JoinSaved(ssid),
                                        wifi::spawn_op(move || {
                                            flipper_ui::wifi::connect(&name, "")
                                        }),
                                    ));
                                } else if picked.security.is_empty() {
                                    // An open network has no passphrase to collect.
                                    let name = ssid.clone();
                                    wifi_op = Some((
                                        wifi::Op::JoinOpen,
                                        wifi::spawn_op(move || {
                                            flipper_ui::wifi::connect(&name, "")
                                        }),
                                    ));
                                } else {
                                    kb = Some(flipper_ui::keyboard::TextInput::new(
                                        &format!("Password for {ssid}"),
                                        "",
                                    ));
                                    kb_for = KbFor::Passphrase { ssid, error: String::new() };
                                    kb_dirty = true;
                                    screen.set_screen(Screen::TextInput);
                                }
                            }
                            wifi_dirty = true;
                        }
                        // A saved profile opens its settings, and the list it was
                        // picked from closes rather than staying behind it: back
                        // from the settings is back to the page, which is what
                        // wifi.js does here.
                        wifi::Modal::Saved(list) => {
                            let saved =
                                wifi_live.as_ref().and_then(|l| l.saved.get()).unwrap_or_default();
                            if let Some(profile) = saved.get(list.selected as usize) {
                                let title = if profile.ssid.is_empty() {
                                    &profile.name
                                } else {
                                    &profile.ssid
                                };
                                let active = net_now.wifi_connected && net_now.ssid == profile.name;
                                next = Some(wifi::Modal::Details(wifi::Detail::open(
                                    &profile.name,
                                    title,
                                    active,
                                )));
                            }
                            wifi_dirty = true;
                        }
                        wifi::Modal::Details(d) => {
                            let view = d.view();
                            let name = d.name.clone();
                            match view.rows.get(d.selected as usize).map(|r| r.act) {
                                Some(wifi::DetailAct::Disconnect) => {
                                    wifi_op = Some((
                                        wifi::Op::Profile,
                                        wifi::spawn_op(move || flipper_ui::wifi::disconnect(&name)),
                                    ));
                                }
                                Some(wifi::DetailAct::Forget) => {
                                    wifi_op = Some((
                                        wifi::Op::Profile,
                                        wifi::spawn_op(move || flipper_ui::wifi::forget(&name)),
                                    ));
                                }
                                // A toggle flips on ok as well as on left and right,
                                // matching the onToggle branch there.
                                Some(wifi::DetailAct::AutoJoin) => d.set_autoconnect(),
                                // The address editor behind a card is not written
                                // yet, there or here.
                                Some(wifi::DetailAct::Card) => {
                                    let ipv6 = view.rows[..d.selected as usize]
                                        .iter()
                                        .any(|r| r.act == wifi::DetailAct::Card);
                                    dialog = Some(Dialog {
                                        lines: vec![
                                            if ipv6 { "IPv6" } else { "IPv4" }.into(),
                                            "Not implemented".into(),
                                        ],
                                        left: "",
                                        right: "",
                                        // The Wi-Fi row's icon.
                                        act: DialogAct::Notice(12),
                                    });
                                }
                                _ => {}
                            }
                            wifi_dirty = true;
                        }
                        wifi::Modal::None => {}
                    }
                    if let Some(modal) = next {
                        wifi_modal = modal;
                    }
                } else if screen.get_screen() == Screen::Modem {
                    use flipper_ui::modem::{Page, What};
                    let (what, config, open) = match live.as_ref() {
                        Some(detail::Live::Modem(m)) => {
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
                            if let Some(detail::Live::Modem(m)) = live.as_ref() {
                                if m.has_switch() {
                                    let block = !flipper_ui::modem_manager::m2_blocked();
                                    match flipper_ui::modem_manager::set_m2_blocked(block) {
                                        Ok(()) => {
                                            eprintln!(
                                                "modem          radio {}",
                                                if block { "off" } else { "on" }
                                            );
                                            // Back on, it searches for a network afresh.
                                            if let Some(dev) =
                                                (!block).then(|| m.physdev()).flatten()
                                            {
                                                m.switched();
                                                flipper_ui::modem_manager::reset_after(
                                                    &dev,
                                                    flipper_ui::modem_manager::RADIO_SETTLE,
                                                );
                                            }
                                        }
                                        Err(e) => eprintln!("modem          radio switch: {e}"),
                                    }
                                    detail_dirty = true;
                                }
                            }
                            Some(Page::Main)
                        }
                        _ => Some(Page::Main),
                    };
                    match next {
                        None => {
                            live = None;
                            menu_again!();
                        }
                        Some(Page::Main) => {}
                        Some(page) if open => {
                            if let Some(detail::Live::Modem(m)) = live.as_mut() {
                                m.page = page;
                            }
                            detail_offset = 0;
                            let trail =
                                demo::crumb(&stack, &format!("5G Modem > {}", page.title()));
                            screen.set_breadcrumb(trail.as_str().into());
                            screen.set_screen(Screen::Detail);
                            detail_dirty = true;
                            eprintln!("modem          page {}", page.title());
                        }
                        Some(_) => {}
                    }
                } else if matches!(screen.get_screen(), Screen::Detail | Screen::Ethernet) {
                    match key {
                        // Not while a profile update runs: it cannot be stopped, and
                        // the screen is the only place its progress is shown.
                        FlipperKey::Escape if matches!(&live, Some(detail::Live::Profile(p)) if p.busy()) =>
                            {}
                        // Back to the menu that opened this screen. Dropping the
                        // watch stops its poller.
                        FlipperKey::Escape if detail_qr => {
                            detail_qr = false;
                            detail_dirty = true;
                        }
                        // The switch, the 5G Modem app's SIM page's first line: asks
                        // first, since the modem restarts and is gone for about a minute.
                        FlipperKey::Ok
                            if matches!(&live, Some(detail::Live::Modem(m))
                                if m.page == flipper_ui::modem::Page::Sim && !m.switching()) =>
                        {
                            if let Some(card) = match &live {
                                Some(detail::Live::Modem(m)) => m.card(),
                                _ => None,
                            } {
                                dialog = Some(Dialog {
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
                            if matches!(&live, Some(detail::Live::Modem(m))
                                if m.page != flipper_ui::modem::Page::Main) =>
                        {
                            if let Some(detail::Live::Modem(m)) = live.as_mut() {
                                m.page = flipper_ui::modem::Page::Main;
                            }
                            let trail = demo::crumb(&stack, demo::Detail::Modem.title());
                            screen.set_breadcrumb(trail.as_str().into());
                            screen.set_screen(Screen::Modem);
                            detail_dirty = true;
                        }
                        FlipperKey::Escape if parked.is_some() => {
                            if let Some((system, offset)) = parked.take() {
                                live = Some(system);
                                detail_offset = offset;
                            }
                            let trail = demo::crumb(&stack, demo::Detail::System.title());
                            screen.set_breadcrumb(trail.as_str().into());
                            detail_dirty = true;
                        }
                        FlipperKey::Escape => {
                            live = None;
                            eth_open = false;
                            eth_scroll = 0.0;
                            menu_again!();
                        }
                        FlipperKey::Edit
                            if matches!(
                                live,
                                Some(detail::Live::System(_) | detail::Live::Revisions(_))
                            ) =>
                        {
                            detail_qr = true;
                            detail_dirty = true;
                        }
                        // Software Revisions, over System info, when there is a record
                        // to show: the key is blank otherwise.
                        FlipperKey::View
                            if !detail_qr
                                && live.as_ref().is_some_and(|l| {
                                    l.buttons(&applying, detail_offset)[1] == "Revisions"
                                }) =>
                        {
                            // The record System info already read, rather than
                            // asking for it again on this thread.
                            let install = match &live {
                                Some(detail::Live::System(w)) => w.get().install,
                                _ => Default::default(),
                            };
                            if let Some(system) = live.take() {
                                parked = Some((system, detail_offset));
                            }
                            live = Some(detail::Live::Revisions(install));
                            detail_offset = 0;
                            let trail = demo::crumb(
                                &stack,
                                &format!(
                                    "{} > {}",
                                    demo::Detail::System.title(),
                                    demo::Detail::Revisions.title()
                                ),
                            );
                            screen.set_breadcrumb(trail.as_str().into());
                            detail_dirty = true;
                        }
                        FlipperKey::Run
                            if matches!(
                                live,
                                Some(detail::Live::System(_) | detail::Live::Revisions(_))
                            ) =>
                        {
                            if let Some((at, _)) =
                                live.as_ref().and_then(|l| l.next_stop(detail_offset))
                            {
                                detail_offset = at;
                                detail_dirty = true;
                            }
                        }
                        // Update, or once one has finished, Reboot into it.
                        FlipperKey::Run if matches!(live, Some(detail::Live::Profile(_))) => {
                            if let Some(detail::Live::Profile(p)) = live.as_ref() {
                                if matches!(
                                    p.finished(),
                                    Some(flipper_ui::profile_update::Step::Done(_))
                                ) {
                                    eprintln!("action         reboot after profile update");
                                    flipper_ui::system::reboot();
                                } else if p.forced() {
                                    if let Some(n) = p.chosen_number() {
                                        dialog = Some(Dialog {
                                            lines: std::iter::once(format!(
                                                "Force update to build {n}?"
                                            ))
                                            .chain(p.modified().then(|| {
                                                "Package and system changes are dropped".into()
                                            }))
                                            .collect(),
                                            left: "Back",
                                            right: "Update",
                                            act: DialogAct::ForceUpdate,
                                        });
                                    }
                                } else if p.start_update() {
                                    eprintln!("action         profile update starting");
                                    detail_dirty = true;
                                }
                            }
                        }
                        // Rollback deletes the newer build, so it asks first.
                        FlipperKey::Edit
                            if live.as_ref().is_some_and(|l| {
                                l.buttons(&applying, detail_offset)[3] == "Rollback"
                            }) =>
                        {
                            if let Some(kept) = match &live {
                                Some(detail::Live::Profile(p)) => p.kept(),
                                _ => None,
                            } {
                                dialog = Some(Dialog {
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
                            if let Some(rx) = live.as_ref().and_then(|l| l.start_update()) {
                                applying = detail::Applying::Fetching(0, 0);
                                apply_rx = Some(rx);
                                eprintln!("action         update starting");
                            }
                        }
                        // The channel, on the soft key its label sits over.
                        FlipperKey::View => {
                            if live.as_mut().is_some_and(|l| l.step_channel()) {
                                detail_dirty = true;
                            }
                        }
                        _ => {}
                    }
                } else if key == FlipperKey::Ok && screen.get_screen() == Screen::Apps {
                    let rows = app_rows(&apps, &app_path);
                    // A folder is walked into rather than started.
                    if let Some(AppRow::Folder(name, _)) = rows.get(app_selected as usize) {
                        app_path.push(name.clone());
                        app_selected = 0;
                        app_scroll = 0;
                        let rows = app_rows(&apps, &app_path);
                        apply_app_list(
                            &screen,
                            &app_labels(&apps, &rows, &app_path),
                            app_selected,
                            &EMPTY_BUTTONS,
                            app_scroll,
                            &app_path,
                        );
                        continue;
                    }
                    // Check what it needs before starting it. An app whose
                    // packages are missing would otherwise die on import with its
                    // traceback in the journal and nothing on screen.
                    let at = match rows.get(app_selected as usize) {
                        Some(AppRow::App(at)) => *at as i32,
                        _ => -1,
                    };
                    // Its install is already running and its log was put aside: this row
                    // is how the user asks for it back. Checking again would start a
                    // second check for work already in flight and throw away the log of
                    // the first, which is what left a hidden build with no way back to it.
                    if deps.is_some()
                        && deps_detached
                        && apps.get(at as usize).map(|a| a.name.as_str()) == pending_app!()
                    {
                        deps_detached = false;
                        eprintln!("app            back to the install log");
                        continue;
                    }
                    let _ = begin_app!(at);
                } else if (key == FlipperKey::Ok || key == FlipperKey::Run)
                    && screen.get_screen() == Screen::Manager
                    && mgr_install
                {
                    // The Install tab: what it costs and what it drags along, asked
                    // before a byte is fetched rather than reported afterwards.
                    use flipper_ui::app::human_size;
                    use flipper_ui::catalogue::{needs, Needs};
                    let offers = match &shop {
                        Shop::Open(offers) => offers.as_slice(),
                        _ => &[],
                    };
                    if let Some(offer) = offers.get(mgr_selected as usize) {
                        let roots = flipper_ui::app::roots();
                        dialog = Some(if offer.present(&roots) {
                            // Nothing to ask, so it goes by itself like the others.
                            let lines = vec![offer.name.clone(), "is already installed".into()];
                            notice = Some((
                                lines.clone(),
                                Instant::now() + Duration::from_millis(timing::NOTICE_MS as u64),
                            ));
                            Dialog { lines, left: "Back", right: "", act: DialogAct::None }
                        } else {
                            match needs(offer, &apps, offers) {
                                Needs::Nothing => Dialog {
                                    lines: vec![offer.name.clone(), human_size(offer.size)],
                                    left: "Back",
                                    right: "Install",
                                    act: DialogAct::Install(mgr_selected as usize),
                                },
                                Needs::Runtime(runtime) => Dialog {
                                    lines: vec![
                                        offer.name.clone(),
                                        format!("needs {}", runtime.name),
                                        human_size(offer.size + runtime.size),
                                    ],
                                    left: "Back",
                                    right: "Install",
                                    act: DialogAct::Install(mgr_selected as usize),
                                },
                                Needs::Unavailable(runtime) => Dialog {
                                    lines: vec![
                                        offer.name.clone(),
                                        format!("needs the {runtime} runtime"),
                                        "which is not on offer".into(),
                                    ],
                                    left: "Back",
                                    right: "",
                                    act: DialogAct::None,
                                },
                            }
                        });
                    }
                } else if (key == FlipperKey::Ok || key == FlipperKey::Run)
                    && screen.get_screen() == Screen::Manager
                {
                    if let Some(app) = apps.get(mgr_selected as usize) {
                        mgr_info = Some(mgr_selected as usize);
                        let rows = manager_info_rows(app);
                        screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
                        screen.set_detail_offset(0);
                        screen.set_detail_at_start(false);
                        screen.set_detail_at_end(false);
                        let remove = if app.shipped() { "" } else { "Uninstall" };
                        screen.set_detail_buttons(demo::labels(&["", "", "", "Run", remove]));
                        screen.set_breadcrumb(manager_info_trail(app).as_str().into());
                        screen.set_screen(Screen::ManagerInfo);
                        eprintln!("screen         app manager: {}", app.name);
                    }
                } else if key == FlipperKey::Edit && screen.get_screen() == Screen::ManagerInfo {
                    if let Some(at) = mgr_info {
                        let _ = begin_app!(at as i32);
                    }
                } else if key == FlipperKey::Escape && screen.get_screen() == Screen::ManagerInfo {
                    mgr_info = None;
                    apply_manager(
                        &screen,
                        &apps,
                        &mgr_offers,
                        mgr_pickable,
                        mgr_install,
                        mgr_selected,
                        mgr_scroll,
                    );
                    screen.set_screen(Screen::Manager);
                } else if key == FlipperKey::Run && screen.get_screen() == Screen::ManagerInfo {
                    if let Some((at, app)) = mgr_info
                        .and_then(|i| apps.get(i).map(|a| (i, a)))
                        .filter(|(_, a)| !a.shipped())
                    {
                        dialog = Some(Dialog {
                            lines: vec![app.name.clone(), "will be removed".into()],
                            left: "Back",
                            right: "Uninstall",
                            act: DialogAct::Uninstall(at),
                        });
                    }
                } else if key == FlipperKey::Ok && screen.get_screen() == Screen::Idle {
                    screen.set_screen(Screen::Menu);
                    eprintln!("screen         menu");
                } else if key == FlipperKey::Run
                    && slot == Some(4)
                    && screen.get_screen() == Screen::Menu
                {
                    let visible = demo::rows(stack.last().unwrap().0);
                    if let Some(demo::Act::Anim(p)) = visible.get(selected as usize).map(|r| &r.act)
                    {
                        eprintln!("action         led preview {}", p.label());
                        flipper_ui::net_leds::preview(*p);
                    }
                } else if key == FlipperKey::Ok && screen.get_screen() == Screen::Menu {
                    let visible = demo::rows(stack.last().unwrap().0);
                    let Some(row) = visible.get(selected as usize).copied() else {
                        continue;
                    };
                    match &row.act {
                        demo::Act::Sub(next) => {
                            // A submenu the switcher tracks joins the stack, and
                            // stays there: leaving it is not closing it, any more
                            // than backing out of an app stops the app. Kill in the
                            // switcher is what removes one.
                            if demo::is_card_menu(next) {
                                recents.open(next.title, flipper_ui::switcher::Kind::Screen);
                            }
                            stack.last_mut().unwrap().1 = selected;
                            stack.last_mut().unwrap().2 = scroll;
                            stack.push((next, 0, 0));
                            selected = 0;
                            scroll = 0;
                            demo::apply_menu(&screen, next, &net_now);
                            eprintln!("menu           {}", next.title);
                        }
                        demo::Act::Manager => {
                            // A place a person settles into and comes back to, which
                            // is what earns a card. It stays in the stack until Close
                            // or Kill, the same as a tracked submenu.
                            recents.open(MANAGER_TITLE, flipper_ui::switcher::Kind::Screen);
                            apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
                            apps_dirty = true;
                            mgr_install = false;
                            mgr_selected = 0;
                            mgr_scroll = 0;
                            mgr_info = None;
                            apply_manager(
                                &screen,
                                &apps,
                                &mgr_offers,
                                mgr_pickable,
                                mgr_install,
                                mgr_selected,
                                mgr_scroll,
                            );
                            screen.set_screen(Screen::Manager);
                            press.cancel();
                            eprintln!("screen         app manager");
                        }
                        demo::Act::Apps => {
                            // Read the folder again: a bundle copied onto the
                            // device between two visits belongs in this list.
                            let scan = Instant::now();
                            apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
                            apps_dirty = true;
                            eprintln!(
                                "apps           {} found in {:.1}ms",
                                apps.len(),
                                scan.elapsed().as_secs_f32() * 1000.0
                            );
                            // Opened at the top, whatever folder was last looked in:
                            // the list is entered from the menu, and arriving deep
                            // inside it with no sign of where would read as a bug.
                            app_path.clear();
                            app_selected = 0;
                            app_scroll = 0;
                            let rows = app_rows(&apps, &app_path);
                            apply_app_list(
                                &screen,
                                &app_labels(&apps, &rows, &app_path),
                                app_selected,
                                &EMPTY_BUTTONS,
                                app_scroll,
                                &app_path,
                            );
                            screen.set_screen(Screen::Apps);
                            // `pressed` is shared by both lists, so a flash still
                            // running here would land on whichever app row is
                            // selected on arrival.
                            press.cancel();
                            eprintln!("screen         apps");
                        }
                        // The prototype blocks this row while airplane mode is on
                        // and offers to turn it off, rather than opening a modem
                        // whose radio is off.
                        demo::Act::Detail(demo::Detail::Modem) if net_now.airplane => {
                            dialog = Some(Dialog {
                                lines: vec![
                                    "To use 5G Modem you need".into(),
                                    "to turn off Airplane Mode".into(),
                                ],
                                left: "Cancel",
                                right: "Turn Off",
                                act: DialogAct::ClearAirplane,
                            });
                        }
                        demo::Act::Detail(which) => open_detail!(*which),
                        // The Wi-Fi page, with its two pollers. They start here and
                        // stop when the page is left, which is what wifi.js's
                        // enter() and exit() do: a scan list and the saved profiles
                        // are several nmcli processes a minute between them, and
                        // nothing else on the device wants either.
                        demo::Act::Wifi => {
                            wifi_live = Some(wifi::Live::open());
                            wifi_selected = 0;
                            wifi_modal = wifi::Modal::None;
                            wifi_toast = None;
                            wifi_dirty = true;
                            stack.last_mut().unwrap().1 = selected;
                            stack.last_mut().unwrap().2 = scroll;
                            let trail = demo::crumb(&stack, "Wi-Fi");
                            screen.set_breadcrumb(trail.as_str().into());
                            screen.set_screen(Screen::Wifi);
                            // `pressed` is shared, so a flash still running here
                            // would land on whichever row is selected on arrival.
                            press.cancel();
                            eprintln!("screen         wi-fi");
                        }
                        demo::Act::Boot => {
                            // The menu owns its own state, including the read it
                            // starts here.
                            //
                            // No auto-start: this menu was opened by somebody
                            // already using the machine, so there is nothing for a
                            // timer to rescue and the only thing it could do is
                            // take the session away from whoever opened it. The
                            // standalone boot menu keeps it.
                            let menu = flipper_ui::boot_menu::BootMenu::open(
                                flipper_ui::theme::count::BOOT_VISIBLE_ROWS as i32,
                                flipper_ui::boot_menu::AutoStart::Off,
                                kernels,
                            );
                            apply_boot(&screen, &menu);
                            boot = Some(menu);
                            screen.set_breadcrumb("".into());
                            screen.set_screen(Screen::Boot);
                            eprintln!("screen         boot menu");
                        }
                        demo::Act::Reboot => {
                            eprintln!("action         reboot");
                            flipper_ui::system::reboot();
                        }
                        demo::Act::Shutdown => {
                            eprintln!("action         shutdown");
                            flipper_ui::system::shutdown();
                        }
                        // Nothing to draw while this happens: the handover stops
                        // us, so the last frame on the panel is this menu until
                        // cog takes over.
                        demo::Act::Flipctl2 => {
                            eprintln!("action         flipctl2");
                            flipper_ui::old_flipctl_loader::start();
                        }
                        // Say so rather than doing nothing: a row that swallows
                        // the key looks like a bug.
                        demo::Act::Unported | demo::Act::Profile => {
                            dialog = Some(Dialog {
                                lines: vec![demo::label(row).into(), "Not implemented".into()],
                                left: "",
                                right: "",
                                act: DialogAct::Notice(row.icon),
                            });
                        }
                        demo::Act::UsbPower => {
                            if let Some(port) = flipper_ui::usb_pd::Port::read() {
                                ask_usb_power!(port);
                            }
                        }
                        // Changed in place by the key itself, with no flash to wait out.
                        demo::Act::Airplane
                        | demo::Act::DebugMode
                        | demo::Act::Led(_)
                        | demo::Act::Anim(_) => {}
                        demo::Act::AnimReset => {
                            flipper_ui::net_leds::reset();
                            eprintln!("action         led animation defaults");
                            demo::apply_menu(&screen, stack.last().unwrap().0, &net_now);
                        }
                    }
                }
            }
        }

        // The chevron flash is its own timer: it is shorter-lived than a scene
        // change and must not be tangled up with the press flash.
        if arrow.is_some_and(|(_, until)| Instant::now() >= until) {
            arrow = None;
        }

        // Every hosted app's card, once a second, in front or not. Kept out of the
        // front-app block on purpose: it lived there at first, so cards were refreshed
        // only while an app had the panel, which is never true while the deck is open
        // and is the one moment they are looked at.
        #[cfg(all(feature = "wayland", feature = "remote"))]
        // Nothing is on the panel for us, so nobody reads frames: a backgrounded app
        // keeps drawing for its own sake and we stop looking.
        #[cfg(feature = "wayland")]
        if wl_front.is_none() {
            for app in wl_apps.iter_mut() {
                app.session.stream(false);
            }
        }

        // Only while the deck is open, and every card it is showing: the neighbours
        // are on screen as strips beside the focused one, and a strip of a picture
        // that stopped moving is exactly what a dead tile looks like. An app with no
        // card in the deck is not photographed into a drawer.
        #[cfg(feature = "wayland")]
        if switcher.is_some() && carded.elapsed() >= card_watched {
            carded = Instant::now();
            let shown: Vec<String> = switcher
                .as_ref()
                .map(|sw| sw.shown().into_iter().map(str::to_string).collect())
                .unwrap_or_default();
            for name in shown {
                if let Some(app) = wl_apps.iter_mut().find(|a| a.name == name) {
                    let took = Instant::now();
                    // Whatever the reader has fetched since last time, then ask for the
                    // next. The frame is already panel-sized and grey, so a card is the
                    // frame itself: no fit, no copy, no wait.
                    if let Some(bytes) = app.session.fresh() {
                        recents.snapshot(&name, bytes);
                        switch_dirty = true;
                        card_count += 1;
                        card_time += took.elapsed();
                    }
                    app.session.snap();
                }
            }
            // A deck that is already open holds its own copy of the cards, so the new
            // pictures have to be handed to it: updating Recents alone left the deck
            // showing whatever each app looked like when it was opened.
            if let Some(sw) = switcher.as_mut() {
                if sw.refresh_from(&recents) {
                    switch_dirty = true;
                }
            }
        }

        // What the cards cost, as a share of one core, so the refresh rate is chosen
        // on a number rather than on a feeling.
        #[cfg(feature = "wayland")]
        if card_count > 0 && card_reported.elapsed() >= Duration::from_secs(1) {
            let secs = card_reported.elapsed().as_secs_f32();
            if perflog {
                eprintln!(
                    "cards          {} in {:.1}s, {:.1} ms each, {:.0}% of a core",
                    card_count,
                    secs,
                    card_time.as_secs_f32() * 1000.0 / card_count as f32,
                    card_time.as_secs_f32() * 100.0 / secs,
                );
            }
            card_count = 0;
            card_time = Duration::ZERO;
            card_reported = Instant::now();
        }

        // A second's worth of staleness at most, and only a 36KB copy when there is
        // something in front worth photographing.
        if switcher.is_none() && card_stash.elapsed() >= Duration::from_secs(1) {
            card_stash = Instant::now();
            let front = front_card(pending_front!(), open_screen(screen.get_screen(), &stack));
            stash_front(&mut recents, front, &frame);
        }

        // The switcher, while it is open. Its cards are rebuilt on every frame of
        // an animation, which is what an animation is; at rest nothing changes and
        // the loop settles.
        if let Some(sw) = switcher.as_mut() {
            match sw.tick() {
                Some(flipper_ui::switcher::Action::Launch(name, kind)) => {
                    switcher = None;
                    // A hosted app has been drawing all along on its own output, so
                    // bringing it back is naming it: the next turn of the loop reads
                    // its frame and puts it on the panel.
                    #[cfg(feature = "wayland")]
                    if wl_apps.iter().any(|a| a.name == name) {
                        wl_front = Some(name.clone());
                        wl_since = Instant::now();
                        wl_drawn = false;
                        wl_fresh = true;
                        // Our own UI goes back to the screen behind the deck. Left on
                        // the deck it would draw a switcher that is no longer open.
                        screen.set_screen(before_switcher);
                        // Back from here goes where the deck was opened over, not
                        // where the app happened to be started an hour ago.
                        launched_from = before_switcher;
                        recents.open(&name, kind);
                        eprintln!(
                            "app            front is {name} (card, back goes to {:?})",
                            launched_from
                        );
                        continue;
                    }
                    if deps.is_some() && pending_app!() == Some(name.as_str()) {
                        deps_detached = false;
                        eprintln!("app            back to the install log (card, tick)");
                        continue;
                    }
                    launch_card(&screen, &mut recents, &mut stack, &name, kind, &net_now);
                    mgr_dirty |= name == MANAGER_TITLE;
                }
                Some(flipper_ui::switcher::Action::Close) => {
                    eprintln!("switcher       closing back to {:?} (tick)", before_switcher);
                    switcher = None;
                    screen.set_screen(if (deps.is_some() && !deps_detached) || dialog.is_some() {
                        Screen::Apps
                    } else {
                        before_switcher
                    });
                }
                Some(flipper_ui::switcher::Action::Kill(name, _)) => {
                    // Dropping the session signals the app's process group, so a game
                    // and the shell that launched it go together. The host compositor
                    // stays up, and its output is released just below.
                    #[cfg(feature = "wayland")]
                    if let Some(at) = wl_apps.iter().position(|a| a.name == name) {
                        let gone = wl_apps.remove(at);
                        if let Some(host) = host.as_mut() {
                            host.release(gone.place.clone(), gone.size.0, gone.size.1);
                        }
                        attention.remove(&gone.name);
                        drop(gone);
                        if wl_front.as_deref() == Some(name.as_str()) {
                            wl_front = None;
                            screen.set_screen(launched_from);
                            window.request_redraw();
                        }
                        recents.close(&name);
                        eprintln!("app            {name} killed");
                        continue;
                    }
                    recents.close(&name);
                }
                None => {}
            }
        }
        if let Some(sw) = switcher.as_ref().filter(|sw| sw.animating() || switch_dirty) {
            switch_dirty = sw.animating();
            let cards: Vec<flipper_ui::ui::SwitchCard> =
                sw.placed().into_iter().map(|p| card_of(&p, &mut card_images)).collect();
            screen.set_switch_cards(slint::ModelRc::new(slint::VecModel::from(cards)));
            screen.set_switch_can_kill(sw.can_kill());
            screen.set_switch_pressed_slot(press.soft_slot());
            screen.set_switch_empty("No running apps".into());
        }

        // The pad, which only the text-input screen has anything to do with. Read
        // even when another screen is up so a stroke that started elsewhere does
        // not arrive as one enormous jump the moment the keyboard opens.
        while let Some(touch) = pad.as_mut().and_then(flipper_ui::evdev::TouchpadSource::poll) {
            if screen.get_screen() != Screen::TextInput {
                continue;
            }
            let Some(input) = kb.as_mut() else { continue };
            if input.touch(touch) {
                // A tick per key the finger crossed, which is the prototype's
                // one use of the motor.
                if let Some(buzz) = buzz.as_mut() {
                    // The lightest click the library has, cut short: it fires
                    // once per key a stroke slides over, so it has to read as
                    // texture rather than as an event.
                    buzz.play(3, 10);
                }
            }
            kb_dirty = true;
        }

        // The text-input screen. Its cells are rebuilt only when something moved:
        // the number row's wave, a press flash and the caret's blink are the only
        // things that change on their own, and each says so.
        if screen.get_screen() == Screen::TextInput {
            if let Some(input) = kb.as_mut() {
                let cursor_on = input.cursor_visible();
                if input.animating() || cursor_on != kb_cursor_shown {
                    kb_dirty = true;
                }
                if kb_dirty {
                    kb_dirty = false;
                    kb_cursor_shown = cursor_on;
                    let warning = kb_warning!(input);
                    apply_text_input(&screen, input, &warning, cursor_on);
                }
            }
        }

        // The boot menu, while it is the screen showing: everything that lands on
        // its own -- the profile read, the popup's two reads, an action finishing,
        // the countdown running out, the boot answering -- and then the view it
        // produces, mapped onto this program's own components.
        if screen.get_screen() == Screen::Boot {
            if let Some(menu) = boot.as_mut() {
                if menu.tick() {
                    apply_boot(&screen, menu);
                }
                // The same acknowledgement the standalone menu gives, because it
                // is the same menu and the same commitment: from here the machine
                // is on its way to another kernel. A factory reset of the running
                // profile ends the same way, by a reboot rather than a boot, and
                // the standalone menu has no running profile to reset.
                //
                // On the edge, once, not once a frame: a reboot the system manager
                // refuses puts the machine back in the menu, and the next thing it
                // commits to has its own acknowledgement.
                let view = menu.view();
                let committing = !view.booting.is_empty() || view.going_down;
                if committing != buzzed_boot {
                    buzzed_boot = committing;
                    if let Some(buzz) = buzz.as_mut().filter(|_| committing) {
                        // A step above the per-key tick and below the hardest thing
                        // the motor can do: the difference between saying "that is
                        // happening now" and startling someone.
                        buzz.play(2, 0);
                    }
                }
            }
        }

        // Advance the dependency flow. Each stage hands over on its own channel,
        // so nothing here waits on a subprocess.

        // The install log is its own screen: it can outlast several frames and has
        // more lines than a dialog can hold.
        if switcher.is_none()
            && !deps_detached
            && matches!(deps, Some(Deps::Installing(..)) | Some(Deps::Done(..)))
        {
            let visible = flipper_ui::theme::count::LOG_VISIBLE_LINES;
            let total = deps_log.len() as i32;
            let bottom = (total - visible).max(0);
            // Following stops when the user scrolls back and resumes when they
            // return to the bottom, so a long apt run can be read as it goes.
            if deps_offset >= bottom {
                deps_follow = true;
            }
            // Follow in both stages, not just while installing: the last lines
            // arrive in the same iteration as the result, so a check for
            // Installing here leaves them off the bottom of the screen for good.
            if deps_follow {
                deps_offset = bottom;
            }
            deps_offset = deps_offset.clamp(0, bottom);
            let window: Vec<slint::SharedString> = deps_log
                .iter()
                .skip(deps_offset as usize)
                .take(visible as usize)
                .map(|l| slint::SharedString::from(l.as_str()))
                .collect();
            let done = matches!(deps, Some(Deps::Done(_, Ok(()))));
            screen.set_app_title(
                match &deps {
                    Some(Deps::Done(_, Ok(()))) => "Ready",
                    Some(Deps::Done(_, Err(_))) => "Failed",
                    _ => "Working",
                }
                .into(),
            );
            screen.set_app_lines(slint::ModelRc::new(slint::VecModel::from(window)));
            screen.set_app_log_total(total);
            screen.set_app_log_offset(deps_offset);
            // A failed install offers the same key it was started with, and the same
            // word: Install again, not something called Retry.
            let again = matches!(&deps, Some(Deps::Done(_, Err(_)))) && deps_missing.is_some();
            screen.set_app_buttons(demo::labels(&if done {
                ["", "", "", "", "Run"]
            } else if again {
                ["", "", "", "", "Install"]
            } else {
                ["", "", "", "", ""]
            }));
            screen.set_screen(Screen::AppLog);
        }

        // An open detail screen repaints when its poller has something new, and
        // on the frame after a key moved its scroll.
        if let Some(detail::Live::Ethernet(w)) = live.as_ref() {
            if w.take_dirty() || detail_dirty {
                detail_dirty = false;
                let ifaces = w.get();
                eth_selected = eth_selected.clamp(0, (ifaces.len() as i32 - 1).max(0));
                screen.set_eth_links(slint::ModelRc::new(slint::VecModel::from(
                    detail::eth_links(&ifaces),
                )));
                screen.set_eth_selected(eth_selected);
                // The dump reads the page's own poll, so it stays live while open.
                let (rows, total) = match ifaces.get(eth_selected as usize) {
                    Some(iface) if eth_open => detail::eth_detail(iface),
                    _ => (Vec::new(), 0.0),
                };
                eth_content_h = total;
                screen.set_eth_detail_content_h(total);
                screen.set_eth_detail_offset(eth_scroll);
                screen.set_eth_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
            }
        } else if let Some(m) = live.as_ref().and_then(detail::Live::modem_main) {
            if m.take_dirty() || detail_dirty {
                detail_dirty = false;
                detail::apply_modem(&screen, m);
            }
        } else if let Some(open) = live.as_ref() {
            if open.take_dirty() || detail_dirty {
                detail_dirty = false;
                let rows = open.rows(&applying);
                let max =
                    (rows.len() as i32 - flipper_ui::theme::count::DETAIL_VISIBLE_ROWS).max(0);
                detail_offset = detail_offset.clamp(0, max);
                screen.set_detail_qr(if detail_qr {
                    open.qr_lines().and_then(|l| detail::qr_image(&l)).unwrap_or_default()
                } else {
                    slint::Image::default()
                });
                screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
                screen.set_detail_selected(open.selected_row());
                screen.set_detail_asides(open.asides());
                screen.set_detail_offset(detail_offset);
                screen.set_detail_buttons(demo::labels(&if detail_qr {
                    ["", "", "", "", ""]
                } else {
                    open.buttons(&applying, detail_offset)
                }));
                let (at_start, at_end) = open.chevron_ends();
                screen.set_detail_at_start(at_start);
                screen.set_detail_at_end(at_end);
            }
            if let Some(rx) = apply_rx.as_ref() {
                // Every report the fetch thread has made since the last frame, so a
                // download that outruns the panel shows its newest number rather
                // than working through a queue one frame at a time.
                loop {
                    match rx.try_recv() {
                        Ok(flipper_ui::update::Progress::Fetching(so_far, total)) => {
                            applying = detail::Applying::Fetching(so_far, total);
                            detail_dirty = true;
                        }
                        // On disk. What follows is the kexec, which does not return.
                        Ok(flipper_ui::update::Progress::Ready(path)) => {
                            eprintln!("action         update fetched to {}", path.display());
                            applying = detail::Applying::Booting;
                            detail_dirty = true;
                        }
                        Ok(flipper_ui::update::Progress::Failed(e)) => {
                            eprintln!("action         update failed: {e}");
                            applying = detail::Applying::Failed(e);
                            apply_rx = None;
                            detail_dirty = true;
                            break;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        // The thread is gone. On a real update this is the kexec
                        // having happened, and nothing after it runs.
                        Err(_) => {
                            apply_rx = None;
                            break;
                        }
                    }
                }
            }
        }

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
        if live.is_some()
            && !matches!(
                screen.get_screen(),
                Screen::Detail | Screen::Ethernet | Screen::Modem | Screen::Switcher
            )
        {
            live = None;
            eth_open = false;
            eth_scroll = 0.0;
        }
        // Stepped out of rather than backed out of: the deck, an app launched over
        // it, anything that changes the screen without the menu's own Back. Same
        // principle as a screen's pollers, and the same two exceptions -- the deck
        // is an overlay the user returns from, and a rename is this menu's own
        // keyboard with its list still behind it.
        if boot.is_some()
            && !matches!(screen.get_screen(), Screen::Boot | Screen::Switcher)
            && !(screen.get_screen() == Screen::TextInput && matches!(kb_for, KbFor::Profile(_)))
        {
            close_boot!();
        }
        if wifi_live.is_some()
            && !matches!(screen.get_screen(), Screen::Wifi | Screen::Switcher)
            // The passphrase keyboard is this page's own: the scan list is still
            // open behind it and the join it is collecting for needs the watcher.
            && !(screen.get_screen() == Screen::TextInput
                && matches!(kb_for, KbFor::Passphrase { .. }))
        {
            wifi_live = None;
            wifi_op = None;
            wifi_toast = None;
            wifi_modal = wifi::Modal::None;
        }

        // A modem came, went, or its entry says something new.
        if std::ptr::eq(stack.last().unwrap().0, &demo::NETWORK)
            && screen.get_screen() == Screen::Menu
        {
            let fresh = demo::modem_entries();
            if fresh != modem_entries {
                modem_entries = fresh;
                demo::apply_menu(&screen, &demo::NETWORK, &net_now);
            }
        }

        // Radio state moved, so any row whose status reads it has to be rebuilt.
        if net.take_dirty() {
            #[cfg(feature = "wayland")]
            let was = net_now.portal;
            net_now = net.get();
            // Behind a captive portal: the Browser opens on the page that brings the
            // portal's sign-in up. Once each time a network turns out to be one, not on
            // every reading after, so closing it is not undone by the next recheck.
            // Nothing when it is not installed: there is no network to install it
            // over.
            #[cfg(feature = "wayland")]
            if net_now.portal && !was {
                apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
                apps_dirty = true;
                let browser = apps
                    .iter()
                    .position(|a| a.bundle.file_name().is_some_and(|f| f == BROWSER_BUNDLE));
                match browser {
                    Some(at) if demo::can_host_apps() => {
                        let page = flipper_ui::net::portal_page();
                        eprintln!("net            behind a captive portal, opening {page}");
                        launch_args = Some((apps[at].name.clone(), vec![page]));
                        let _ = open_app!(at, "for a captive portal");
                    }
                    _ => {
                        eprintln!("net            behind a captive portal, and no Browser to open")
                    }
                }
            }
            demo::apply_menu(&screen, stack.last().unwrap().0, &net_now);
            // The settings modal puts Disconnect at the top only for the live
            // connection, and which one that is may be what just changed.
            if let wifi::Modal::Details(d) = &mut wifi_modal {
                d.active = net_now.wifi_connected && net_now.ssid == d.name;
            }
            wifi_dirty = true;
        }

        // The Wi-Fi page: what landed on its own since the last frame, and then the
        // frame itself.
        if screen.get_screen() == Screen::Wifi {
            // A profile's settings arrived.
            if let wifi::Modal::Details(d) = &mut wifi_modal {
                if let Some(rx) = d.rx.as_ref() {
                    match rx.try_recv() {
                        Ok(details) => {
                            d.details = Some(details);
                            d.rx = None;
                            wifi_dirty = true;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                        Err(_) => d.rx = None,
                    }
                }
            }

            // A write landed. What its failure means depends on what was asked
            // for, which is why the op is remembered alongside the receiver.
            if let Some((op, rx)) = wifi_op.take() {
                let toast_for = Duration::from_millis(timing::TOAST_MS as u64);
                match rx.try_recv() {
                    // Joined, left or deleted. Either way the modal was about a
                    // state that has just changed, so it closes and the page behind
                    // it reports the new one; its own poller picks the rest up.
                    Ok(Ok(())) => {
                        wifi_modal = wifi::Modal::None;
                        wifi_dirty = true;
                    }
                    Ok(Err(e)) => {
                        eprintln!("wifi           {e}");
                        match &op {
                            // The saved passphrase is not the right one any more,
                            // or the one just typed was wrong. Either way the
                            // keyboard comes back with nmcli's own reason on it.
                            wifi::Op::JoinSaved(ssid) | wifi::Op::JoinKeyed(ssid) => {
                                kb = Some(flipper_ui::keyboard::TextInput::new(
                                    &format!("Password for {ssid}"),
                                    "",
                                ));
                                kb_for = KbFor::Passphrase {
                                    ssid: ssid.clone(),
                                    error: wifi::reason(&e),
                                };
                                // More than the keyboard's two lines can hold is
                                // read in full first, over it.
                                let whole = wifi::whole(&e);
                                if flipper_ui::font::wrap(&whole, KB_WARNING_W, usize::MAX).len()
                                    > 2
                                {
                                    dialog = Some(Dialog {
                                        lines: flipper_ui::font::wrap(
                                            &whole,
                                            DIALOG_TEXT_W,
                                            DIALOG_MAX_LINES,
                                        ),
                                        left: "Back",
                                        right: "",
                                        act: DialogAct::None,
                                    });
                                }
                                kb_dirty = true;
                                screen.set_screen(Screen::TextInput);
                            }
                            // An open network has no passphrase to ask for, so
                            // there is nowhere to go but back to the list.
                            wifi::Op::JoinOpen => {
                                wifi_toast =
                                    Some(("Connection failed".into(), Instant::now() + toast_for));
                            }
                            wifi::Op::Profile => {
                                wifi_toast = Some((
                                    wifi::one_line(
                                        &e,
                                        flipper_ui::theme::metric::WIFI_MODAL_W
                                            - 2 * flipper_ui::theme::metric::WIFI_TOAST_PAD,
                                    ),
                                    Instant::now() + toast_for,
                                ));
                            }
                        }
                        wifi_dirty = true;
                    }
                    // Still out: put it back and look again next frame.
                    Err(std::sync::mpsc::TryRecvError::Empty) => wifi_op = Some((op, rx)),
                    Err(_) => {}
                }
            }

            if wifi_toast.as_ref().is_some_and(|(_, until)| Instant::now() >= *until) {
                wifi_toast = None;
                wifi_dirty = true;
            }

            // The spinner turns while a modal is waiting on something. The loop
            // repaints only when something moved, so the frame index is what says
            // it did.
            let waiting = wifi_op.is_some()
                || match &wifi_modal {
                    wifi::Modal::Visible(_) => {
                        !wifi_live.as_ref().is_some_and(|l| l.scan.get().ready)
                    }
                    wifi::Modal::Details(d) => d.loading(),
                    _ => false,
                };
            if waiting {
                let frame = (started.elapsed().as_millis() / timing::SPIN_FRAME_MS.max(1) as u128)
                    as i32
                    % flipper_ui::theme::metric::SPIN_FRAMES;
                if frame != wifi_spin {
                    wifi_spin = frame;
                    wifi_dirty = true;
                }
            }

            if wifi_live.as_ref().is_some_and(|l| l.take_dirty()) || wifi_dirty {
                wifi_dirty = false;
                // The rows can shrink underneath the cursor: turning the radio off
                // leaves the toggle and nothing else.
                let page = wifi::page_rows(&net_now);
                wifi_selected = wifi_selected.clamp(0, (page.len() as i32 - 1).max(0));
                apply_wifi(
                    &screen,
                    &net_now,
                    wifi_selected,
                    &wifi_modal,
                    wifi_live.as_ref(),
                    wifi_spin,
                    wifi_toast.as_ref().map(|(t, _)| t.as_str()).unwrap_or(""),
                    wifi_op.is_some(),
                    if press.row_pressed() {
                        match &wifi_modal {
                            wifi::Modal::Visible(list) | wifi::Modal::Saved(list) => list.selected,
                            wifi::Modal::Details(d) => d.selected,
                            wifi::Modal::None => -1,
                        }
                    } else {
                        -1
                    },
                );
            }
        }

        // Nothing repaints unless something changed, so an unattended run needs
        // a reason to redraw. Reuse the animated-icon cadence.
        let auto_period = if bench {
            Duration::ZERO
        } else {
            Duration::from_millis(timing::ICON_FRAME_MS as u64)
        };
        if auto && last_auto.elapsed() >= auto_period {
            selected = (selected + 1).rem_euclid(demo::rows(stack.last().unwrap().0).len() as i32);
            last_auto = Instant::now();
        }

        if sensor_poll.elapsed() >= Duration::from_secs(1) {
            sensor_poll = Instant::now();
            if idle.refresh_sensors() {
                link_scroll = apply_idle(&screen, &idle, link_scroll);
            }
        }
        // Started on the idle screen, kept under the deck, dropped anywhere else.
        match screen.get_screen() {
            Screen::Idle if power_live.is_none() => {
                power_live = Some(flipper_ui::watch::Watch::spawn(
                    "watch-power",
                    Duration::from_secs(1),
                    idle.power_mw,
                    flipper_ui::status::charger_power_mw,
                ));
            }
            Screen::Idle | Screen::Switcher => {}
            _ => power_live = None,
        }
        if let Some(power) = power_live.as_ref().filter(|w| w.take_dirty()) {
            idle.power_mw = power.get();
            link_scroll = apply_idle(&screen, &idle, link_scroll);
        }
        if link_poll.elapsed() >= Duration::from_secs(3) {
            link_poll = Instant::now();
            if idle.refresh_links() {
                link_scroll = apply_idle(&screen, &idle, link_scroll);
                eprintln!("links          {} interface(s)", idle.links.len());
            }
        }

        // Keep the selection inside the viewport. Navigation wraps, so jumping
        // from the last row to the first has to scroll all the way back.
        let visible = flipper_ui::theme::count::LIST_VISIBLE_ROWS;
        scroll = scroll.clamp(
            (selected - visible + 1).max(0),
            selected.min((demo::rows(stack.last().unwrap().0).len() as i32 - visible).max(0)),
        );

        screen.set_selected(selected);
        screen.set_scroll(scroll);
        let want_labels =
            demo::menu_labels(demo::rows(stack.last().unwrap().0).get(selected as usize).copied());
        if want_labels != menu_labels_shown {
            screen.set_menu_buttons(demo::labels(&want_labels));
            menu_labels_shown = want_labels;
        }
        // A dialog's press flash belongs to its own button, so the row underneath
        // must not fill at the same time.
        screen.set_pressed(press.row_pressed());
        screen.set_arrow_pressed(arrow.map_or(0, |(dir, _)| dir));
        // A notice whose time is up closes, though not while one of its buttons is
        // flashing: that press would then land on the screen underneath once the
        // dialog had gone.
        if notice.as_ref().is_some_and(|(_, until)| Instant::now() >= *until) && !press.showing() {
            if let Some((lines, _)) = notice.take() {
                if dialog.as_ref().is_some_and(|d| d.lines == lines) {
                    dialog = None;
                }
            }
        }
        // Only when the dialog actually changed.
        //
        // Handing Slint a freshly built model is a change even when its contents
        // are identical, so doing this every iteration marked the whole window
        // dirty every iteration and the panel repainted forever. On a static
        // screen that pinned the remote view at its frame cap and kept the SPI
        // bus busy for nothing. Setting a scalar property to the same value is
        // free, because Slint compares it; a model is not.
        // The switcher is part of the key: a dialog does not draw over the cards,
        // and closing the switcher has to put it back, which means the comparison
        // has to notice the switcher opening and closing.
        let covered = switcher.is_some();
        let dialog_key = (
            covered,
            dialog.as_ref().filter(|_| !covered).map(|d| (d.lines.clone(), d.left, d.right)),
        );
        if dialog_key != last_dialog {
            last_dialog = dialog_key;
            let notice =
                dialog.as_ref().filter(|d| !covered && matches!(d.act, DialogAct::Notice(_)));
            screen.set_text_page_icon(match notice.map(|d| &d.act) {
                Some(DialogAct::Notice(i)) => *i,
                _ => 0,
            });
            screen.set_text_page_title(notice.map_or("", |d| d.lines[0].as_str()).into());
            screen.set_text_page_body(
                notice.and_then(|d| d.lines.get(1)).map_or("", |l| l.as_str()).into(),
            );
            screen.set_modal_lines(slint::ModelRc::new(slint::VecModel::from(
                dialog
                    .as_ref()
                    .filter(|d| !covered && !matches!(d.act, DialogAct::Notice(_)))
                    .map(|d| {
                        d.lines
                            .iter()
                            .map(|l| slint::SharedString::from(l.as_str()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
            )));
            screen.set_modal_left(dialog.as_ref().map_or("", |d| d.left).into());
            screen.set_modal_right(dialog.as_ref().map_or("", |d| d.right).into());
        }
        // The USB-C question sits over any dialog, and the flash is its own.
        screen.set_modal_pressed_slot(if usb_ask.is_some() { -1 } else { press.dialog_slot() });
        screen.set_choice_pressed_slot(if usb_ask.is_some() { press.dialog_slot() } else { -1 });
        if usb_dirty {
            usb_dirty = false;
            match usb_ask.as_ref() {
                Some((choice, _)) => {
                    apply_choice(&screen, choice);
                    screen.set_choice_open(true);
                }
                None => {
                    screen.set_choice_open(false);
                    screen.set_choice_has_backdrop(false);
                }
            }
        }
        screen.set_detail_pressed_slot(if screen.get_screen() == Screen::Detail {
            press.soft_slot()
        } else {
            -1
        });
        screen.set_detail_row_pressed(screen.get_screen() == Screen::Detail && press.row_pressed());
        let on_modem = screen.get_screen() == Screen::Modem;
        screen.set_modem_pressed_slot(if on_modem { press.soft_slot() } else { -1 });
        screen.set_modem_pressed(on_modem && press.row_pressed());
        screen.set_idle_pressed_slot(press.soft_slot());
        screen.set_menu_pressed_slot(press.soft_slot());
        screen.set_app_pressed_slot(press.soft_slot());
        screen.set_kb_pressed_slot(press.soft_slot());
        // The strip's phase restarts whenever the selection moves. MenuLine.js
        // measures elapsed time from `_selectedAt`, not from a global clock, so the
        // first frame drawn after a row lights up is frame 1. Without the reset a
        // newly selected row can land on frame 0, which is what the unselected row
        // was already showing, and the motion is missed entirely.
        if selected != last_selected {
            last_selected = selected;
            tick = 0;
            icon_tick = Instant::now();
            screen.set_tick(tick);
        } else if icon_tick.elapsed() >= Duration::from_millis(timing::ICON_FRAME_MS as u64) {
            icon_tick = Instant::now();
            tick += 1;
            screen.set_tick(tick);
        }
        // Basic's dolphin: now and then a bubble, typed out while the mouth moves.
        // Leaving the home screen ends whatever the dolphin was saying, greeting included.
        if screen.get_screen() != Screen::Idle && !talk_fresh && screen.get_idle_talk() {
            let now = started.elapsed();
            talk.close(now.as_millis() as u64, now.as_nanos() as u64 / 1000);
            screen.set_idle_talk(false);
            screen.set_idle_mouth(false);
        }
        if screen.get_idle_mascot() && screen.get_screen() == Screen::Idle {
            let now = started.elapsed();
            // The first arrival on the home screen after start opens with a greeting.
            if talk_fresh {
                talk = flipper_ui::mascot::Talk::new(now.as_millis() as u64);
                talk_fresh = false;
            }
            let v = talk.tick(now.as_millis() as u64, now.as_nanos() as u64 / 1000);
            if v.shown && v.line != screen.get_idle_joke().as_str() {
                eprintln!("mascot         says {:?}", v.line);
            }
            if v.shown != screen.get_idle_talk()
                || v.line_typed.len() + v.sub_typed.len()
                    != (screen.get_idle_joke_typed().len() + screen.get_idle_joke_sub_typed().len())
                || v.mouth_open != screen.get_idle_mouth()
                || v.line != screen.get_idle_joke().as_str()
            {
                screen.set_idle_talk(v.shown);
                screen.set_idle_joke(v.line.into());
                screen.set_idle_joke_sub(v.sub.into());
                screen.set_idle_joke_typed(v.line_typed.into());
                screen.set_idle_joke_sub_typed(v.sub_typed.into());
                screen.set_idle_mouth(v.mouth_open);
            }
        }
        if screen.get_idle_anim() && screen.get_screen() == Screen::Idle {
            let frame = flipper_ui::anim::LINUX_HOME_SCREEN_ANIMATION
                .frame_at(started.elapsed().as_millis());
            if frame != screen.get_idle_anim_frame() {
                screen.set_idle_anim_frame(frame);
            }
        }
        slint::platform::update_timers_and_animations();

        // An app that has been started and has not drawn yet. Starting one costs about
        // a second for an interpreter with a runtime to mount and a drawing stack to
        // import, and the panel would otherwise sit on the screen it was opened from
        // with nothing to say it is working.
        #[cfg(feature = "wayland")]
        {
            let starting = wl_front.is_some() && !wl_drawn;
            if starting {
                // Phase from the launch, not from the process, so the first turn of
                // the spinner is the moment the app was asked for.
                let step = wl_since.elapsed().as_millis() / timing::SPIN_FRAME_MS.max(1) as u128;
                let frame = (step % flipper_ui::theme::metric::SPIN_FRAMES.max(1) as u128) as i32;
                if frame != app_spin {
                    app_spin = frame;
                    screen.set_app_spin(frame);
                    window.request_redraw();
                }
            }
            if starting != app_starting {
                app_starting = starting;
                screen.set_app_starting(starting);
                window.request_redraw();
            }
        }

        // Whose picture the panel is showing. An app that has drawn owns it, and our
        // own UI must not commit over it: the status line ticks once a second, which
        // is damage, which would put the Apps list on top of a running game for a
        // frame every second.
        #[cfg(feature = "wayland")]
        let app_owns_panel = wl_front.is_some()
            && wl_drawn
            && usb_ask.is_none()
            && !matches!(kb_for, KbFor::App { .. });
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
            app_frame_seen.clear();
        }
        if taking_back {
            window.request_redraw();
        }

        // Latency instrumentation: how long from a key being handled to the frame
        // that reflects it being handed to the sinks.
        let render_start = Instant::now();
        // Not drawn at all while an app owns the panel. Rendering our own scene took
        // about 9ms of every frame and went nowhere: the panel had the app's picture
        // and the browser view had the same. Slint paints the whole buffer whenever it
        // does render, and taking the panel back forces one, so nothing is lost.
        let damage = if app_owns_panel { None } else { render_into(&window, &mut frame) };
        render_total += render_start.elapsed();
        // Slint is told to treat every render as a new buffer, so `frame` is complete
        // whatever the damage says, and claiming all of it is honest.
        let damage = match (damage, taking_back) {
            (_, true) => Some(flipper_ui::Rect::new(0, 0, PANEL_W, PANEL_H)),
            (other, false) => other,
        };

        if let Some(damage) = damage {
            let commit_start = Instant::now();
            let composed = Frame::new(&frame, PANEL_W, PANEL_H);
            if let Some(sink) = sink.as_mut() {
                if !app_owns_panel {
                    sink.commit(composed, damage)?;
                }
            }
            #[cfg(feature = "wayland")]
            if let Some(tap) = rec_tap.as_mut().filter(|_| !app_owns_panel) {
                tap.frame(wl_front.as_deref(), &frame, PANEL_W, PANEL_H);
            }
            #[cfg(feature = "remote")]
            if let Some(view) = web.as_mut() {
                if !app_owns_panel {
                    view.commit(composed, damage)?;
                }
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
                match sink.as_ref() {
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
fn panel(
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

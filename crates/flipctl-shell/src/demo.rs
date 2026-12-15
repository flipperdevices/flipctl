//! The menus: their rows, and what each item opens.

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
                flipper_ui::settings::debug_mode() && flipper_ui::old_flipctl_loader::available()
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

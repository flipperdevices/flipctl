//! The menus: their rows, and what each item opens.

#[cfg(feature = "device")]
use crate::apps::{app_labels, app_rows, apply_app_list, apply_manager, MANAGER_TITLE};
#[cfg(feature = "device")]
use crate::detail;
#[cfg(feature = "device")]
use crate::dialog::{Dialog, DialogAct};
#[cfg(all(feature = "device", feature = "wayland"))]
use crate::hosted::BROWSER_BUNDLE;
#[cfg(feature = "device")]
use crate::panel::{Turn, EMPTY_BUTTONS};
#[cfg(feature = "device")]
use crate::screens::apply_boot;
#[cfg(feature = "device")]
use crate::wifi;
use flipper_ui::leds::Group;
use flipper_ui::net_leds::Param;
#[cfg(feature = "device")]
use flipper_ui::source::Source;
#[cfg(feature = "device")]
use flipper_ui::theme::timing;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
use flipper_ui::ui::{ListItem, Root};
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
#[cfg(feature = "device")]
use std::time::{Duration, Instant};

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
        Row { label: "App Manager", icon: 3, frames: 1, stat: Stat::None, act: Act::Manager },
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

/// Where the menus are: the levels walked into, and what the current one shows.
pub(crate) struct Nav {
    /// The menu navigation stack: one entry per level, holding that level's
    /// selection and scroll. Pushing a submenu starts it at the top, which is what
    /// the prototype does by constructing a fresh SubMenuScene; popping restores
    /// the parent's position, which it gets for free by keeping the scene object.
    pub(crate) stack: Vec<(&'static Menu, i32, i32)>,
    /// The top level's position, kept out of the stack while it is being edited so
    /// the hot path is not a Vec index. Written back on push, read back on pop.
    pub(crate) selected: i32,
    pub(crate) scroll: i32,
    /// The Network menu's `5G Modem` entries as last drawn, so a change in what
    /// ModemManager says redraws the menu only when an entry reads differently: the
    /// signal moving every few seconds is not one.
    pub(crate) modem_entries: Vec<flipper_ui::modem::Entry>,
    /// Which chevron of a selected toggle row is flashing, and until when.
    pub(crate) arrow: Option<(i32, std::time::Instant)>,
    /// The menu's soft key labels as last drawn, which follow the selected row.
    pub(crate) labels_shown: [&'static str; 5],
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// Back to the menu a screen was opened from, with that level's own crumb.
    ///
    /// Every screen that is not the menu leaves it the same way, and the trail has
    /// to come back with it: the main menu draws none and a submenu draws its own.
    pub(crate) fn menu_again(&mut self) {
        let menu = self.nav.stack.last().unwrap().0;
        apply_menu(&self.screen, menu, &self.net_now);
        self.screen.set_breadcrumb(menu_trail(menu).as_str().into());
        self.router.show(&self.screen, Screen::Menu);
    }

    /// Open one of the detail screens from the menu row under the cursor.
    pub(crate) fn open_detail(&mut self, which: Detail) {
        // A `5G Modem` entry opens its own modem.
        self.detail_page.live = Some(if which == Detail::Modem {
            detail::Live::modem(modem_key(
                &rows(self.nav.stack.last().unwrap().0),
                self.nav.selected,
            ))
        } else {
            detail::Live::open(which)
        });
        self.detail_page.parked = None;
        self.detail_page.offset = 0;
        self.detail_page.qr = false;
        // Build the rows now rather than waiting for the poller: its first fetch
        // can equal the value the watch started with, in which case it never
        // reports dirty and the previous screen's rows would stay.
        self.detail_page.dirty = true;
        self.detail_page.applying = detail::Applying::No;
        self.detail_page.apply_job = None;
        // Push the crumb so the trail reads "> Settings > Battery info", which is
        // what the prototype's stack-derived breadcrumb gives.
        self.nav.stack.last_mut().unwrap().1 = self.nav.selected;
        self.nav.stack.last_mut().unwrap().2 = self.nav.scroll;
        let trail = crumb(&self.nav.stack, which.title());
        self.screen.set_breadcrumb(trail.as_str().into());
        self.router.show(
            &self.screen,
            match which {
                Detail::Ethernet => Screen::Ethernet,
                Detail::Modem => Screen::Modem,
                _ => Screen::Detail,
            },
        );
        eprintln!("detail         {}", which.title());
    }

    /// Turn Debug Mode, which adds or drops rows above its own and in the main menu, so
    /// each level of the stack, the open one included, is pointed back at the row it
    /// had selected. The Debug Mode row and the System Update page both come here.
    pub(crate) fn set_debug(&mut self, on: bool) {
        let top = self.nav.stack.last_mut().unwrap();
        (top.1, top.2) = (self.nav.selected, self.nav.scroll);
        let held: Vec<_> = self
            .nav
            .stack
            .iter()
            .map(|(menu, sel, _)| rows(menu).get(*sel as usize).copied())
            .collect();
        if self.effects.allow(format!("save debug mode {on}")) {
            flipper_ui::settings::set_debug_mode(on);
        } else {
            flipper_ui::settings::hold_debug_mode(on);
        }
        eprintln!("settings       debug mode {}", if on { "on" } else { "off" });
        for ((menu, sel, scroll), row) in self.nav.stack.iter_mut().zip(held) {
            let Some(row) = row else { continue };
            if let Some(at) = rows(menu).iter().position(|r| std::ptr::eq(*r, row)) {
                let moved = at as i32 - *sel;
                *sel += moved;
                *scroll = (*scroll + moved).max(0);
            }
        }
        (_, self.nav.selected, self.nav.scroll) = *self.nav.stack.last().unwrap();
        apply_menu(&self.screen, self.nav.stack.last().unwrap().0, &self.net_now);
    }

    /// Flip a toggle row. Debug Mode adds or drops rows above it and in the main menu,
    /// so each level of the stack, the open one included, is pointed back at the row
    /// it had selected.
    pub(crate) fn toggle(&mut self, row: &Row) {
        match row.act {
            Act::DebugMode => self.set_debug(!flipper_ui::settings::debug_mode()),
            _ => {
                self.net.set_airplane(!self.net_now.airplane);
                // Back on, every modem starts its search afresh.
                if self.net_now.airplane && self.effects.allow("modem reset all") {
                    flipper_ui::modem_manager::reset_all_after(
                        flipper_ui::modem_manager::RADIO_SETTLE,
                    );
                }
            }
        }
    }

    /// The menu's keys, and the soft keys of whatever screen is left: the last
    /// stop for a key nothing above took.
    pub(crate) fn menu_key(
        &mut self,
        event: flipper_ui::KeyEvent,
        on_menu_now: bool,
        slot: Option<usize>,
        labelled_soft: bool,
    ) {
        let visible = rows(self.nav.stack.last().unwrap().0);
        let rows = visible.len() as i32;
        let Some(row) = visible.get(self.nav.selected as usize).copied() else {
            return;
        };
        let is_toggle = matches!(row.act, Act::Airplane | Act::DebugMode);
        let led = match row.act {
            Act::Led(group) => Some(group),
            _ => None,
        };
        let anim = match row.act {
            Act::Anim(p) => Some(p),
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
                if self.nav.stack.len() > 1 {
                    self.nav.stack.pop();
                    let (menu, sel, scr) = *self.nav.stack.last().unwrap();
                    self.nav.selected = sel;
                    self.nav.scroll = scr;
                    apply_menu(&self.screen, menu, &self.net_now);
                    eprintln!(
                        "menu           back to {}",
                        if menu.title.is_empty() { "main" } else { menu.title }
                    );
                } else {
                    self.router.show(&self.screen, Screen::Idle);
                    eprintln!("screen         idle");
                }
            }
            (true, FlipperKey::Down) => {
                self.nav.selected = (self.nav.selected + 1).rem_euclid(rows)
            }
            (true, FlipperKey::Up) => self.nav.selected = (self.nav.selected - 1).rem_euclid(rows),
            // Left and right adjust a toggle row and are ignored elsewhere.
            // The chevron flashes rather than the whole row: nothing is being
            // opened, so the selector must not fill.
            (true, FlipperKey::Left) | (true, FlipperKey::Right) if is_toggle => {
                self.toggle(row);
                self.nav.arrow = Some((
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
                    if next != now && self.effects.allow(format!("led {group:?} {next}")) {
                        flipper_ui::leds::set(group, next);
                        self.nav.arrow = Some((
                            if up { 2 } else { 1 },
                            Instant::now() + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                        ));
                        apply_menu(&self.screen, self.nav.stack.last().unwrap().0, &self.net_now);
                    }
                }
            }
            (true, FlipperKey::Ok) | (true, FlipperKey::Run) if led.is_some() => {}
            (true, FlipperKey::Left) | (true, FlipperKey::Right) if anim.is_some() => {
                let up = event.key == FlipperKey::Right;
                if self.effects.allow(format!("led animation {} step", anim.unwrap().label()))
                    && flipper_ui::net_leds::step(anim.unwrap(), up)
                {
                    self.nav.arrow = Some((
                        if up { 2 } else { 1 },
                        Instant::now() + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                    ));
                    apply_menu(&self.screen, self.nav.stack.last().unwrap().0, &self.net_now);
                }
            }
            (true, FlipperKey::Ok) if anim.is_some() => {}
            (true, FlipperKey::Run) if anim.is_some() => {
                self.press.soft(FlipperKey::Run, 4, Instant::now() + self.flash)
            }
            // A toggle flips on ok too, with no press flash and no scene
            // change, matching the onToggle branch in submenu.js.
            (true, FlipperKey::Ok) | (true, FlipperKey::Run) if is_toggle => self.toggle(row),
            (true, FlipperKey::Ok) | (true, FlipperKey::Run) => {
                // The 30ms flash comes first and the row acts when it ends,
                // so the inverted row is always drawn at least once.
                self.press.row(FlipperKey::Ok, Instant::now() + self.flash);
            }
            (_, FlipperKey::Ok) => self.press.row(FlipperKey::Ok, Instant::now() + self.flash),
            // A labelled soft key inverts first and acts when the flash ends.
            _ if labelled_soft => match slot {
                Some(i) => self.press.soft(event.key, i, Instant::now() + self.flash),
                None => self.press.row(event.key, Instant::now() + self.flash),
            },
            _ => {}
        }
    }

    /// Run on a light pattern's row, once it has flashed: show it on the LEDs.
    pub(crate) fn preview_act(&mut self) {
        let visible = rows(self.nav.stack.last().unwrap().0);
        if let Some(Act::Anim(p)) = visible.get(self.nav.selected as usize).map(|r| &r.act) {
            eprintln!("action         led preview {}", p.label());
            if self.effects.allow(format!("led preview {}", p.label())) {
                flipper_ui::net_leds::preview(*p);
            }
        }
    }

    /// Ok on a menu row, once it has flashed: do what the row says.
    pub(crate) fn menu_act(&mut self, kernels: flipper_ui::boot::Kernels) -> Turn {
        let visible = rows(self.nav.stack.last().unwrap().0);
        let Some(row) = visible.get(self.nav.selected as usize).copied() else {
            return Turn::Next;
        };
        match &row.act {
            Act::Sub(next) => {
                // A submenu the switcher tracks joins the stack, and
                // stays there: leaving it is not closing it, any more
                // than backing out of an app stops the app. Kill in the
                // switcher is what removes one.
                if is_card_menu(next) {
                    self.deck.recents.open(next.title, flipper_ui::switcher::Kind::Screen);
                }
                self.nav.stack.last_mut().unwrap().1 = self.nav.selected;
                self.nav.stack.last_mut().unwrap().2 = self.nav.scroll;
                self.nav.stack.push((next, 0, 0));
                self.nav.selected = 0;
                self.nav.scroll = 0;
                apply_menu(&self.screen, next, &self.net_now);
                eprintln!("menu           {}", next.title);
            }
            Act::Manager => {
                // A place a person settles into and comes back to, which
                // is what earns a card. It stays in the stack until Close
                // or Kill, the same as a tracked submenu.
                self.deck.recents.open(MANAGER_TITLE, flipper_ui::switcher::Kind::Screen);
                self.app_list.apps = flipper_ui::bundle::discover_all(&self.app_roots);
                self.app_list.dirty = true;
                self.mgr.install = false;
                self.mgr.selected = 0;
                self.mgr.scroll = 0;
                self.mgr.info = None;
                apply_manager(
                    &self.screen,
                    &self.app_list.apps,
                    &self.mgr.offers,
                    self.mgr.pickable,
                    self.mgr.install,
                    self.mgr.selected,
                    self.mgr.scroll,
                );
                self.router.show(&self.screen, Screen::Manager);
                self.press.cancel();
                eprintln!("screen         app manager");
            }
            Act::Apps => {
                // Read the folder again: a bundle copied onto the
                // device between two visits belongs in this list.
                let scan = Instant::now();
                self.app_list.apps = flipper_ui::bundle::discover_all(&self.app_roots);
                self.app_list.dirty = true;
                eprintln!(
                    "apps           {} found in {:.1}ms",
                    self.app_list.apps.len(),
                    scan.elapsed().as_secs_f32() * 1000.0
                );
                // Opened at the top, whatever folder was last looked in:
                // the list is entered from the menu, and arriving deep
                // inside it with no sign of where would read as a bug.
                self.app_list.path.clear();
                self.app_list.selected = 0;
                self.app_list.scroll = 0;
                let rows = app_rows(&self.app_list.apps, &self.app_list.path);
                apply_app_list(
                    &self.screen,
                    &app_labels(&self.app_list.apps, &rows, &self.app_list.path),
                    self.app_list.selected,
                    &EMPTY_BUTTONS,
                    self.app_list.scroll,
                    &self.app_list.path,
                );
                self.router.show(&self.screen, Screen::Apps);
                // `pressed` is shared by both lists, so a flash still
                // running here would land on whichever app row is
                // selected on arrival.
                self.press.cancel();
                eprintln!("screen         apps");
            }
            // The prototype blocks this row while airplane mode is on
            // and offers to turn it off, rather than opening a modem
            // whose radio is off.
            Act::Detail(Detail::Modem) if self.net_now.airplane => {
                self.modal.dialog = Some(Dialog {
                    lines: vec![
                        "To use 5G Modem you need".into(),
                        "to turn off Airplane Mode".into(),
                    ],
                    left: "Cancel",
                    right: "Turn Off",
                    act: DialogAct::ClearAirplane,
                });
            }
            Act::Detail(which) => self.open_detail(*which),
            // The Wi-Fi page, with its two pollers. They start here and
            // stop when the page is left, which is what wifi.js's
            // enter() and exit() do: a scan list and the saved profiles
            // are several nmcli processes a minute between them, and
            // nothing else on the device wants either.
            Act::Wifi => {
                self.wifi_page.live = Some(wifi::Live::open());
                self.wifi_page.selected = 0;
                self.wifi_page.modal = wifi::Modal::None;
                self.wifi_page.toast = None;
                self.wifi_page.dirty = true;
                self.nav.stack.last_mut().unwrap().1 = self.nav.selected;
                self.nav.stack.last_mut().unwrap().2 = self.nav.scroll;
                let trail = crumb(&self.nav.stack, "Wi-Fi");
                self.screen.set_breadcrumb(trail.as_str().into());
                self.router.show(&self.screen, Screen::Wifi);
                // `pressed` is shared, so a flash still running here
                // would land on whichever row is selected on arrival.
                self.press.cancel();
                eprintln!("screen         wi-fi");
            }
            // The boot menu arms and boots on threads of its own, so a test never
            // opens it.
            Act::Boot if self.effects.allow("boot menu") => {
                // The menu owns its own state, including the read it
                // starts here.
                //
                // No auto-start: this menu was opened by somebody
                // already using the machine, so there is nothing for a
                // timer to rescue and the only thing it could do is
                // take the session away from whoever opened it. The
                // standalone boot menu keeps it.
                let menu = flipper_ui::boot_menu::BootMenu::open(
                    flipper_ui::theme::count::BOOT_VISIBLE_ROWS,
                    flipper_ui::boot_menu::AutoStart::Off,
                    kernels,
                );
                apply_boot(&self.screen, &menu);
                self.boot_screen.menu = Some(menu);
                self.screen.set_breadcrumb("".into());
                self.router.show(&self.screen, Screen::Boot);
                eprintln!("screen         boot menu");
            }
            Act::Boot => {}
            Act::Reboot => {
                eprintln!("action         reboot");
                if self.effects.allow("reboot") {
                    flipper_ui::system::reboot();
                }
            }
            Act::Shutdown => {
                eprintln!("action         shutdown");
                if self.effects.allow("shutdown") {
                    flipper_ui::system::shutdown();
                }
            }
            // Nothing to draw while this happens: the handover stops
            // us, so the last frame on the panel is this menu until
            // cog takes over.
            Act::Flipctl2 => {
                eprintln!("action         flipctl2");
                if self.effects.allow("flipctl2") {
                    flipper_ui::old_flipctl_loader::start();
                }
            }
            // Say so rather than doing nothing: a row that swallows
            // the key looks like a bug.
            Act::Unported | Act::Profile => {
                self.modal.dialog = Some(Dialog {
                    lines: vec![label(row).into(), "Not implemented".into()],
                    left: "",
                    right: "",
                    act: DialogAct::Notice(row.icon),
                });
            }
            Act::UsbPower => {
                if let Some(port) = flipper_ui::usb_pd::Port::read() {
                    self.ask_usb_power(port);
                }
            }
            // Changed in place by the key itself, with no flash to wait out.
            Act::Airplane | Act::DebugMode | Act::Led(_) | Act::Anim(_) => {}
            Act::AnimReset => {
                if self.effects.allow("led animation defaults") {
                    flipper_ui::net_leds::reset();
                }
                eprintln!("action         led animation defaults");
                apply_menu(&self.screen, self.nav.stack.last().unwrap().0, &self.net_now);
            }
        }
        Turn::Carry
    }

    /// The Network menu's modem rows, when a modem came, went or changed.
    pub(crate) fn modem_rows_tick(&mut self) {
        if std::ptr::eq(self.nav.stack.last().unwrap().0, &NETWORK)
            && self.router.at() == Screen::Menu
        {
            let fresh = modem_entries();
            if fresh != self.nav.modem_entries {
                self.nav.modem_entries = fresh;
                apply_menu(&self.screen, &NETWORK, &self.net_now);
            }
        }
    }

    /// Radio state moved: the rows that read it, and a captive portal's sign-in.
    pub(crate) fn net_tick(&mut self) {
        if self.net.take_dirty() {
            #[cfg(feature = "wayland")]
            let was = self.net_now.portal;
            self.net_now = self.net.get();
            // Behind a captive portal: the Browser opens on the page that brings the
            // portal's sign-in up. Once each time a network turns out to be one, not on
            // every reading after, so closing it is not undone by the next recheck.
            // Nothing when it is not installed: there is no network to install it
            // over.
            #[cfg(feature = "wayland")]
            if self.net_now.portal && !was {
                self.app_list.apps = flipper_ui::bundle::discover_all(&self.app_roots);
                self.app_list.dirty = true;
                let browser = self
                    .app_list
                    .apps
                    .iter()
                    .position(|a| a.bundle.file_name().is_some_and(|f| f == BROWSER_BUNDLE));
                match browser {
                    Some(at) if can_host_apps() => {
                        let page = flipper_ui::net::portal_page();
                        eprintln!("net            behind a captive portal, opening {page}");
                        self.hosting.launch_args =
                            Some((self.app_list.apps[at].name.clone(), vec![page]));
                        let _ = self.open_app(at, "for a captive portal");
                    }
                    _ => {
                        eprintln!("net            behind a captive portal, and no Browser to open")
                    }
                }
            }
            apply_menu(&self.screen, self.nav.stack.last().unwrap().0, &self.net_now);
            // The settings modal puts Disconnect at the top only for the live
            // connection, and which one that is may be what just changed.
            if let wifi::Modal::Details(d) = &mut self.wifi_page.modal {
                d.active = self.net_now.wifi_connected && self.net_now.ssid == d.name;
            }
            self.wifi_page.dirty = true;
        }
    }

    /// The menu's scroll, selection and soft-key labels.
    pub(crate) fn menu_view_tick(&mut self) {
        let visible = flipper_ui::theme::count::LIST_VISIBLE_ROWS;
        self.nav.scroll = self.nav.scroll.clamp(
            (self.nav.selected - visible + 1).max(0),
            self.nav
                .selected
                .min((rows(self.nav.stack.last().unwrap().0).len() as i32 - visible).max(0)),
        );

        self.screen.set_selected(self.nav.selected);
        self.screen.set_scroll(self.nav.scroll);
        let want_labels = menu_labels(
            rows(self.nav.stack.last().unwrap().0).get(self.nav.selected as usize).copied(),
        );
        if want_labels != self.nav.labels_shown {
            self.screen.set_menu_buttons(labels(&want_labels));
            self.nav.labels_shown = want_labels;
        }
    }

    /// The Desktop card's HDMI line, while the card is up.
    pub(crate) fn hdmi_tick(&mut self) {
        match self.router.at() {
            Screen::Menu if self.screen.get_menu_head_card() => {
                let w = self.home.hdmi_live.get_or_insert_with(|| {
                    flipper_ui::watch::Watch::spawn(
                        "watch-hdmi",
                        Duration::from_secs(1),
                        String::new(),
                        hdmi_info,
                    )
                });
                if w.take_dirty() {
                    self.screen.set_menu_head_info(w.get().as_str().into());
                }
            }
            Screen::Switcher => {}
            _ => self.home.hdmi_live = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// Every menu, walked from the main one.
    fn all_menus() -> Vec<&'static Menu> {
        let mut out = vec![&MAIN];
        let mut at = 0;
        while at < out.len() {
            for row in out[at].rows {
                if let Act::Sub(next) = row.act {
                    if !out.iter().any(|m| std::ptr::eq(*m, next)) {
                        out.push(next);
                    }
                }
            }
            at += 1;
        }
        out
    }

    fn all_rows() -> impl Iterator<Item = &'static Row> {
        all_menus().into_iter().flat_map(|m| m.rows.iter())
    }

    /// list.slint's icon table: index to file.
    fn icon_table() -> std::collections::HashMap<i32, PathBuf> {
        let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("../flipper-ui/ui");
        let src = std::fs::read_to_string(ui.join("list.slint")).expect("list.slint");
        src.lines()
            .filter_map(|line| {
                let (_, rest) = line.split_once("i == ")?;
                let (n, rest) = rest.split_once(' ')?;
                let (_, rest) = rest.split_once("@image-url(\"")?;
                let (file, _) = rest.split_once('"')?;
                Some((n.parse().ok()?, ui.join(file)))
            })
            .collect()
    }

    fn png_size(path: &Path) -> (u32, u32) {
        let b = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let be = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
        (be(16), be(20))
    }

    /// Title Case, as the menus write it: every word capitalised but the short ones
    /// inside a label.
    fn title_case(label: &str) -> bool {
        const SMALL: [&str; 9] = ["a", "an", "and", "the", "of", "to", "in", "on", "for"];
        label.split(' ').enumerate().all(|(i, word)| match word.chars().next() {
            Some(c) if c.is_ascii_lowercase() => i > 0 && SMALL.contains(&word),
            _ => true,
        })
    }

    #[test]
    fn every_icon_is_in_the_table_and_its_frames_are_its_strip() {
        let table = icon_table();
        assert!(table.len() > 10, "list.slint's icon table did not parse");
        for row in all_rows().filter(|r| r.icon != 0) {
            let file = table
                .get(&row.icon)
                .unwrap_or_else(|| panic!("{}: icon {} is not in list.slint", row.label, row.icon));
            let (w, h) = png_size(file);
            assert_eq!(h % w, 0, "{} is not a strip of square frames", file.display());
            let strip = (h / w) as i32;
            assert!(
                row.frames == 1 || row.frames == strip,
                "{}: {} frames, the strip has {strip}",
                row.label,
                row.frames
            );
        }
    }

    #[test]
    fn labels_are_printable_ascii_in_title_case() {
        let titles = all_menus().into_iter().map(|m| m.title);
        let details = [
            Detail::System,
            Detail::Ethernet,
            Detail::Routing,
            Detail::Disk,
            Detail::Battery,
            Detail::Modem,
            Detail::Update,
            Detail::Profile,
            Detail::Revisions,
        ]
        .map(Detail::title);
        for label in all_rows().map(|r| r.label).chain(titles).chain(details) {
            assert!(label.bytes().all(|b| (32..127).contains(&b)), "{label:?} is not ASCII");
            assert!(title_case(label), "{label:?} is not Title Case");
        }
    }

    #[test]
    fn a_row_is_named_as_the_screen_it_opens() {
        for row in all_rows() {
            match row.act {
                Act::Sub(menu) => assert_eq!(row.label, menu.title),
                Act::Detail(detail) => assert_eq!(row.label, detail.title()),
                _ => {}
            }
        }
    }

    #[test]
    fn trails_walk_down_from_the_main_menu() {
        assert_eq!(menu_trail(&MAIN), "");
        assert_eq!(menu_trail(&NETWORK), "> Network");
        assert_eq!(menu_trail(&LEDS), "> Settings > Haptics & LEDs > LED Brightness");
        for menu in all_menus().into_iter().skip(1) {
            let trail = menu_trail(menu);
            assert!(trail.starts_with("> ") && trail.ends_with(menu.title), "{trail}");
        }
        let stack = [(&MAIN, 0, 0), (&SETTINGS, 5, 0), (&SYSTEM, 0, 0)];
        assert_eq!(crumb(&stack, "Disk Info"), "> Settings > System > Disk Info");
    }

    #[test]
    fn chevrons_follow_the_brackets() {
        assert_eq!(chevrons_of("< ON >"), (1, "ON".into()));
        assert_eq!(chevrons_of("< OFF >"), (1, "OFF".into()));
        assert_eq!(chevrons_of("< 50% >"), (2, "50%".into()));
        assert_eq!(chevrons_of("<>"), (0, "<>".into()));
        assert_eq!(chevrons_of("< >"), (0, "< >".into()));
        assert_eq!(chevrons_of("Connected"), (0, "Connected".into()));
    }

    #[test]
    fn only_an_animation_timing_offers_play() {
        let fade_in = LEDS.rows.iter().find(|r| matches!(r.act, Act::Anim(_))).unwrap();
        let link = LEDS.rows.iter().find(|r| matches!(r.act, Act::Led(_))).unwrap();
        assert_eq!(menu_labels(Some(fade_in))[4], "Play");
        assert_eq!(menu_labels(Some(link)), SOFT_LABELS);
        assert_eq!(menu_labels(None), SOFT_LABELS);
    }

    #[test]
    fn card_menus_are_found_by_their_titles() {
        for menu in [&NETWORK, &SETTINGS] {
            assert!(is_card_menu(menu));
            assert!(std::ptr::eq(card_menu(menu.title).unwrap(), menu));
        }
        assert!(!is_card_menu(&POWER));
        assert!(card_menu(POWER.title).is_none());
    }

    #[test]
    fn radio_rows_read_the_radio_state() {
        let net = |airplane, wifi_enabled, wifi_connected, ssid: &str| flipper_ui::net::Net {
            airplane,
            wifi_enabled,
            wifi_connected,
            ssid: ssid.into(),
            ..Default::default()
        };
        assert_eq!(row_status(&Stat::None, &net(false, true, true, "x")), "");
        assert_eq!(row_status(&Stat::Airplane, &net(true, false, false, "")), "< ON >");
        assert_eq!(row_status(&Stat::Airplane, &net(false, true, false, "")), "< OFF >");
        assert_eq!(row_status(&Stat::Wifi, &net(false, false, false, "")), "OFF");
        assert_eq!(row_status(&Stat::Wifi, &net(false, true, false, "")), "Not connected");
        assert_eq!(row_status(&Stat::Wifi, &net(false, true, true, "")), "Connected");
        assert_eq!(row_status(&Stat::Wifi, &net(false, true, true, "Home")), "Home");
    }
}

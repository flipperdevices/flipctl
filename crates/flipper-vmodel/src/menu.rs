//! The menus' view model: their tables, the levels walked into, and what a key
//! or a row asks for.
//!
//! What the menus read from the machine comes through [`Machine`], so a test can
//! say what the machine has. Nothing here draws or knows what draws it.

use crate::screen::{Ask, Effect, Outcome, Place};
use flipper_data::leds::Group;
use flipper_data::net::Net;
use flipper_data::net_leds::Param;
use flipper_gfx::key::{FlipperKey, KeyEvent};

/// What activating a row does.
///
/// The prototype expresses this as a factory function per row that returns a
/// scene, plus `onToggle` for rows that flip a value instead. The set of
/// things a factory can do is small and closed, so here it is an enum.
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
/// These are the ones it actually uses, named so the value can be computed
/// from live state when the view is built.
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
    /// one entry per modem: `rows` repeats it and the view names each.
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

/// Settings in the MCU's categories, from the design. Display and About have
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

/// What the menus read from the machine.
pub trait Machine {
    /// There are profiles to boot into.
    fn boot(&self) -> bool;
    /// There is a compositor to host an app in.
    fn apps(&self) -> bool;
    /// The flipctl2 prototype is installed.
    fn flipctl2(&self) -> bool;
    /// The MCU's LEDs answer.
    fn leds(&self) -> bool;
    fn debug(&self) -> bool;
    /// The booted profile's kind: "desktop", "media", "router", "basic" or other.
    fn profile_kind(&self) -> &'static str;
    /// The Network menu's `5G Modem` entries.
    fn modems(&self) -> Vec<crate::modem::Entry>;
    fn ethernet(&self) -> flipper_data::status::Ethernet;
    /// The capability set the USB-C port offers, short, or empty when it powers
    /// nothing.
    fn usb_power(&self) -> String;
    fn led(&self, group: Group) -> Option<u8>;
    /// An animation timing: milliseconds, or percent for the floor.
    fn anim(&self, p: Param) -> u32;
    /// Whether an animation timing is at its lowest and at its highest.
    fn anim_ends(&self, p: Param) -> (bool, bool);
}

/// What a row is called. The profile's own row takes the booted profile's kind,
/// which a clone or a kept build shares with the profile it came from; one of no
/// kind keeps the row's own label, as the prototype's menu.js does.
pub fn label(row: &Row, m: &dyn Machine) -> &'static str {
    if !matches!(row.act, Act::Profile) {
        return row.label;
    }
    match m.profile_kind() {
        "media" => "TV Media Box",
        "router" => "Router",
        "basic" => "Basic",
        _ => row.label,
    }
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
pub fn rows(menu: &'static Menu, m: &dyn Machine) -> Vec<&'static Row> {
    let modems = || m.modems().len();
    menu.rows
        .iter()
        .filter(|r| match r.act {
            Act::Boot => m.boot(),
            // Basic has nothing of its own to open there
            Act::Profile => m.profile_kind() != "basic",
            Act::Apps | Act::Manager => m.apps(),
            Act::Flipctl2 => m.debug() && m.flipctl2(),
            Act::Sub(sub) if std::ptr::eq(sub, &LEDS) || std::ptr::eq(sub, &HAPTICS) => m.leds(),
            Act::Anim(_)
            | Act::AnimReset
            | Act::Reboot
            | Act::Shutdown
            | Act::Detail(Detail::Update) => m.debug(),
            _ => true,
        })
        .flat_map(|r| {
            std::iter::repeat_n(r, if matches!(r.stat, Stat::Modem) { modems() } else { 1 })
        })
        .collect()
}

/// The status string for a row, given the current radio state.
///
/// Transcribed from the `statusProvider` closures in networkMenu.
pub fn row_status(stat: &Stat, net: &Net, m: &dyn Machine) -> String {
    let toggle = |on: bool| if on { "< ON >" } else { "< OFF >" }.to_string();
    match stat {
        Stat::None => String::new(),
        // MenuLine keys its chevron layout off this exact string.
        Stat::Airplane => toggle(net.airplane),
        Stat::DebugMode => toggle(m.debug()),
        Stat::Ethernet => match m.ethernet() {
            flipper_data::status::Ethernet::Real => "Connected".into(),
            flipper_data::status::Ethernet::Usb => "Connected (USB)".into(),
            flipper_data::status::Ethernet::Down => "Not connected".into(),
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
        // Each entry's own, from the view.
        Stat::Modem => String::new(),
        Stat::UsbPower => m.usb_power(),
        Stat::Led(group) => {
            m.led(*group).map(|v| format!("< {} >", led_label(v))).unwrap_or_default()
        }
        Stat::Anim(p) => format!("< {} >", anim_label(*p, m.anim(*p))),
    }
}

/// How an animation timing reads on screen.
pub fn anim_label(p: Param, value: u32) -> String {
    match p {
        Param::Floor => format!("{value}%"),
        _ => format!("{:.1}s", value as f32 / 1000.0),
    }
}

/// How an LED group's setting reads on screen.
pub fn led_label(raw: u8) -> String {
    if raw == 0 {
        "Off".into()
    } else {
        format!("{}%", flipper_data::leds::percent(raw))
    }
}

/// Whether a row's value is at the start or the end of its range, where the
/// chevron pointing past it goes out.
fn row_ends(stat: &Stat, m: &dyn Machine) -> (bool, bool) {
    match stat {
        Stat::Led(group) => match m.led(*group) {
            Some(v) => (v == 0, v == u8::MAX),
            None => (false, false),
        },
        Stat::Anim(p) => m.anim_ends(*p),
        _ => (false, false),
    }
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

/// One level walked into: the menu, and its selection and scroll.
pub type Level = (&'static Menu, i32, i32);

/// The breadcrumb for a screen opened from a menu stack, e.g.
/// "> Settings > Battery info".
///
/// SubMenuScene derives its trail from the scene stack rather than storing it,
/// so a nested screen shows the whole path it was reached by.
pub fn crumb(stack: &[Level], leaf: &str) -> String {
    let mut parts: Vec<&str> =
        stack.iter().map(|(m, _, _)| m.title).filter(|t| !t.is_empty()).collect();
    parts.push(leaf);
    format!("> {}", parts.join(" > "))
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

/// One menu row as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub label: &'static str,
    /// The port a `5G Modem` entry among several is in, drawn after the label.
    pub tag: String,
    pub status: String,
    pub icon: i32,
    pub frames: i32,
    /// See [`chevrons_of`].
    pub chevrons: i32,
    pub value: String,
    pub at_start: bool,
    pub at_end: bool,
}

/// What the menu shows.
#[derive(Debug)]
pub struct MenuView {
    pub items: Vec<Item>,
    /// "> Settings > Power", or empty on the main menu.
    pub trail: String,
    /// Desktop's row heads the main menu as a card.
    pub head_card: bool,
    pub selected: i32,
    pub scroll: i32,
    pub labels: [&'static str; 5],
}

/// Where the rows a key moved past ended up after the rows themselves moved.
pub struct Held(Vec<Option<&'static Row>>);

/// Where the menus are: the levels walked into, and what the current one shows.
pub struct Nav {
    /// The menu navigation stack: one entry per level, holding that level's
    /// selection and scroll. Pushing a submenu starts it at the top, which is what
    /// the prototype does by constructing a fresh SubMenuScene; popping restores
    /// the parent's position, which it gets for free by keeping the scene object.
    pub stack: Vec<Level>,
    /// The top level's position, kept out of the stack while it is being edited so
    /// the hot path is not a Vec index. Written back on push, read back on pop.
    pub selected: i32,
    pub scroll: i32,
    dirty: bool,
}

impl Default for Nav {
    fn default() -> Self {
        Self::at(&MAIN)
    }
}

impl Nav {
    /// The main menu with `menu` opened over it, or the main menu alone.
    pub fn at(menu: &'static Menu) -> Self {
        let mut stack = vec![(&MAIN, 0, 0)];
        if !std::ptr::eq(menu, &MAIN) {
            stack.push((menu, 0, 0));
        }
        Self { stack, selected: 0, scroll: 0, dirty: true }
    }

    /// The level on screen.
    pub fn menu(&self) -> &'static Menu {
        self.stack.last().unwrap().0
    }

    pub fn rows(&self, m: &dyn Machine) -> Vec<&'static Row> {
        rows(self.menu(), m)
    }

    /// The row under the cursor.
    pub fn row(&self, m: &dyn Machine) -> Option<&'static Row> {
        self.rows(m).get(self.selected as usize).copied()
    }

    /// Draw it again, as when what a status reads has moved.
    pub fn redraw(&mut self) {
        self.dirty = true;
    }

    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// The trail of a screen opened from here, named `leaf`.
    pub fn crumb(&self, leaf: &str) -> String {
        crumb(&self.stack, leaf)
    }

    /// Keep the cursor where it is in the stack, as a screen opens over it.
    pub fn leave(&mut self) {
        let top = self.stack.last_mut().unwrap();
        (top.1, top.2) = (self.selected, self.scroll);
    }

    /// Walk into a submenu, at its top.
    pub fn push(&mut self, menu: &'static Menu) {
        self.leave();
        self.stack.push((menu, 0, 0));
        (self.selected, self.scroll) = (0, 0);
        self.dirty = true;
    }

    /// Back out one level, to where it was left. False at the main menu.
    pub fn pop(&mut self) -> bool {
        if self.stack.len() < 2 {
            return false;
        }
        self.stack.pop();
        (_, self.selected, self.scroll) = *self.stack.last().unwrap();
        self.dirty = true;
        true
    }

    /// Back to the main menu, where it was left.
    pub fn home(&mut self) {
        self.stack.truncate(1);
        (_, self.selected, self.scroll) = self.stack[0];
        self.dirty = true;
    }

    /// Straight to `menu` over the main menu, as its card leads, so the trail
    /// reads as it would have if it had been walked to.
    pub fn card(&mut self, menu: &'static Menu) {
        self.stack.truncate(1);
        self.stack.push((menu, 0, 0));
        (self.selected, self.scroll) = (0, 0);
        self.dirty = true;
    }

    /// Which modem the `5G Modem` entry under the cursor opens: its port name, or
    /// empty when there is no modem. Counted among the `5G Modem` entries above
    /// it, the order the view names them in.
    pub fn modem_key(&self, m: &dyn Machine) -> String {
        let nth = self
            .rows(m)
            .iter()
            .take(self.selected.max(0) as usize)
            .filter(|r| matches!(r.stat, Stat::Modem))
            .count();
        m.modems().get(nth).map(|e| e.key.clone()).unwrap_or_default()
    }

    /// The row under the cursor on every level, before something that adds or
    /// drops rows.
    pub fn hold(&mut self, m: &dyn Machine) -> Held {
        self.leave();
        Held(
            self.stack
                .iter()
                .map(|(menu, sel, _)| rows(menu, m).get(*sel as usize).copied())
                .collect(),
        )
    }

    /// Each level pointed back at the row it had selected, after the rows moved.
    pub fn restore(&mut self, m: &dyn Machine, held: Held) {
        for ((menu, sel, scroll), row) in self.stack.iter_mut().zip(held.0) {
            let Some(row) = row else { continue };
            if let Some(at) = rows(menu, m).iter().position(|r| std::ptr::eq(*r, row)) {
                let moved = at as i32 - *sel;
                *sel += moved;
                *scroll = (*scroll + moved).max(0);
            }
        }
        (_, self.selected, self.scroll) = *self.stack.last().unwrap();
        self.dirty = true;
    }

    /// Keep the selection inside the viewport. Navigation wraps, so jumping from
    /// the last row to the first has to scroll all the way back.
    pub fn clamp(&mut self, m: &dyn Machine) {
        let visible = flipper_gfx::theme::count::LIST_VISIBLE_ROWS;
        let total = self.rows(m).len() as i32;
        self.scroll = self.scroll.clamp(
            (self.selected - visible + 1).max(0),
            self.selected.min((total - visible).max(0)),
        );
    }

    /// One row down, wrapping: the unattended run's step.
    pub fn step(&mut self, m: &dyn Machine) {
        self.selected = (self.selected + 1).rem_euclid(self.rows(m).len().max(1) as i32);
    }

    /// A key on the menu. `None` for one the menu has no use for.
    pub fn key(&mut self, event: KeyEvent, m: &dyn Machine, net: &Net) -> Option<Vec<Outcome>> {
        let visible = self.rows(m);
        let count = visible.len() as i32;
        let Some(row) = visible.get(self.selected as usize).copied() else {
            return Some(Vec::new());
        };
        let toggle = match row.act {
            Act::Airplane => Some(Effect::Airplane(!net.airplane)),
            Act::DebugMode => Some(Effect::DebugMode(!m.debug())),
            _ => None,
        };
        let side = matches!(event.key, FlipperKey::Left | FlipperKey::Right);
        let up = event.key == FlipperKey::Right;
        let chevron = Outcome::Chevron(if up { 2 } else { 1 });
        let ok = matches!(event.key, FlipperKey::Ok | FlipperKey::Run);
        let out = match (&row.act, event.key) {
            // Back leaves the menu rather than the program: the menu is not
            // the root screen any more. Inside a submenu it pops one level,
            // which is what SubMenuScene returns 'pop' for.
            //
            // No panel key quits. This runs as a service, so a button that
            // kills the UI is a footgun: `esc` used to exit, which meant one
            // press of the leftmost soft key took the whole screen down.
            // systemctl stop, or --frames, ends it instead.
            (_, FlipperKey::Back | FlipperKey::Escape) => {
                if self.pop() {
                    let title = self.menu().title;
                    eprintln!(
                        "menu           back to {}",
                        if title.is_empty() { "main" } else { title }
                    );
                    vec![]
                } else {
                    vec![Outcome::Open(Place::Idle)]
                }
            }
            (_, FlipperKey::Down) => {
                self.selected = (self.selected + 1).rem_euclid(count);
                vec![]
            }
            (_, FlipperKey::Up) => {
                self.selected = (self.selected - 1).rem_euclid(count);
                vec![]
            }
            // Left and right adjust a toggle row and are ignored elsewhere.
            // The chevron flashes rather than the whole row: nothing is being
            // opened, so the selector must not fill.
            (Act::Airplane | Act::DebugMode, _) if side => {
                vec![Outcome::Do(toggle.unwrap()), chevron]
            }
            // An LED group steps through leds::STEPS. The chevron flashes only when
            // the value moved: at an end that chevron is not drawn.
            (Act::Led(group), _) if side => match m.led(*group) {
                Some(now) if flipper_data::leds::step(now, up) != now => {
                    self.dirty = true;
                    let value = flipper_data::leds::step(now, up);
                    vec![Outcome::Do(Effect::Led { group: *group, value }), chevron]
                }
                _ => vec![],
            },
            (Act::Led(_), _) if ok => vec![],
            (Act::Anim(p), _) if side => {
                let (low, high) = m.anim_ends(*p);
                if (up && high) || (!up && low) {
                    vec![]
                } else {
                    self.dirty = true;
                    vec![Outcome::Do(Effect::AnimStep { param: *p, up }), chevron]
                }
            }
            (Act::Anim(_), FlipperKey::Ok) => vec![],
            (Act::Anim(_), FlipperKey::Run) => vec![Outcome::FlashSoft(FlipperKey::Run, 4)],
            // A toggle flips on ok too, with no press flash and no scene
            // change, matching the onToggle branch in submenu.js.
            (Act::Airplane | Act::DebugMode, _) if ok => vec![Outcome::Do(toggle.unwrap())],
            // The flash comes first and the row acts when it ends, so the
            // inverted row is always drawn at least once.
            (_, _) if ok => vec![Outcome::Flash(FlipperKey::Ok)],
            _ => return None,
        };
        Some(out)
    }

    /// Play on a light pattern's row, once it has flashed: show it on the LEDs.
    pub fn preview(&self, m: &dyn Machine) -> Vec<Outcome> {
        match self.row(m).map(|r| &r.act) {
            Some(Act::Anim(p)) => vec![Outcome::Do(Effect::AnimPreview(*p))],
            _ => vec![],
        }
    }

    /// Ok on a row, once it has flashed: what the row says. `None` with no row
    /// under the cursor.
    pub fn act(&mut self, m: &dyn Machine, net: &Net) -> Option<Vec<Outcome>> {
        let row = self.row(m)?;
        let out = match &row.act {
            Act::Sub(next) => {
                self.push(next);
                eprintln!("menu           {}", next.title);
                // A submenu the switcher tracks joins the stack, and stays
                // there: leaving it is not closing it, any more than backing out
                // of an app stops the app. Kill in the switcher is what removes
                // one.
                if is_card_menu(next) {
                    vec![Outcome::Card(next.title)]
                } else {
                    vec![]
                }
            }
            Act::Manager => vec![Outcome::Open(Place::Manager)],
            Act::Apps => vec![Outcome::Open(Place::Apps)],
            // The prototype blocks this row while airplane mode is on and offers
            // to turn it off, rather than opening a modem whose radio is off.
            Act::Detail(Detail::Modem) if net.airplane => vec![Outcome::Ask(Ask::ClearAirplane)],
            Act::Detail(which) => vec![Outcome::Open(Place::Detail(*which))],
            Act::Wifi => vec![Outcome::Open(Place::Wifi)],
            Act::Boot => vec![Outcome::Open(Place::Boot)],
            Act::Reboot => vec![Outcome::Do(Effect::Reboot)],
            Act::Shutdown => vec![Outcome::Do(Effect::Shutdown)],
            // Nothing to draw while this happens: the handover stops us, so the
            // last frame on the panel is this menu until cog takes over.
            Act::Flipctl2 => vec![Outcome::Do(Effect::Flipctl2)],
            // Say so rather than doing nothing: a row that swallows the key
            // looks like a bug.
            Act::Unported | Act::Profile => vec![Outcome::Notice {
                lines: vec![label(row, m).into(), "Not implemented".into()],
                icon: row.icon,
            }],
            Act::UsbPower => vec![Outcome::Ask(Ask::UsbPower)],
            // Changed in place by the key itself, with no flash to wait out.
            Act::Airplane | Act::DebugMode | Act::Led(_) | Act::Anim(_) => vec![],
            Act::AnimReset => {
                self.dirty = true;
                vec![Outcome::Do(Effect::AnimReset)]
            }
        };
        Some(out)
    }

    /// What the menu shows.
    pub fn view(&self, m: &dyn Machine, net: &Net) -> MenuView {
        let menu = self.menu();
        let visible = rows(menu, m);
        let modems = m.modems();
        let mut nth_modem = 0;
        let scrolls = visible.len() > flipper_gfx::theme::count::LIST_VISIBLE_ROWS as usize;
        let items = visible
            .iter()
            .map(|r| {
                // A menu row is a place, not an app: nothing runs it, so the tag
                // is empty, except on a `5G Modem` entry among several, where it
                // says which port the modem is in.
                let (tag, status) = if matches!(r.stat, Stat::Modem) {
                    nth_modem += 1;
                    let (tag, status) = modems
                        .get(nth_modem - 1)
                        .map(|e| (e.tag.clone(), e.status.clone()))
                        .unwrap_or_default();
                    // Airplane Mode is what blocks the row, so it says that first.
                    (tag, if net.airplane { "Airplane Mode".into() } else { status })
                } else {
                    (String::new(), row_status(&r.stat, net, m))
                };
                let (chevrons, value) = chevrons_of(&status);
                let (at_start, at_end) = row_ends(&r.stat, m);
                let status = if chevrons == 0 {
                    let room =
                        crate::layout::menu_status_room(label(r, m), &tag, r.icon > 0, scrolls);
                    crate::layout::menu_status(&status, room)
                } else {
                    status
                };
                Item {
                    label: label(r, m),
                    tag,
                    status,
                    icon: r.icon,
                    frames: r.frames,
                    chevrons,
                    value,
                    at_start,
                    at_end,
                }
            })
            .collect();
        MenuView {
            items,
            // The main menu's is empty, which is also how MenuBody knows to use
            // the higher container anchor and draw no trail.
            trail: menu_trail(menu),
            head_card: std::ptr::eq(menu, &MAIN)
                && m.profile_kind() == "desktop"
                && visible.first().is_some_and(|r| matches!(r.act, Act::Profile)),
            selected: self.selected,
            scroll: self.scroll,
            labels: menu_labels(visible.get(self.selected as usize).copied()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_led_setting_reads_as_its_percentage() {
        use flipper_data::leds::step;
        assert_eq!(led_label(0), "Off");
        assert_eq!(led_label(140), "55%");
        assert_eq!(led_label(step(140, true)), "60%");
        assert_eq!(led_label(255), "100%");
    }

    #[test]
    fn an_animation_timing_reads_in_seconds_or_percent() {
        assert_eq!(anim_label(Param::Breathe, 2500), "2.5s");
        assert_eq!(anim_label(Param::Floor, 50), "50%");
    }
    use crate::modem::Entry;

    /// A machine that has what a test says.
    struct Fake {
        debug: bool,
        apps: bool,
        kind: &'static str,
        modems: Vec<Entry>,
        led: Option<u8>,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self { debug: false, apps: true, kind: "desktop", modems: vec![modem("")], led: None }
        }
    }

    fn modem(tag: &str) -> Entry {
        Entry { key: tag.to_lowercase(), tag: tag.into(), status: "Searching".into() }
    }

    impl Machine for Fake {
        fn boot(&self) -> bool {
            true
        }
        fn apps(&self) -> bool {
            self.apps
        }
        fn flipctl2(&self) -> bool {
            true
        }
        fn leds(&self) -> bool {
            true
        }
        fn debug(&self) -> bool {
            self.debug
        }
        fn profile_kind(&self) -> &'static str {
            self.kind
        }
        fn modems(&self) -> Vec<Entry> {
            self.modems.clone()
        }
        fn ethernet(&self) -> flipper_data::status::Ethernet {
            flipper_data::status::Ethernet::Down
        }
        fn usb_power(&self) -> String {
            String::new()
        }
        fn led(&self, _: Group) -> Option<u8> {
            self.led
        }
        fn anim(&self, _: Param) -> u32 {
            1000
        }
        fn anim_ends(&self, _: Param) -> (bool, bool) {
            (false, true)
        }
    }

    fn press(key: FlipperKey) -> KeyEvent {
        KeyEvent { key, down: true }
    }

    fn labels(nav: &Nav, m: &dyn Machine) -> Vec<&'static str> {
        nav.rows(m).iter().map(|r| label(r, m)).collect()
    }

    /// Down until the row called `name` is under the cursor.
    fn select(nav: &mut Nav, m: &dyn Machine, name: &str) {
        let at = labels(nav, m).iter().position(|l| *l == name).unwrap();
        nav.selected = at as i32;
    }

    #[test]
    fn rows_are_what_the_machine_has() {
        let m = Fake { apps: false, kind: "basic", ..Default::default() };
        assert_eq!(labels(&Nav::default(), &m), ["Files", "Network", "Settings"]);
        let m = Fake { debug: true, ..Default::default() };
        assert_eq!(
            labels(&Nav::default(), &m),
            ["Desktop Computer", "Apps", "Files", "Network", "Testing", "Settings"]
        );
        let system = labels(&Nav::at(&SYSTEM), &Fake::default());
        assert!(!system.contains(&"Reboot") && !system.contains(&"Reinstall Flipper OS"));
    }

    #[test]
    fn a_modem_row_per_modem() {
        let m = Fake { modems: vec![modem("M.2"), modem("USB")], ..Default::default() };
        let mut nav = Nav::at(&NETWORK);
        let view = nav.view(&m, &Net::default());
        let tags: Vec<_> = view.items.iter().map(|i| i.tag.as_str()).collect();
        assert_eq!(tags, ["", "", "M.2", "USB", "", ""]);
        nav.selected = 3;
        assert_eq!(nav.modem_key(&m), "usb");
        let off = Net { airplane: true, ..Default::default() };
        assert_eq!(nav.view(&m, &off).items[2].status, "Airplane Mode");
    }

    #[test]
    fn back_pops_to_where_the_level_was_left_then_goes_home() {
        let m = Fake::default();
        let net = Net::default();
        let mut nav = Nav::default();
        select(&mut nav, &m, "Network");
        assert!(nav.act(&m, &net).unwrap() == vec![Outcome::Card("Network")]);
        assert_eq!(nav.menu().title, "Network");
        assert_eq!(nav.selected, 0);
        assert!(nav.key(press(FlipperKey::Back), &m, &net).unwrap().is_empty());
        assert_eq!(nav.menu().title, "");
        assert_eq!(label(nav.row(&m).unwrap(), &m), "Network");
        assert_eq!(
            nav.key(press(FlipperKey::Back), &m, &net).unwrap(),
            vec![Outcome::Open(Place::Idle)]
        );
    }

    #[test]
    fn only_a_tracked_menu_is_a_card() {
        let m = Fake::default();
        let mut nav = Nav::at(&SETTINGS);
        select(&mut nav, &m, "Power");
        assert!(nav.act(&m, &Net::default()).unwrap().is_empty());
        assert_eq!(nav.crumb("Battery Info"), "> Settings > Power > Battery Info");
    }

    #[test]
    fn a_toggle_flips_on_the_spot() {
        let m = Fake::default();
        let net = Net::default();
        let mut nav = Nav::at(&NETWORK);
        assert_eq!(
            nav.key(press(FlipperKey::Left), &m, &net).unwrap(),
            vec![Outcome::Do(Effect::Airplane(true)), Outcome::Chevron(1)]
        );
        assert_eq!(
            nav.key(press(FlipperKey::Ok), &m, &net).unwrap(),
            vec![Outcome::Do(Effect::Airplane(true))]
        );
        select(&mut nav, &m, "Wi-Fi");
        assert_eq!(nav.key(press(FlipperKey::Left), &m, &net), None);
        assert_eq!(
            nav.key(press(FlipperKey::Ok), &m, &net).unwrap(),
            vec![Outcome::Flash(FlipperKey::Ok)]
        );
        assert_eq!(nav.act(&m, &net).unwrap(), vec![Outcome::Open(Place::Wifi)]);
    }

    #[test]
    fn a_led_steps_until_its_end() {
        let net = Net::default();
        let mut nav = Nav::at(&LEDS);
        let full = Fake { led: Some(u8::MAX), ..Default::default() };
        assert!(nav.key(press(FlipperKey::Right), &full, &net).unwrap().is_empty());
        let out = nav.key(press(FlipperKey::Left), &full, &net).unwrap();
        assert!(
            matches!(&out[..], [Outcome::Do(Effect::Led { value, .. }), Outcome::Chevron(1)] if *value < u8::MAX),
            "{out:?}"
        );
        let view = nav.view(&full, &net);
        assert_eq!((view.items[0].chevrons, view.items[0].at_end), (2, true));
    }

    #[test]
    fn an_animation_timing_plays_from_its_soft_key() {
        let m = Fake { debug: true, ..Default::default() };
        let net = Net::default();
        let mut nav = Nav::at(&LEDS);
        select(&mut nav, &m, "Breathe");
        assert_eq!(nav.view(&m, &net).labels[4], "Play");
        assert!(nav.key(press(FlipperKey::Right), &m, &net).unwrap().is_empty());
        assert_eq!(
            nav.key(press(FlipperKey::Run), &m, &net).unwrap(),
            vec![Outcome::FlashSoft(FlipperKey::Run, 4)]
        );
        assert_eq!(nav.preview(&m), vec![Outcome::Do(Effect::AnimPreview(Param::Breathe))]);
    }

    #[test]
    fn the_modem_asks_for_the_radio_first() {
        let m = Fake::default();
        let mut nav = Nav::at(&NETWORK);
        select(&mut nav, &m, "5G Modem");
        let off = Net { airplane: true, ..Default::default() };
        assert_eq!(nav.act(&m, &off).unwrap(), vec![Outcome::Ask(Ask::ClearAirplane)]);
        assert_eq!(
            nav.act(&m, &Net::default()).unwrap(),
            vec![Outcome::Open(Place::Detail(Detail::Modem))]
        );
    }

    #[test]
    fn debug_mode_keeps_every_level_on_its_row() {
        let off = Fake::default();
        let on = Fake { debug: true, ..Default::default() };
        let mut nav = Nav::default();
        select(&mut nav, &off, "Settings");
        nav.push(&SYSTEM);
        select(&mut nav, &off, "Debug Mode");
        let held = nav.hold(&off);
        nav.restore(&on, held);
        assert_eq!(label(nav.row(&on).unwrap(), &on), "Debug Mode");
        nav.pop();
        assert_eq!(label(nav.row(&on).unwrap(), &on), "Settings");
    }

    #[test]
    fn a_card_opens_its_menu_at_the_top_over_the_main_menu() {
        let m = Fake::default();
        let mut nav = Nav::default();
        select(&mut nav, &m, "Settings");
        nav.leave();
        nav.push(&SETTINGS);
        nav.selected = 3;
        nav.card(&NETWORK);
        assert_eq!((nav.stack.len(), nav.menu().title, nav.selected), (2, "Network", 0));
        nav.pop();
        assert_eq!(label(nav.row(&m).unwrap(), &m), "Settings");
    }

    #[test]
    fn the_desktop_card_heads_only_a_desktop_main_menu() {
        let net = Net::default();
        assert!(Nav::default().view(&Fake::default(), &net).head_card);
        let tv = Fake { kind: "media", ..Default::default() };
        let view = Nav::default().view(&tv, &net);
        assert!(!view.head_card);
        assert_eq!(view.items[0].label, "TV Media Box");
        assert!(!Nav::at(&NETWORK).view(&Fake::default(), &net).head_card);
    }
}

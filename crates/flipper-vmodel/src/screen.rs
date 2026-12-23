//! What a screen's view model hands back to the shell.
//!
//! A view model owns a screen's state and turns keys and news into a new state
//! and a `View` of it. What it cannot do itself, because it belongs to the shell or
//! to the machine, it asks for: an `Outcome`. The shell carries each one out, so a
//! test can hand a view model keys and read back what it asked for, with no window
//! and nothing reaching the machine.

use flipper_gfx::key::FlipperKey;

/// Something a view model asks the shell to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Leave the screen for the one it was opened from.
    Back,
    /// Show the press on the selected row, and call the view model's `act` once it
    /// has been drawn.
    Flash(FlipperKey),
    /// Flash a chevron: 1 the left one, 2 the right.
    Chevron(i32),
    /// A notice over the screen, under this menu icon.
    Notice { lines: Vec<String>, icon: i32 },
    /// Ask for a Wi-Fi passphrase; the page judges what is typed. `whole` is the
    /// full reason it is asked again, read over the keyboard first when it is
    /// longer than the keyboard's warning holds.
    Passphrase { ssid: String, whole: String },
    /// Show the press on soft key `slot`, and act once it has been drawn.
    FlashSoft(FlipperKey, usize),
    /// Flash soft key `slot` for a change already made: nothing waits on it.
    FlashTab(usize),
    /// Show the press on a dialog's button `slot`, and answer it once drawn.
    FlashButton(FlipperKey, usize),
    /// Go to another screen.
    Open(Place),
    /// A place the switcher keeps a card for was opened.
    Card(&'static str),
    /// A question the shell asks.
    Ask(Ask),
    /// The screen this is, or its trail, changed: show it again.
    Moved,
    /// Something the machine has to do.
    Do(Effect),
    /// Something to read off the loop. The answer comes back to the view model
    /// that asked, through a method of its own.
    Fetch(Fetch),
}

/// A slow read a view model asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Fetch {
    /// One saved Wi-Fi profile's settings, by its connection name.
    WifiDetails(String),
    /// The app catalogue's index, for the App Manager's Install tab.
    Catalogue,
    /// The installers the update directory offers, for Reinstall.
    UpdateList,
    /// The build server's dev builds, for Reinstall once unlocked.
    UpdateBuilds,
    /// What update-profile offers: the newer builds, or with `all` every one.
    ProfileList { all: bool },
    /// The update directory's channels, for Update Flipper OS.
    ProfileChannels,
    /// Boot Menu, Recovery and MCU Firmware checked against a source, each
    /// reporting as it is read.
    Parts(flipper_data::component::Source),
}

/// A screen to go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The home screen.
    Idle,
    Detail(crate::menu::Detail),
    Wifi,
    Apps,
    Manager,
    Boot,
}

/// A question the shell asks, with what it knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The modem was asked for with Airplane Mode on: turn it off?
    ClearAirplane,
    /// Which capability set the USB-C port offers.
    UsbPower,
    /// Move the M.2 modem to the other SIM card, named `to`, and restart it.
    SimSwitch { to: &'static str },
    /// Update a modified profile to `build`, losing its changes when `modified`.
    ForceUpdate { build: u32, modified: bool },
    /// Put back the build the last profile update kept.
    Rollback { kept: u32 },
}

/// Something the machine has to do, for whoever asked.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    /// The Wi-Fi radio on or off.
    WifiRadio(bool),
    /// A profile's Auto Join.
    WifiAutojoin {
        name: String,
        on: bool,
    },
    /// A write whose answer the Wi-Fi page waits on. Handed back to it to run
    /// once the shell allows it.
    Wifi(crate::wifi_page::Write),
    Airplane(bool),
    DebugMode(bool),
    Led {
        group: flipper_data::leds::Group,
        value: u8,
    },
    AnimStep {
        param: flipper_data::net_leds::Param,
        up: bool,
    },
    AnimPreview(flipper_data::net_leds::Param),
    AnimReset,
    Reboot,
    Shutdown,
    /// Hand the panel to the flipctl2 prototype.
    Flipctl2,
    /// The M.2 slot's radio off, or back on.
    ModemRadio {
        block: bool,
    },
    /// The profile update the open page offers.
    ProfileUpdate,
    /// The image update the open page offers.
    ComponentUpdate,
}

impl Effect {
    /// What it is called where the shell keeps a record of what was asked for.
    /// `None` for an effect that changes only what flipctl shows.
    pub fn what(&self) -> Option<String> {
        use crate::wifi_page::Write;
        match self {
            Effect::WifiRadio(_) | Effect::Airplane(_) => None,
            Effect::DebugMode(on) => Some(format!("save debug mode {on}")),
            Effect::Led { group, value } => Some(format!("led {group:?} {value}")),
            Effect::AnimStep { param, .. } => Some(format!("led animation {} step", param.label())),
            Effect::AnimPreview(param) => Some(format!("led preview {}", param.label())),
            Effect::AnimReset => Some("led animation defaults".into()),
            Effect::Reboot => Some("reboot".into()),
            Effect::Shutdown => Some("shutdown".into()),
            Effect::Flipctl2 => Some("flipctl2".into()),
            Effect::ModemRadio { block } => Some(format!("modem radio blocked {block}")),
            Effect::ProfileUpdate => Some("profile update".into()),
            Effect::ComponentUpdate => Some("component update".into()),
            Effect::WifiAutojoin { name, .. } => Some(format!("wifi autojoin {name}")),
            Effect::Wifi(Write::Join { name, .. }) => Some(format!("wifi join {name}")),
            Effect::Wifi(Write::Disconnect(name)) => Some(format!("wifi disconnect {name}")),
            Effect::Wifi(Write::Forget(name)) => Some(format!("wifi forget {name}")),
        }
    }
}

//! The page's state, and the vocabulary it holds it in.
//!
//! Everything the page decides lives in this module family, in plain Rust with
//! no Slint type in sight: a test drives `key()` and reads the state it left,
//! the way the panel does. The window and the drawing are `main.rs` and
//! `ui/app.slint`; the modules beside this one are the actions - `events.rs`
//! what the link says, `rows.rs` the main page's list, `connect.rs` picking a
//! device, `pages.rs` the settings pages, `bridge.rs` the phone's bridge page,
//! `keys.rs` every key.
//!
//! Navigation follows the panel's own split: Escape closes the app from any
//! level, Back is the one way up, Ok opens, and the five soft keys say on the
//! bar what they do.

mod bridge;
mod connect;
mod events;
mod keys;
mod pages;
mod rows;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use flipctl_app::font;
use flipctl_app::keyboard::TextInput;
use meshcore::PublicKey;
use serde::{Deserialize, Serialize};

use crate::ble_bridge;
use crate::devices::{self, Port};
use crate::mesh::{
    self, ChannelItem, ContactItem, DiscoveredItem, Link, MsgTarget, OtherSettings, RadioSettings,
};
use crate::settings::{self, Settings};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Devices,
    Main,
    Chat,
    Settings,
    About,
    Bridge,
    Advertise,
    Radio,
    Discover,
    Regions,
    Other,
    Info,
}

impl Screen {
    /// The number the Slint page switches on.
    pub const fn index(self) -> i32 {
        match self {
            Self::Devices => 0,
            Self::Main => 1,
            Self::Chat => 2,
            Self::Settings => 3,
            Self::About => 4,
            Self::Bridge => 5,
            Self::Advertise => 6,
            Self::Radio => 7,
            Self::Discover => 8,
            Self::Regions => 9,
            Self::Other => 10,
            Self::Info => 11,
        }
    }
}

/// What the keyboard's Save does with the text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKind {
    Message,
    Name,
    Frequency,
    Region,
}

/// How the link is doing, as the page says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conn {
    Idle,
    Connecting(String),
    Up,
    Lost(String),
    Failed(String),
}

/// One row of the main page: a section header or a conversation.
#[derive(Clone, Debug, PartialEq)]
pub enum RowItem {
    Header { title: &'static str, count: usize },
    Entry { target: MsgTarget, label: String, tag: String, status: String },
}

impl RowItem {
    pub fn target(&self) -> Option<&MsgTarget> {
        match self {
            Self::Entry { target, .. } => Some(target),
            _ => None,
        }
    }
}

/// One message in a conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub text: String,
    pub mine: bool,
    /// The sender's clock, or the host's for our own: the bubble's header.
    pub at: u32,
    /// How our own send is doing; a message that came in carries none.
    pub status: Option<SendStatus>,
}

/// How one of our messages is doing: the radio has it, the mesh confirmed it,
/// or the confirmation never came.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SendStatus {
    Sending,
    Delivered,
    Failed,
}

/// A conversation's messages, its unsent text and where it is scrolled: bubbles
/// up from the bottom, 0 being the newest.
#[derive(Clone, Debug, Default)]
pub struct ChatData {
    pub messages: Vec<Message>,
    pub draft: String,
    pub scroll: i32,
    /// A message arrived while the conversation was not open.
    pub unread: bool,
}

/// A blocking dialog, as the framework's `Modal` takes it: a title and the lines
/// under it, already wrapped to the frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    pub title: String,
    pub lines: Vec<String>,
    /// Ok retries the connection and Back returns to the device picker.
    pub retry: bool,
    /// The link-lost notice: the reconnect closes it on its own.
    pub lost: bool,
}

impl Dialog {
    /// Every line the modal draws, the title first.
    pub fn all_lines(&self) -> Vec<String> {
        std::iter::once(self.title.clone()).chain(self.lines.iter().cloned()).collect()
    }
}

/// Messages kept per conversation; a log that outgrew it is cut to the newest
/// this many when it is read back.
pub const HISTORY_LIMIT: usize = 1000;

pub struct App {
    pub screen: Screen,
    pub conn: Conn,
    /// The USB Serial Devices the picker offers.
    pub ports: Vec<Port>,
    pub port_sel: usize,
    /// Who the node says it is.
    pub name: String,
    pub model: String,
    pub firmware: String,
    pub own_key: Option<PublicKey>,
    /// The node's battery in millivolts, which is not the panel's.
    pub battery: Option<u16>,
    pub contacts: Vec<ContactItem>,
    pub channels: Vec<ChannelItem>,
    /// The device's own limits, as the About page reports them.
    pub max_contacts: usize,
    pub max_channels: usize,
    /// The main page's rows, sections included.
    pub rows: Vec<RowItem>,
    /// The index into `rows` the selector is on - always an entry.
    pub main_sel: usize,
    /// The conversation whose Info page is open, and the card the firmware
    /// rendered for it.
    pub info: Option<MsgTarget>,
    pub info_uri: String,
    pub main_scroll: usize,
    pub chats: HashMap<MsgTarget, ChatData>,
    /// The module whose log `chats` was loaded from: a reconnect keeps the
    /// page's own state, only another radio's history is read off disk.
    pub history_key: Option<PublicKey>,
    pub chat: Option<MsgTarget>,
    pub kb: Option<TextInput>,
    /// What the keyboard's Save writes: a message, the node name, the frequency
    /// or the default region.
    pub kb_edit: EditKind,
    /// The radio settings as the page has them, read at connect and edited on
    /// the radio page.
    pub radio: RadioSettings,
    /// The device's other settings, read at connect.
    pub other: OtherSettings,
    /// The firmware's default flood scope, read at connect and after a write.
    pub default_scope: Option<String>,
    /// Answers to the last nearby-node scan.
    pub discovered: Vec<DiscoveredItem>,
    /// While a scan is still collecting answers.
    pub scan_until: Option<Instant>,
    pub settings: Settings,
    /// Where the settings came from and go back to. Resolved once, at startup.
    pub settings_path: Option<PathBuf>,
    pub set_row: usize,
    /// Where the settings menu's cursor was when a page was opened from it.
    pub settings_row: usize,
    /// Which chevron of the settings row is flashing: 0 none, 1 left, 2 right.
    pub arrow: i32,
    /// The settings menu's first visible row, kept like the main page's: the
    /// selector moves inside the window and the window moves only at its edges.
    pub set_scroll: usize,
    /// The same for the device picker.
    pub device_scroll: usize,
    pub about: usize,
    pub dialog: Option<Dialog>,
    pub link: Link,
    /// The port to retry, and to reconnect to after a drop.
    pub last_port: Option<String>,
    /// The BLE companion, while it runs: the phone talks to the USB radio through
    /// it, and the app's own MeshCore session is off the port.
    pub bridge: Option<ble_bridge::Bridge>,
    /// The bridge's last state, for the page. Updated by `poll`.
    pub bridge_status: Option<ble_bridge::Status>,
    /// A bridge waiting for the USB session to give the port back.
    pub bridge_pending: Option<String>,
    /// The failure was raised as a dialog already.
    pub bridge_failed_shown: bool,
}

impl App {
    pub fn new() -> Self {
        let (settings, settings_path) = settings::load();
        Self::assemble(settings, settings_path, mesh::spawn())
    }

    fn assemble(settings: Settings, settings_path: Option<PathBuf>, link: Link) -> Self {
        let ports = devices::discover();
        let port_sel = settings
            .device
            .as_deref()
            .and_then(|saved| ports.iter().position(|port| port.device.to_string_lossy() == saved))
            .unwrap_or(0);
        Self {
            screen: Screen::Devices,
            conn: Conn::Idle,
            ports,
            port_sel,
            name: String::new(),
            model: String::new(),
            firmware: String::new(),
            own_key: None,
            battery: None,
            contacts: Vec::new(),
            channels: Vec::new(),
            info: None,
            info_uri: String::new(),
            max_contacts: 0,
            max_channels: 0,
            rows: Vec::new(),
            main_sel: 0,
            main_scroll: 0,
            chats: HashMap::new(),
            history_key: None,
            chat: None,
            kb: None,
            kb_edit: EditKind::Message,
            radio: RadioSettings::default(),
            other: OtherSettings::default(),
            default_scope: None,
            discovered: Vec::new(),
            scan_until: None,
            settings,
            settings_path,
            set_row: 0,
            settings_row: 0,
            set_scroll: 0,
            device_scroll: 0,
            arrow: 0,
            about: 0,
            dialog: None,
            link,
            last_port: None,
            bridge: None,
            bridge_status: None,
            bridge_pending: None,
            bridge_failed_shown: false,
        }
    }

    /// A page with no worker behind it, for tests: keys work, commands go nowhere.
    #[cfg(test)]
    pub fn headless(settings: Settings, settings_path: Option<PathBuf>) -> Self {
        let mut app = Self::assemble(settings, settings_path, Link::detached());
        app.screen = Screen::Main;
        app.conn = Conn::Idle;
        app
    }

    fn remember(&mut self) {
        self.settings.save(&self.settings_path);
    }
}

/// A dialog's body, wrapped to the frame's inner width.
fn dialog_lines(text: &str) -> Vec<String> {
    let room = flipctl_app::theme::metric::MODAL_W - 2 * flipctl_app::theme::radius::BOX;
    font::wrap(&font::ascii(text), room - 8, 3)
}

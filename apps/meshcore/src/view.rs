//! Every number the page draws.
//!
//! The framework's rule is geometry and measurement in Rust, drawing in Slint:
//! Slint cannot measure a string it is about to draw, so a row's label is fitted,
//! a tag placed and a status right-aligned here. The `.slint` file only puts the
//! results at the coordinates it is handed, which is what makes a layout testable.
//!
//! The set of values on a page comes from tokens.toml; what is here is this page's
//! own arithmetic - where the list starts under the breadcrumb, how a section
//! header is shaped, and the chat's line pitch.

use flipctl_app::font::{self, BitmapFont};
use flipctl_app::theme;

use crate::app::{App, ChatData, Conn, RowItem, Screen, SendStatus};
use crate::mesh::MsgTarget;
use crate::{ChatBubble, ChatLine, DetailRow, ListItem, NavRow, QrCell};

/// The panel, in the numbers this page lays out in.
pub const W: i32 = theme::PANEL_W as i32;

/// The list starts two rows under the breadcrumb, five 20px rows deep. The soft
/// strip begins at 130, so the last row ends at 128 with a row of air above the
/// buttons - the menu's own arithmetic, with the breadcrumb's 3px moved up.
pub const LIST_Y: i32 = 28;
pub const ROW_H: i32 = 20;
pub const VISIBLE_ROWS: usize = 5;

/// A row's box, the text inset inside it, and the right edge a status ends on.
/// The 224-wide container is the menu's; the selector around it is wider, as on
/// flipctl's own lists.
pub const ROW_X: i32 = 5;
pub const ROW_W: i32 = 224;
pub const TEXT_PAD: i32 = 4;
pub const STATUS_R: i32 = ROW_X + ROW_W - 5;

/// The conversation's area: the heading's rule above, the soft strip below, and
/// the bubbles between them, placed from the floor up.
pub const CHAT_TOP: i32 = 30;
const CHAT_BOTTOM: i32 = 130;
const BUBBLE_MARGIN: i32 = 6;
const BUBBLE_PAD_X: i32 = 4;
const BUBBLE_PAD_Y: i32 = 2;
const BUBBLE_HEADER: i32 = 12;
const BUBBLE_LINE: i32 = 12;
const BUBBLE_HEADER_GAP: i32 = 10;
const BUBBLE_GAP: i32 = 1;
const BUBBLE_MAX_W: i32 = 236;

/// How far one press of Up or Down moves the conversation: a fixed step in
/// pixels, not a message at a time.
pub const CHAT_SCROLL_STEP: i32 = 24;

/// The bridge page's rows: the inset and pitch the chat's lines used to have.
const BRIDGE_TEXT_X: i32 = 6;
const BRIDGE_PITCH: i32 = 12;
const BRIDGE_TEXT_W: i32 = 236;

/// How many rows the settings menu has, which the cursor and the scroller agree on.
pub const SETTINGS_ROWS: usize = 8;
pub const ADVERTISE_ROWS: usize = 2;
pub const RADIO_ROWS: usize = 6;
pub const REGION_ROWS: usize = 2;
pub const OTHER_ROWS: usize = 3;

/// Width of `text` in the face a list row is drawn with.
pub fn rw(text: &str) -> i32 {
    i32::from(font::ROW.text_width(text))
}

/// `font::fit`, in any face: cut to `budget`, ending in `..` when it had to.
pub fn fit_in(face: &BitmapFont, text: &str, budget: i32) -> String {
    if budget <= 0 {
        return String::new();
    }
    let width = |text: &str| i32::from(face.text_width(text));
    if width(text) <= budget {
        return text.to_owned();
    }
    let tail = width("..");
    let mut out = String::new();
    for c in text.chars() {
        let mut probe = out.clone();
        probe.push(c);
        if width(&probe) + tail > budget {
            break;
        }
        out = probe;
    }
    out.push_str("..");
    out
}

/// The line over the list: what the client is attached to. The bar already says
/// the panel's battery; this says the radio's.
pub fn main_header(app: &App) -> String {
    let text = match &app.conn {
        Conn::Up => format!("MeshCore - {} - {}", app.name, app.model),
        Conn::Connecting(port) => format!("Connecting to {}...", tty(port)),
        Conn::Lost(reason) => format!("Link lost - {reason}"),
        Conn::Failed(_) | Conn::Idle => "Not connected".to_owned(),
    };
    fit_in(&font::TITLE, &font::ascii(&text), W - 8)
}

fn tty(port: &str) -> String {
    std::path::Path::new(port)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| port.to_owned())
}

/// The main page's rows, placed: only the viewport's worth, positioned by
/// `index - scroll`, as the framework's own list does.
pub fn nav_rows(app: &App) -> Vec<NavRow> {
    let scroll = app.main_scroll.min(app.rows.len());
    let mut out = Vec::new();
    for index in scroll..(scroll + VISIBLE_ROWS).min(app.rows.len()) {
        let y = LIST_Y + (index - scroll) as i32 * ROW_H;
        let selected = index == app.main_sel;
        match &app.rows[index] {
            RowItem::Header { title, count } => {
                let label = font::ascii(&title.to_uppercase());
                let status = count.to_string();
                out.push(NavRow {
                    y: y as f32,
                    label: label.into(),
                    tag: "".into(),
                    tag_x: 0.0,
                    status_x: (STATUS_R - rw(&status)) as f32,
                    status: status.into(),
                    selected: false,
                    header: true,
                });
            }
            RowItem::Entry { label, tag, status, .. } => {
                let status = font::ascii(status);
                let tag = font::ascii(tag);
                let status_x = STATUS_R - rw(&status);
                let tag_w = if tag.is_empty() { 0 } else { rw(&tag) + 6 };
                let budget = status_x - (ROW_X + TEXT_PAD) - tag_w - 4;
                let label = fit_in(&font::ROW, &font::ascii(label), budget.max(20));
                let tag_x = ROW_X + TEXT_PAD + rw(&label) + 6;
                out.push(NavRow {
                    y: y as f32,
                    label: label.into(),
                    tag: tag.into(),
                    tag_x: tag_x as f32,
                    status_x: status_x as f32,
                    status: status.into(),
                    selected,
                    header: false,
                });
            }
        }
    }
    out
}

/// What the chat page shows.
pub struct ChatView {
    pub title: String,
    pub subtitle: String,
    pub bubbles: Vec<ChatBubble>,
    pub lines: Vec<ChatLine>,
    pub empty: String,
    pub scroll_total: i32,
    pub scroll_visible: i32,
    pub scroll_offset: i32,
}

/// The title and the aside of a conversation: the contact's name and kind, or the
/// channel's name and slot.
pub fn chat_heading(app: &App, target: &MsgTarget) -> (String, String) {
    match target {
        MsgTarget::Contact(key) => match app.contacts.iter().find(|contact| &contact.key == key) {
            Some(contact) => (
                contact.name.clone(),
                if contact.favorite {
                    "favorite".to_owned()
                } else if contact.kind.is_empty() {
                    "contact".to_owned()
                } else {
                    contact.kind.to_owned()
                },
            ),
            None => (hex_prefix(&key.prefix()), "contact".to_owned()),
        },
        MsgTarget::Prefix(prefix) => {
            match app.contacts.iter().find(|contact| &contact.prefix == prefix) {
                Some(contact) => (contact.name.clone(), "contact".to_owned()),
                None => (hex_prefix(prefix), "unknown node".to_owned()),
            }
        }
        MsgTarget::Channel(index) => {
            match app.channels.iter().find(|channel| channel.index == *index) {
                Some(channel) => (channel.name.clone(), format!("channel {index}")),
                None => (format!("Channel {index}"), "channel".to_owned()),
            }
        }
    }
}

fn hex_prefix(prefix: &[u8; 6]) -> String {
    prefix.iter().map(|byte| format!("{byte:02X}")).collect()
}

/// One message as a bubble, before it is placed: its header, its clock, its
/// wrapped body and which side of the page it sits on.
struct Bubble {
    header: String,
    time: String,
    lines: Vec<String>,
    mine: bool,
}

/// A message's clock as HH:MM: the sender's own time for what arrived, the
/// panel's time for what it sent.
fn clock(at: u32) -> String {
    let secs = at % 86_400;
    format!("{:02}:{:02}", secs / 3_600, (secs % 3_600) / 60)
}

/// The conversation as bubbles, oldest first.
fn bubbles(app: &App, chat: &ChatData, target: &MsgTarget) -> Vec<Bubble> {
    let (name, _) = chat_heading(app, target);
    let mut out = Vec::new();
    for message in chat.messages.iter() {
        let (header, body) = match (message.mine, target) {
            (true, _) => ("You".to_owned(), message.text.clone()),
            // A channel message arrives already prefixed with its author by the
            // firmware: the bubble's header is that author, the body the words
            // after the colon.
            (false, MsgTarget::Channel(_)) => match message.text.split_once(':') {
                Some((author, body)) if !author.trim().is_empty() => {
                    (author.trim().to_owned(), body.trim_start().to_owned())
                }
                _ => (name.clone(), message.text.clone()),
            },
            (false, _) => (name.clone(), message.text.clone()),
        };
        let text = font::ascii(&body.replace('\n', " "));
        let lines = font::wrap(&text, BUBBLE_MAX_W - 2 * BUBBLE_PAD_X, 60);
        let mark = match message.status {
            Some(SendStatus::Sending) => " ..",
            Some(SendStatus::Delivered) => " ok",
            Some(SendStatus::Failed) => " !",
            None => "",
        };
        out.push(Bubble {
            header,
            time: format!("{}{mark}", clock(message.at)),
            lines,
            mine: message.mine,
        });
    }
    out
}

/// The height of one bubble: its padding, the header's row and its body lines.
fn bubble_height(bubble: &Bubble) -> i32 {
    2 * BUBBLE_PAD_Y + BUBBLE_HEADER + bubble.lines.len() as i32 * BUBBLE_LINE
}

/// The conversation's full height in pixels: every bubble and the gaps between,
/// which is what the scrollbar reports as its total.
pub fn chat_height(app: &App, target: &MsgTarget) -> i32 {
    app.chats
        .get(target)
        .map(|chat| {
            let all = bubbles(app, chat, target);
            let sum: i32 = all.iter().map(bubble_height).sum();
            sum + BUBBLE_GAP * (all.len() as i32 - 1).max(0)
        })
        .unwrap_or(0)
}

/// How far the conversation can scroll: the content less the window. Keeping the
/// scroll steady as a message arrives above the window asks this too.
pub fn chat_scroll_max(app: &App, target: &MsgTarget) -> i32 {
    (chat_height(app, target) - (CHAT_BOTTOM - CHAT_TOP)).max(0)
}

pub fn chat_view(app: &App) -> ChatView {
    let Some(target) = app.chat.as_ref() else {
        return ChatView {
            title: String::new(),
            subtitle: String::new(),
            bubbles: Vec::new(),
            lines: Vec::new(),
            empty: String::new(),
            scroll_total: 0,
            scroll_visible: 0,
            scroll_offset: 0,
        };
    };
    let (title, subtitle) = chat_heading(app, target);
    let title = fit_in(&font::TITLE, &font::ascii(&title), 160);
    let subtitle = fit_in(&font::ROW, &font::ascii(&subtitle), 80);
    let chat = app.chats.get(target);

    let visible = CHAT_BOTTOM - CHAT_TOP;
    let mut placed = Vec::new();
    let mut lines = Vec::new();
    let mut total = 0;
    let mut offset = 0;
    if let Some(chat) = chat {
        let all = bubbles(app, chat, target);
        total = chat_height(app, target);
        offset = chat.scroll.clamp(0, (total - visible).max(0));
        // The window sits on the floor of the message area: a conversation
        // starts at the bottom and moves up, as a chat does. The offset lifts
        // the content off that floor by a fixed number of pixels.
        let mut bottom = CHAT_BOTTOM + offset;
        for bubble in all.iter().rev() {
            let body_w = bubble.lines.iter().map(|line| font::tw(line)).max().unwrap_or(0);
            // The header is a row of its own: the bubble has to be wide enough
            // for the name and the clock with air between them, or a short
            // message would make the two collide.
            let head_w = font::tw(&bubble.header) + BUBBLE_HEADER_GAP + font::tw(&bubble.time);
            let w = body_w.max(head_w) + 2 * BUBBLE_PAD_X;
            let w = w.clamp(48, BUBBLE_MAX_W);
            let h = bubble_height(bubble);
            let top = bottom - h;
            // A bubble wholly below the window is scrolled past; one that
            // straddles the window's top edge is drawn and clipped by the page,
            // so a half-scrolled message still shows its tail.
            if top >= CHAT_BOTTOM {
                bottom = top - BUBBLE_GAP;
                continue;
            }
            let x = if bubble.mine { W - BUBBLE_MARGIN - w } else { BUBBLE_MARGIN };
            placed.push(ChatBubble {
                x: x as f32,
                y: top as f32,
                w: w as f32,
                h: h as f32,
                header: bubble.header.clone().into(),
                header_x: (x + BUBBLE_PAD_X) as f32,
                header_y: (top + BUBBLE_PAD_Y) as f32,
                time: bubble.time.clone().into(),
                time_x: (x + w - BUBBLE_PAD_X - font::tw(&bubble.time)) as f32,
            });
            let body_y = top + BUBBLE_PAD_Y + BUBBLE_HEADER;
            for (index, line) in bubble.lines.iter().enumerate() {
                lines.push(ChatLine {
                    x: (x + BUBBLE_PAD_X) as f32,
                    y: (body_y + index as i32 * BUBBLE_LINE) as f32,
                    text: line.clone().into(),
                    dim: false,
                });
            }
            bottom = top - BUBBLE_GAP;
        }
        placed.reverse();
    }
    let empty = if placed.is_empty() { "No messages yet".to_owned() } else { String::new() };

    ChatView {
        title,
        subtitle,
        bubbles: placed,
        lines,
        empty,
        scroll_total: total,
        scroll_visible: visible,
        // The chat scrolls from the newest message up, the scrollbar from the
        // top down: the thumb sits at the bottom when the conversation is.
        scroll_offset: (total - visible).max(0) - offset,
    }
}

/// The bridge page: what the phone would see and what the USB side is doing.
pub struct BridgeView {
    pub title: String,
    pub subtitle: String,
    pub lines: Vec<ChatLine>,
}

pub fn bridge_view(app: &App) -> BridgeView {
    let status = app.bridge_status.as_ref();
    let name = status.map(|status| status.name.clone()).unwrap_or_else(|| {
        if app.name.is_empty() {
            "MeshCore-Flipper".to_owned()
        } else {
            format!("MeshCore-{}", app.name)
        }
    });

    let mut rows: Vec<(String, bool)> = vec![(format!("Name: {name}"), false)];
    let pin = status.and_then(|status| status.pin);
    if let Some(pin) = pin {
        rows.push((format!("PIN: {pin:06}"), false));
    }
    if let Some(status) = status {
        rows.push((format!("Packets: {} in, {} out", status.from_phone, status.to_phone), false));
        rows.push((
            format!("Bytes: {} in, {} out", bytes(status.bytes_up), bytes(status.bytes_down)),
            false,
        ));
        if pin.is_none() {
            if let Some(mtu) = status.mtu {
                rows.push((format!("MTU: {mtu}"), false));
            }
        }
    }

    let mut lines = Vec::new();
    for (index, (text, dim)) in rows.iter().take(6).enumerate() {
        lines.push(ChatLine {
            x: BRIDGE_TEXT_X as f32,
            y: (CHAT_TOP + index as i32 * BRIDGE_PITCH) as f32,
            text: fit_in(&font::TITLE, &font::ascii(text), BRIDGE_TEXT_W).into(),
            dim: *dim,
        });
    }

    BridgeView { title: "Bluetooth Bridge".to_owned(), subtitle: app.bridge_label(), lines }
}

fn bytes(count: u64) -> String {
    if count < 1024 {
        format!("{count} B")
    } else if count < 1024 * 1024 {
        format!("{:.1} K", count as f64 / 1024.0)
    } else {
        format!("{:.1} M", count as f64 / (1024.0 * 1024.0))
    }
}

/// A `MenuLine` insets its label past the icon slot it always reserves, even when
/// the row has no icon: 3px pad, the 14px icon, 4px gap, inside a row at x=5. The
/// app's own measurements have to start where the framework's drawing does.
pub const MENU_TEXT_X: i32 = 26;

/// The device picker's rows.
pub fn device_items(app: &App) -> Vec<ListItem> {
    if app.ports.is_empty() {
        return vec![list_item("No USB serial device", "", "", 0, "")];
    }
    app.ports
        .iter()
        .map(|port| {
            let status = fit_in(&font::ROW, &font::ascii(&port.tty()), 64);
            let status_x = STATUS_R - rw(&status);
            let tag = font::ascii(&port.short_serial());
            let tag_w = if tag.is_empty() { 0 } else { rw(&tag) + 6 };
            let room = status_x - MENU_TEXT_X - 6 - tag_w;
            let label = fit_in(&font::ROW, &font::ascii(&port.label()), room.max(24));
            list_item(label, &tag, &status, 0, "")
        })
        .collect()
}

/// The rows of whichever menu is open: the settings, or one of its pages.
pub fn menu_items(app: &App) -> Vec<ListItem> {
    match app.screen {
        Screen::Advertise => advertise_items(),
        Screen::Radio => radio_items(app),
        Screen::Discover => discover_items(app),
        Screen::Regions => region_items(app),
        Screen::Other => other_items(app),
        _ => setting_items(app),
    }
}

/// The settings menu: the bridge first, then the device's own settings.
pub fn setting_items(app: &App) -> Vec<ListItem> {
    let region = app.default_scope.clone().unwrap_or_else(|| "none".to_owned());
    let radio = format!("{:.3} MHz", app.radio.freq_mhz);
    let name = if app.name.is_empty() { "-".to_owned() } else { app.name.clone() };
    let name = fit_in(&font::ROW, &font::ascii(&name), 90);
    let region = fit_in(&font::ROW, &font::ascii(&region), 90);
    let items = vec![
        list_item("Connect Mobile App", "", "", 0, ""),
        list_item("Advertise", "", "", 0, ""),
        list_item("Name", "", &name, 0, ""),
        list_item("Radio", "", &radio, 0, ""),
        list_item("Discover Nodes", "", "", 0, ""),
        list_item("Regions", "", &region, 0, ""),
        list_item("Other", "", "", 0, ""),
        list_item("About", "", "", 0, ""),
    ];
    debug_assert_eq!(items.len(), SETTINGS_ROWS);
    items
}

pub fn advertise_items() -> Vec<ListItem> {
    vec![list_item("Flood Advert", "", "", 0, ""), list_item("Zero-hop Advert", "", "", 0, "")]
}

pub fn radio_items(app: &App) -> Vec<ListItem> {
    let radio = &app.radio;
    let bandwidth = if radio.bw_khz.fract().abs() < 0.01 {
        format!("{:.0} kHz", radio.bw_khz)
    } else {
        format!("{:.1} kHz", radio.bw_khz)
    };
    let hash = format!("{} byte{}", radio.path_hash, if radio.path_hash == 1 { "" } else { "s" });
    let items = vec![
        list_item("Frequency", "", format!("{:.3} MHz", radio.freq_mhz), 0, ""),
        list_item("Bandwidth", "", "", 2, &bandwidth),
        list_item("Spreading", "", "", 2, format!("SF{}", radio.sf)),
        list_item("Coding Rate", "", "", 2, format!("4/{}", radio.cr)),
        list_item("TX Power", "", "", 2, format!("{} dBm", radio.tx_power)),
        list_item("Path Hash", "", "", 2, &hash),
    ];
    debug_assert_eq!(items.len(), RADIO_ROWS);
    items
}

/// How many rows the discovery page has now: the answers, or the one line that
/// says what the scan is doing.
pub fn discover_count(app: &App) -> usize {
    discover_items(app).len()
}

pub fn discover_items(app: &App) -> Vec<ListItem> {
    if app.discovered.is_empty() {
        let line = if app.scanning() { "Scanning..." } else { "No nodes answered" };
        return vec![list_item(line, "", "", 0, "")];
    }
    app.discovered
        .iter()
        .map(|item| {
            let kind = match item.kind {
                "rep" => "Repeater",
                "room" => "Room",
                "sens" => "Sensor",
                "chat" => "Chat",
                _ => "Node",
            };
            let prefix: String =
                item.key.iter().take(3).map(|byte| format!("{byte:02X}")).collect();
            // Both directions, the official app's order: how the answer was
            // heard here, and how the node heard the request.
            let snr = format!("{:.1}/{:.1} dB", item.snr, item.snr_in);
            list_item(format!("{kind} {prefix}"), "SNR", snr, 0, "")
        })
        .collect()
}

pub fn region_items(app: &App) -> Vec<ListItem> {
    let scope = app.default_scope.clone().unwrap_or_else(|| "none".to_owned());
    let scope = fit_in(&font::ROW, &font::ascii(&scope), 120);
    let items = vec![
        list_item("Default Region", "", &scope, 0, ""),
        list_item("Clear default region", "", "", 0, ""),
    ];
    debug_assert_eq!(items.len(), REGION_ROWS);
    items
}

pub fn other_items(app: &App) -> Vec<ListItem> {
    let items = vec![
        list_item("Auto-add", "", "", 1, if app.other.auto_add { "ON" } else { "OFF" }),
        list_item("Multi-acks", "", "", 1, app.other.multi_acks.to_string()),
        list_item("Advert GPS", "", "", 1, if app.other.adv_loc != 0 { "ON" } else { "OFF" }),
    ];
    debug_assert_eq!(items.len(), OTHER_ROWS);
    items
}

fn list_item(
    label: impl Into<String>,
    tag: impl Into<String>,
    status: impl Into<String>,
    chevrons: i32,
    value: impl Into<String>,
) -> ListItem {
    let label: String = label.into();
    let tag: String = tag.into();
    let status: String = status.into();
    let value: String = value.into();
    ListItem {
        label: label.into(),
        tag: tag.into(),
        status: status.into(),
        icon: 0,
        picture: slint::Image::default(),
        frames: 1,
        chevrons,
        dim: false,
        value: value.into(),
        at_start: false,
        at_end: false,
        bar: false,
        bar_fill: 0.0,
        bar_text_x: 0.0,
    }
}

/// The About page: what the node is, and what this client is holding.
pub fn about_rows(app: &App) -> Vec<DetailRow> {
    let battery = app
        .battery
        .map(|millivolts| format!("{:.2} V", f64::from(millivolts) / 1000.0))
        .unwrap_or_else(|| "-".to_owned());
    let key = app
        .own_key
        .as_ref()
        .map(|key| format!("{}..", hex_prefix(&key.prefix())))
        .unwrap_or_else(|| "-".to_owned());
    let pairs = [
        ("Node", if app.name.is_empty() { "-".to_owned() } else { app.name.clone() }),
        ("Key", key),
        ("Model", if app.model.is_empty() { "-".to_owned() } else { app.model.clone() }),
        ("Firmware", if app.firmware.is_empty() { "-".to_owned() } else { app.firmware.clone() }),
        ("Battery", battery),
        (
            "Contacts",
            if app.max_contacts > 0 {
                format!("{}/{}", app.contacts.len(), app.max_contacts)
            } else {
                app.contacts.len().to_string()
            },
        ),
        (
            "Channels",
            if app.max_channels > 0 {
                format!("{}/{}", app.channels.len(), app.max_channels)
            } else {
                app.channels.len().to_string()
            },
        ),
    ];
    pairs
        .into_iter()
        .map(|(label, value)| DetailRow {
            kind: 0,
            label: label.into(),
            value: fit_in(&font::TITLE, &font::ascii(&value), 140).into(),
            percent: 0,
            dim: false,
        })
        .collect()
}

/// What the Info page shows: the conversation's details on the left, its
/// `meshcore://` card as a QR on the right.
pub struct InfoView {
    /// Whether the page offers the favorite toggle: only a contact record
    /// has a flag Ok can write.
    pub favorite: bool,
    pub rows: Vec<DetailRow>,
    pub qr: Vec<QrCell>,
    pub qr_x: i32,
    pub qr_y: i32,
    pub qr_cell: i32,
}

pub fn info_view(app: &App) -> InfoView {
    let Some(target) = app.info.as_ref() else {
        return InfoView {
            favorite: false,
            rows: Vec::new(),
            qr: Vec::new(),
            qr_x: 0,
            qr_y: 0,
            qr_cell: 0,
        };
    };
    let (title, _subtitle) = chat_heading(app, target);
    let (kind, key, favorite): (String, String, bool) = match target {
        MsgTarget::Contact(key) => {
            let contact = app.contacts.iter().find(|contact| &contact.key == key);
            (
                contact.map(|contact| contact.kind.to_owned()).unwrap_or_default(),
                hex_prefix(&key.prefix()),
                contact.is_some_and(|contact| contact.favorite),
            )
        }
        MsgTarget::Channel(_) => {
            // The channel's key is its secret, carried by the share link.
            let secret =
                app.info_uri.split_once("secret=").map(|(_, secret)| secret).unwrap_or_default();
            let key: String = secret.chars().take(12).collect();
            ("channel".to_owned(), key, false)
        }
        MsgTarget::Prefix(prefix) => (String::new(), hex_prefix(prefix), false),
    };
    let mut rows = Vec::new();
    let mut push = |label: &str, value: String| {
        rows.push(DetailRow {
            kind: 0,
            label: label.into(),
            value: fit_in(&font::TITLE, &font::ascii(&value), 120).into(),
            percent: 0,
            dim: false,
        });
    };
    // Only a contact record has a favorite flag the page can write: a channel's
    // or a stranger's card has neither the row nor the button.
    let contact = matches!(target, MsgTarget::Contact(_));
    push("Name", title.clone());
    push("Kind", if kind.is_empty() { "-".to_owned() } else { kind });
    if !key.is_empty() {
        push("Key", format!("{key}.."));
    }
    if contact {
        push("Favorite", if favorite { "yes" } else { "no" }.to_owned());
    }

    // A channel's link comes from the worker, which holds its secret; a
    // contact's card the page built itself, in the phone app's own format.
    let uri = app.info_uri.clone();
    let mut qr = Vec::new();
    let mut qr_cell = 0;
    let mut qr_x = 0;
    let mut qr_y = QR_Y;
    let code = (!uri.is_empty())
        .then(|| qrcode::QrCode::with_error_correction_level(uri.as_bytes(), qrcode::EcLevel::L))
        .and_then(Result::ok);
    if let Some(code) = code {
        let width = code.width() as i32;
        for (at, color) in code.to_colors().into_iter().enumerate() {
            if color == qrcode::Color::Dark {
                qr.push(QrCell { x: at as i32 % width, y: at as i32 / width });
            }
        }
        let fit_w = (W - QR_MARGIN - QR_LEFT) / width;
        let fit_h = (QR_BOTTOM - QR_Y) / width;
        qr_cell = fit_w.min(fit_h).clamp(QR_CELL_MIN, QR_CELL_MAX);
        // Centred in its own box, so a short symbol does not hug one edge.
        let side = width * qr_cell;
        qr_x = QR_LEFT + (W - QR_MARGIN - QR_LEFT - side) / 2;
        qr_y = QR_Y + (QR_BOTTOM - QR_Y - side) / 2;
    }

    InfoView { favorite: contact, rows, qr, qr_x, qr_y, qr_cell }
}

/// The QR's box: the right of the page, from where the values end down to the
/// soft bar. The module is as large as that box allows (up to 4 px), so a short
/// channel link gets a chunky symbol and a long contact card still fits.
const QR_Y: i32 = 16;
const QR_MARGIN: i32 = 4;
const QR_LEFT: i32 = 126;
const QR_BOTTOM: i32 = 130;
const QR_CELL_MIN: i32 = 1;
const QR_CELL_MAX: i32 = 4;

/// The first row index of each section, for Left and Right on the main page.
pub fn section_starts(app: &App) -> Vec<usize> {
    app.rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| matches!(row, RowItem::Header { .. }).then_some(index))
        .collect()
}

//! The link to a MeshCore companion, on a thread of its own.
//!
//! The protocol itself is `meshcore`, a Rust port of meshcore_py: framing, the
//! command set, the event dispatcher and serial/TCP/BLE transports. What this
//! module adds is the shape a panel app needs - a worker thread with a Tokio
//! runtime, commands in, events out - so the page never blocks on a device that
//! is being plugged in, answering slowly or gone.
//!
//! One transport is offered today: USB serial. The other two the library already
//! speaks are a second `Cmd::Connect` payload; nothing in the page knows which
//! link is under it.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use meshcore::{
    contact_flags, hex::encode, ChannelInfo, Contact, DeviceInfo, Event as McEvent, MeshCore,
    Options, OtherParams, PublicKey, SentInfo, SerialConfig, Subscription,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

/// Where a message goes: a contact, a bare key prefix heard on the air, or a
/// channel slot.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum MsgTarget {
    Contact(PublicKey),
    Prefix([u8; 6]),
    Channel(u8),
}

/// What the page asks the link to do.
#[derive(Debug)]
pub enum Cmd {
    Connect {
        port: String,
    },
    /// Re-read the contact list, the channels and the battery.
    Refresh,
    Send {
        target: MsgTarget,
        text: String,
    },
    /// Set the node's advertised name.
    SetName(String),
    /// Send a self advert, zero-hop or flooded.
    Advert {
        flood: bool,
    },
    /// Write the modulation, the TX Power and the path hash size together.
    ApplyRadio {
        freq_mhz: f64,
        bw_khz: f64,
        sf: u8,
        cr: u8,
        tx_power: i8,
        path_hash: u8,
    },
    /// Ask the nearby nodes to identify themselves; answers arrive as
    /// `Ev::Discovered` until the page's scan window closes.
    DiscoverNodes,
    /// Set or clear the firmware's default flood scope (the region).
    SetDefaultScope(Option<String>),
    /// Export a channel as its `meshcore://channel/add` link.
    ExportChannel {
        index: u8,
    },
    /// Set or clear a contact's favorite flag on the device.
    SetFavorite {
        key: PublicKey,
        favorite: bool,
    },
    /// Write the contact, telemetry, location and ACK settings.
    SetOther {
        auto_add: bool,
        telemetry_base: u8,
        telemetry_loc: u8,
        telemetry_env: u8,
        adv_loc: u8,
        multi_acks: u8,
    },
    Disconnect,
}

/// A contact as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactItem {
    pub key: PublicKey,
    pub prefix: [u8; 6],
    pub name: String,
    pub favorite: bool,
    /// `chat`, `rep`, `room`, `sens`, or empty for an unknown kind.
    pub kind: &'static str,
}

impl From<&Contact> for ContactItem {
    fn from(contact: &Contact) -> Self {
        Self {
            key: contact.public_key,
            prefix: contact.public_key.prefix(),
            name: contact.name.clone(),
            favorite: contact.flags & contact_flags::FAVOURITE != 0,
            kind: kind_name(contact),
        }
    }
}

fn kind_name(contact: &Contact) -> &'static str {
    match contact.contact_type.code() {
        1 => "chat",
        2 => "rep",
        3 => "room",
        4 => "sens",
        _ => "",
    }
}

/// A channel slot as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelItem {
    pub index: u8,
    pub name: String,
    /// The secret's first bytes: a slot can be refilled with another channel,
    /// and the history of the one before must not follow it there.
    pub tag: [u8; 4],
}

/// The radio's modulation and power, as the settings page edits them.
#[derive(Clone, Debug, PartialEq)]
pub struct RadioSettings {
    pub freq_mhz: f64,
    pub bw_khz: f64,
    pub sf: u8,
    pub cr: u8,
    pub tx_power: i8,
    pub max_tx_power: u8,
    /// Bytes per hop, 1 to 3 (the firmware's mode plus one).
    pub path_hash: u8,
    /// The device's repeat setting, kept when the radio is rewritten.
    pub repeat: Option<bool>,
}

impl Default for RadioSettings {
    fn default() -> Self {
        // The firmware's own default: 869.525 MHz, 250 kHz, SF11, CR4/5.
        Self {
            freq_mhz: 869.525,
            bw_khz: 250.0,
            sf: 11,
            cr: 5,
            tx_power: 22,
            max_tx_power: 22,
            path_hash: 1,
            repeat: None,
        }
    }
}

/// The device settings that are not the radio.
#[derive(Clone, Debug, PartialEq)]
pub struct OtherSettings {
    /// New contacts are added from adverts by themselves.
    pub auto_add: bool,
    pub telemetry_base: u8,
    pub telemetry_loc: u8,
    pub telemetry_env: u8,
    /// 0 off, 1 include the location in adverts.
    pub adv_loc: u8,
    pub multi_acks: u8,
}

impl Default for OtherSettings {
    fn default() -> Self {
        Self {
            auto_add: true,
            telemetry_base: 0,
            telemetry_loc: 0,
            telemetry_env: 0,
            adv_loc: 0,
            multi_acks: 0,
        }
    }
}

/// Everything the settings pages read from the device at connect.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceSettings {
    pub name: String,
    pub radio: RadioSettings,
    pub other: OtherSettings,
    /// The firmware's default flood scope, when it has one.
    pub default_scope: Option<String>,
}

/// One answer to a nearby-node scan.
#[derive(Clone, Debug, PartialEq)]
pub struct DiscoveredItem {
    /// `chat`, `rep`, `room`, `sens`, or empty.
    pub kind: &'static str,
    pub key: Vec<u8>,
    /// SNR in dB of the answer as heard here.
    pub snr: f32,
    /// SNR in dB the node heard the request at.
    pub snr_in: f32,
}

/// What the link tells the page.
#[derive(Clone, Debug)]
pub enum Ev {
    /// The device said who it is and what it holds.
    Opened {
        port: String,
        name: String,
        key: PublicKey,
        model: String,
        firmware: String,
        battery: Option<u16>,
        /// The most contacts and channels the device says it stores.
        max_contacts: usize,
        max_channels: usize,
    },
    Contacts(Vec<ContactItem>),
    Channels(Vec<ChannelItem>),
    /// The channel's share link, as its `meshcore://` URI.
    ContactUri(String),
    /// A message arrived or was fetched from the device's queue.
    Message {
        target: MsgTarget,
        text: String,
        at: u32,
    },
    /// A message went out and the radio took it; a direct one still waits for
    /// the mesh's ack, a channel one is done.
    Sent {
        target: MsgTarget,
        text: String,
    },
    /// The mesh answered a direct message: confirmed, or the firmware's refusal.
    Ack {
        target: MsgTarget,
        text: String,
        delivered: bool,
    },
    /// No confirmation came within the radio's own timeout.
    AckTimeout {
        target: MsgTarget,
        text: String,
    },
    SendFailed {
        target: MsgTarget,
        text: String,
        error: String,
    },
    Battery(u16),
    /// The device's settings, read at connect.
    Settings(DeviceSettings),
    /// The node's name was accepted by the firmware.
    NameChanged(String),
    /// The firmware's default flood scope after a read or a write.
    Scope(Option<String>),
    /// One answer to a nearby-node scan.
    Discovered(DiscoveredItem),
    /// A setting or an action finished; `what` names it for the dialog.
    Action {
        what: &'static str,
        result: Result<(), String>,
    },
    /// The link came back by itself after a drop.
    Reconnected,
    /// The link dropped. With automatic reconnecting on this can be followed by
    /// `Reconnected`; without it, it is the end of the session.
    Lost(String),
    /// The connect attempt failed.
    Failed {
        port: String,
        error: String,
    },
    Disconnected,
}

/// The page's end of the link.
pub struct Link {
    commands: UnboundedSender<Cmd>,
    events: Receiver<Ev>,
}

/// Flip a contact's favorite bit on the device and write the whole flag byte
/// back, as the firmware takes it.
async fn set_favorite(session: &Session, key: &PublicKey, favorite: bool) -> Result<(), String> {
    let list = session.mc.get_contacts(0).await.map_err(|err| err.to_string())?;
    let contact = list
        .contacts
        .iter()
        .find(|contact| &contact.public_key == key)
        .ok_or_else(|| "the contact is not on the device".to_owned())?;
    let flags = if favorite {
        contact.flags | contact_flags::FAVOURITE
    } else {
        contact.flags & !contact_flags::FAVOURITE
    };
    session.mc.change_contact_flags(contact, flags).await.map(drop).map_err(|err| err.to_string())
}

/// A channel's share link, in the format the app's Add Channel takes:
/// `meshcore://channel/add?name=...&secret=<32 hex>`.
fn channel_uri(channel: &ChannelInfo) -> String {
    let secret: String = channel.channel_secret.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("meshcore://channel/add?name={}&secret={secret}", urlencode(&channel.channel_name))
}

/// A contact's card in the format the phone app itself shares:
/// `meshcore://contact/add?name=...&public_key=<hex>&type=<code>`. The key is
/// the routing identity this client sends to, and the phone adds the contact
/// from these three fields alone.
pub fn contact_card(contact: &ContactItem) -> String {
    let kind = match contact.kind {
        "chat" => 1,
        "rep" => 2,
        "room" => 3,
        "sens" => 4,
        _ => 0,
    };
    let mut card = format!(
        "meshcore://contact/add?name={}&public_key={}",
        urlencode(&contact.name),
        encode(contact.key.as_bytes())
    );
    if kind != 0 {
        card.push_str(&format!("&type={kind}"));
    }
    card
}

/// Percent-encode what a query string cannot carry as itself.
fn urlencode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The device's contact list, as the page's rows hold it.
async fn contacts_of(session: &Session) -> Vec<ContactItem> {
    session
        .mc
        .get_contacts(0)
        .await
        .map(|list| list.contacts.iter().map(ContactItem::from).collect())
        .unwrap_or_default()
}

impl Link {
    /// A link with nothing behind it: commands go nowhere, no event ever comes.
    /// The page's own tests drive `key()` without a device or a worker thread.
    #[cfg(test)]
    pub fn detached() -> Self {
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        drop(receiver);
        let (_sender, events) = std::sync::mpsc::channel();
        Self { commands, events }
    }

    pub fn send(&self, cmd: Cmd) {
        // The worker is gone only when the process is; a send that fails has
        // nowhere to report to.
        let _ = self.commands.send(cmd);
    }

    /// The next event, or `None` when the link has nothing to say.
    pub fn poll(&self) -> Option<Ev> {
        self.events.try_recv().ok()
    }
}

/// Start the worker. It runs until the process ends.
pub fn spawn() -> Link {
    let (commands, command_rx) = tokio::sync::mpsc::unbounded_channel();
    let (event_tx, events) = std::sync::mpsc::channel();
    let _ = thread::Builder::new().name("meshcore-link".into()).spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(err) => {
                eprintln!("[meshcore] no runtime: {err}");
                let _ = event_tx.send(Ev::Failed { port: String::new(), error: err.to_string() });
                return;
            }
        };
        runtime.block_on(worker(command_rx, event_tx));
    });
    Link { commands, events }
}

struct Session {
    mc: MeshCore,
    pump: JoinHandle<()>,
    max_channels: u8,
    /// The device's repeat setting, passed back unchanged when the radio is
    /// rewritten: leaving it out would turn repeating off.
    repeat: Option<bool>,
    /// Direct messages waiting for the mesh's ack, by the code to match.
    pending: Arc<Mutex<HashMap<u32, Pending>>>,
    /// Whether the link was up at the last check: the crate reconnects silently,
    /// so this is what tells the page the link dropped and came back.
    up: bool,
}

/// A direct message the radio took, waiting for its ack: the code to match and
/// the moment the radio's own timeout runs out.
struct Pending {
    target: MsgTarget,
    text: String,
    deadline: Instant,
}

/// How long to wait for an ack when the radio's suggestion is out of bounds.
const ACK_WAIT_MIN: Duration = Duration::from_secs(5);
const ACK_WAIT_MAX: Duration = Duration::from_secs(120);
/// How often the pending acks are checked for their timeout.
const ACK_SWEEP: Duration = Duration::from_millis(500);
/// How long the device gets to take a discovery request: the radio queue can
/// hold it through a whole flood advert.
const DISCOVER_TIMEOUT: Duration = Duration::from_secs(30);
/// How often the link is checked for a drop or a comeback.
const LINK_CHECK: Duration = Duration::from_secs(1);

impl Session {
    async fn close(self) {
        // Let a message fetch in flight finish before the port goes. The
        // firmware blocks in a USB write when the host leaves mid-answer, and
        // until the board is power-cycled the port then refuses every open.
        self.mc.stop_auto_message_fetching();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.mc.get_bat()).await;
        self.pump.abort();
        let _ = self.mc.disconnect().await;
    }
}

async fn worker(mut commands: UnboundedReceiver<Cmd>, events: Sender<Ev>) {
    let mut session: Option<Session> = None;
    let mut battery = tokio::time::interval(Duration::from_secs(30));
    battery.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    battery.tick().await; // the first tick is immediate
    let mut link_check = tokio::time::interval(LINK_CHECK);
    link_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    link_check.tick().await; // the first tick is immediate

    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { break };
                match command {
                    Cmd::Connect { port } => {
                        if let Some(old) = session.take() {
                            old.close().await;
                        }
                        match open(&port, &events).await {
                            Ok((opened, new_session)) => {
                                send(
                                    &events,
                                    Ev::Opened {
                                        port,
                                        name: opened.name,
                                        key: opened.key,
                                        model: opened.model,
                                        firmware: opened.firmware,
                                        battery: opened.battery,
                                        max_contacts: opened.max_contacts,
                                        max_channels: opened.max_channels,
                                    },
                                );
                                // Channels before contacts: the page's first entry is
                                // then the first channel, and the list opens at the
                                // top with all three sections' headers in view. A
                                // contact list can be long, and landing on its first
                                // row scrolls the headers away before the person has
                                // seen them.
                                send(&events, Ev::Channels(opened.channels));
                                send(&events, Ev::Contacts(opened.contacts));
                                send(&events, Ev::Settings(opened.settings));
                                session = Some(new_session);
                            }
                            Err(error) => send(&events, Ev::Failed { port, error }),
                        }
                    }
                    Cmd::Refresh => {
                        if let Some(current) = session.as_ref() {
                            refresh(current, &events).await;
                        }
                    }
                    Cmd::Send { target, text } => {
                        let result = match session.as_ref() {
                            Some(current) => send_msg(&current.mc, &target, &text).await,
                            None => Err("not connected".to_owned()),
                        };
                        match result {
                            Ok(sent) => {
                                // A direct message carries the ack code to wait
                                // for; a channel one has no ack at all.
                                if let Some(current) = session.as_ref() {
                                    if let Some(sent) = sent {
                                        if sent.expected_ack != 0 {
                                            let wait = Duration::from_millis(u64::from(
                                                sent.suggested_timeout,
                                            ))
                                            .clamp(ACK_WAIT_MIN, ACK_WAIT_MAX);
                                            current.pending.lock().unwrap().insert(
                                                sent.expected_ack,
                                                Pending {
                                                    target: target.clone(),
                                                    text: text.clone(),
                                                    deadline: Instant::now() + wait,
                                                },
                                            );
                                        }
                                    }
                                }
                                send(&events, Ev::Sent { target, text });
                            }
                            Err(error) => send(&events, Ev::SendFailed { target, text, error }),
                        }
                    }
                    Cmd::SetName(name) => {
                        let (result, shown) = match session.as_ref() {
                            Some(current) => match current.mc.set_name(&name).await {
                                Ok(()) => {
                                    let stored = current
                                        .mc
                                        .self_info()
                                        .map(|info| info.name.clone())
                                        .unwrap_or_else(|| name.clone());
                                    (Ok(()), stored)
                                }
                                Err(err) => (Err(err.to_string()), name.clone()),
                            },
                            None => (Err("not connected".to_owned()), name.clone()),
                        };
                        if result.is_ok() {
                            // The firmware cuts a long name to 31 bytes; show what
                            // it stored, not what was typed.
                            send(&events, Ev::NameChanged(shown));
                        }
                        send(&events, Ev::Action { what: "name", result });
                    }
                    Cmd::Advert { flood } => {
                        let result = match session.as_ref() {
                            Some(current) => {
                                current.mc.send_advert(flood).await.map_err(|err| err.to_string())
                            }
                            None => Err("not connected".to_owned()),
                        };
                        send(&events, Ev::Action { what: "advert", result });
                    }
                    Cmd::ApplyRadio { freq_mhz, bw_khz, sf, cr, tx_power, path_hash } => {
                        let result = match session.as_ref() {
                            Some(current) => {
                                apply_radio(current, freq_mhz, bw_khz, sf, cr, tx_power, path_hash)
                                    .await
                            }
                            None => Err("not connected".to_owned()),
                        };
                        send(&events, Ev::Action { what: "radio", result });
                    }
                    Cmd::DiscoverNodes => {
                        let result = match session.as_ref() {
                            Some(current) => {
                                // The radio may be mid-transmission for many
                                // seconds (a flood advert, a message): the
                                // device only echoes the request when it is
                                // free, so this one waits longer than the rest.
                                let timeout = current.mc.default_timeout();
                                current.mc.set_default_timeout(DISCOVER_TIMEOUT);
                                let sent = current
                                    .mc
                                    .send_node_discover_req(DISCOVER_FILTER, false, None, None)
                                    .await
                                    .map(drop)
                                    .map_err(|err| err.to_string());
                                current.mc.set_default_timeout(timeout);
                                sent
                            }
                            None => Err("not connected".to_owned()),
                        };
                        send(&events, Ev::Action { what: "discover", result });
                    }
                    Cmd::SetDefaultScope(scope) => {
                        let result = match session.as_ref() {
                            Some(current) => {
                                let written = match &scope {
                                    Some(name) => {
                                        current.mc.set_default_flood_scope(Some(name)).await
                                    }
                                    None => current.mc.reset_default_flood_scope().await,
                                };
                                written.map_err(|err| err.to_string())
                            }
                            None => Err("not connected".to_owned()),
                        };
                        if result.is_ok() {
                            if let Some(current) = session.as_ref() {
                                if let Ok(scope) = current.mc.get_default_flood_scope().await {
                                    send(&events, Ev::Scope(scope.map(|scope| scope.name)));
                                }
                            }
                        }
                        send(&events, Ev::Action { what: "scope", result });
                    }
                    Cmd::ExportChannel { index } => {
                        let result = match session.as_ref() {
                            Some(current) => {
                                current.mc.get_channel(index).await.map_err(|err| err.to_string())
                            }
                            None => Err("not connected".to_owned()),
                        };
                        match result {
                            Ok(channel) => send(&events, Ev::ContactUri(channel_uri(&channel))),
                            Err(error) => send(&events, Ev::Action {
                                what: "channel",
                                result: Err(error),
                            }),
                        }
                    }
                    Cmd::SetFavorite { key, favorite } => {
                        let result = match session.as_ref() {
                            Some(current) => set_favorite(current, &key, favorite).await,
                            None => Err("not connected".to_owned()),
                        };
                        if result.is_ok() {
                            if let Some(current) = session.as_ref() {
                                send(&events, Ev::Contacts(contacts_of(current).await));
                            }
                        }
                        send(&events, Ev::Action { what: "favorite", result });
                    }
                    Cmd::SetOther {
                        auto_add,
                        telemetry_base,
                        telemetry_loc,
                        telemetry_env,
                        adv_loc,
                        multi_acks,
                    } => {
                        let params = OtherParams {
                            manual_add_contacts: !auto_add,
                            telemetry_mode_base: telemetry_base,
                            telemetry_mode_loc: telemetry_loc,
                            telemetry_mode_env: telemetry_env,
                            adv_loc_policy: adv_loc,
                            multi_acks,
                        };
                        let result = match session.as_ref() {
                            Some(current) => current
                                .mc
                                .set_other_params(&params)
                                .await
                                .map_err(|err| err.to_string()),
                            None => Err("not connected".to_owned()),
                        };
                        send(&events, Ev::Action { what: "other", result });
                    }
                    Cmd::Disconnect => {
                        if let Some(old) = session.take() {
                            old.close().await;
                        }
                        send(&events, Ev::Disconnected);
                    }
                }
            }
            _ = battery.tick() => {
                if let Some(current) = session.as_ref() {
                    if let Ok(level) = current.mc.get_bat().await {
                        send(&events, Ev::Battery(level.level));
                    }
                }
            }
            _ = link_check.tick() => {
                // The crate reconnects on its own and reports neither the drop
                // nor the comeback, so the page is told from here.
                if let Some(current) = session.as_mut() {
                    let up = current.mc.is_connected();
                    if current.up && !up {
                        current.up = false;
                        send(&events, Ev::Lost("the device stopped answering".to_owned()));
                    } else if !current.up && up {
                        current.up = true;
                        send(&events, Ev::Reconnected);
                    }
                }
            }
        }
    }

    if let Some(old) = session.take() {
        old.close().await;
    }
}

/// What `open` learned about the device: who the node is, what it holds, and
/// the settings its pages edit.
struct Opened {
    name: String,
    key: PublicKey,
    model: String,
    firmware: String,
    battery: Option<u16>,
    max_contacts: usize,
    max_channels: usize,
    contacts: Vec<ContactItem>,
    channels: Vec<ChannelItem>,
    settings: DeviceSettings,
}

async fn open(port: &str, events: &Sender<Ev>) -> Result<(Opened, Session), String> {
    let options = Options {
        // The firmware answers in well under a second; ten is room for a device
        // that was just plugged in and is still bringing its radio up.
        default_timeout: Duration::from_secs(10),
        // The panel has nothing else to do with the port: a drop is always
        // worth reconnecting.
        auto_reconnect: true,
        max_reconnect_attempts: u32::MAX,
        event_capacity: 4096,
    };
    let mc = MeshCore::create_serial(SerialConfig::new(port), options)
        .await
        .map_err(|err| err.to_string())?;

    // Subscribed before the queue is read, so a message fetched on the way in is
    // not lost between the two.
    let subscription = mc.subscribe();
    mc.start_auto_message_fetching();

    let self_info = mc.self_info().ok_or_else(|| "the node did not answer APP_START".to_owned())?;
    let device: Option<DeviceInfo> = mc.send_device_query().await.ok();
    let level = mc.get_bat().await.ok().map(|battery| battery.level);
    // A companion without a real-time clock would stamp its messages from
    // whatever it had; the host's clock is the one the person reads.
    let _ = mc.set_time(unix_now()).await;
    let default_scope = mc.get_default_flood_scope().await.ok().flatten().map(|scope| scope.name);

    let contacts = mc
        .get_contacts(0)
        .await
        .map_err(|err| format!("the contact list did not come: {err}"))?
        .contacts
        .iter()
        .map(ContactItem::from)
        .collect::<Vec<_>>();

    let max_contacts = device.as_ref().and_then(|info| info.max_contacts).map_or(100, usize::from);
    let max_channels = device.as_ref().and_then(|info| info.max_channels).unwrap_or(8);
    let mut channels = Vec::new();
    for index in 0..max_channels {
        if let Ok(channel) = mc.get_channel(index).await {
            if !channel.is_empty() {
                channels.push(ChannelItem {
                    index: channel.channel_idx,
                    name: channel.channel_name,
                    tag: channel.channel_secret[..4].try_into().unwrap_or([0; 4]),
                });
            }
        }
    }

    let model = device
        .as_ref()
        .and_then(|info| info.model.clone())
        .unwrap_or_else(|| "MeshCore".to_owned());
    let firmware = device.as_ref().and_then(|info| info.ver.clone()).unwrap_or_else(|| {
        device.as_ref().map_or("unknown".to_owned(), |info| format!("v{}", info.fw_ver))
    });

    let other = self_info.other_params();
    let settings = DeviceSettings {
        name: self_info.name.clone(),
        radio: RadioSettings {
            freq_mhz: self_info.radio_freq,
            bw_khz: self_info.radio_bw,
            sf: self_info.radio_sf,
            cr: self_info.radio_cr,
            tx_power: self_info.tx_power,
            max_tx_power: self_info.max_tx_power,
            path_hash: device
                .as_ref()
                .and_then(|info| info.path_hash_mode)
                .map_or(1, |mode| mode + 1),
            repeat: device.as_ref().and_then(|info| info.repeat),
        },
        other: OtherSettings {
            auto_add: !other.manual_add_contacts,
            telemetry_base: other.telemetry_mode_base,
            telemetry_loc: other.telemetry_mode_loc,
            telemetry_env: other.telemetry_mode_env,
            adv_loc: other.adv_loc_policy,
            multi_acks: other.multi_acks,
        },
        default_scope,
    };
    let repeat = settings.radio.repeat;
    let pending = Arc::new(Mutex::new(HashMap::new()));
    let pump = pump_events(subscription, events.clone(), Arc::clone(&pending));
    let opened = Opened {
        name: self_info.name.clone(),
        key: self_info.public_key,
        model,
        firmware,
        battery: level,
        max_contacts,
        max_channels: usize::from(max_channels),
        contacts,
        channels,
        settings,
    };
    Ok((opened, Session { mc, pump, max_channels, repeat, pending, up: true }))
}

/// The node types a nearby scan asks for: repeaters, room servers and sensors.
/// Companions do not answer the control request.
const DISCOVER_FILTER: u8 = 0b0001_1100;

/// Write the modulation, the TX Power and the path hash size in the order the
/// firmware expects, stopping at the first refusal.
async fn apply_radio(
    session: &Session,
    freq_mhz: f64,
    bw_khz: f64,
    sf: u8,
    cr: u8,
    tx_power: i8,
    path_hash: u8,
) -> Result<(), String> {
    session
        .mc
        .set_radio(freq_mhz, bw_khz, sf, cr, session.repeat)
        .await
        .map_err(|err| err.to_string())?;
    session.mc.set_tx_power(tx_power).await.map_err(|err| err.to_string())?;
    if !(1..=3).contains(&path_hash) {
        return Err(format!("path hash {path_hash} bytes, the firmware takes 1 to 3"));
    }
    session.mc.set_path_hash_mode(path_hash - 1).await.map_err(|err| err.to_string())
}

fn send(events: &Sender<Ev>, event: Ev) {
    let _ = events.send(event);
}

/// Forward the client's events to the page for as long as the link lives, and
/// time the pending acks out: the firmware pushes a confirmation only when one
/// arrives, so a direct message the mesh never answers is the client's to give
/// up on.
fn pump_events(
    mut subscription: Subscription,
    events: Sender<Ev>,
    pending: Arc<Mutex<HashMap<u32, Pending>>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        // A timer of its own, not a sleep made fresh each pass: on a busy mesh
        // an event would restart it and unanswered sends would wait forever.
        let mut sweep = tokio::time::interval(ACK_SWEEP);
        sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        sweep.tick().await; // the first tick is immediate
        loop {
            tokio::select! {
                event = subscription.recv() => {
                    let Some(event) = event else { break };
                    let converted = match event {
                        McEvent::ContactMessage(message) => Some(Ev::Message {
                            target: MsgTarget::Prefix(message.pubkey_prefix),
                            text: message.text,
                            at: message.sender_timestamp,
                        }),
                        McEvent::ChannelMessage(message) => Some(Ev::Message {
                            target: MsgTarget::Channel(message.channel_idx),
                            text: message.text,
                            at: message.sender_timestamp,
                        }),
                        McEvent::Battery(status) => Some(Ev::Battery(status.level)),
                        McEvent::DiscoverResponse(response) => Some(Ev::Discovered(DiscoveredItem {
                            kind: match response.node_type {
                                1 => "chat",
                                2 => "rep",
                                3 => "room",
                                4 => "sens",
                                _ => "",
                            },
                            key: response.pubkey.clone(),
                            snr: response.snr,
                            snr_in: response.snr_in,
                        })),
                        McEvent::Ack(ack) => {
                            let waiting = pending.lock().unwrap().remove(&ack.code);
                            waiting.map(|waiting| Ev::Ack {
                                target: waiting.target,
                                text: waiting.text,
                                // A push with no trip time still is a
                                // confirmation; the all-ones trip is the
                                // firmware's failure.
                                delivered: ack.trip_time != Some(u32::MAX),
                            })
                        }
                        _ => None,
                    };
                    if let Some(event) = converted {
                        let _ = events.send(event);
                    }
                }
                _ = sweep.tick() => {
                    let now = Instant::now();
                    let expired: Vec<u32> = {
                        let waiting = pending.lock().unwrap();
                        waiting
                            .iter()
                            .filter(|(_, waiting)| waiting.deadline <= now)
                            .map(|(code, _)| *code)
                            .collect()
                    };
                    for code in expired {
                        if let Some(waiting) = pending.lock().unwrap().remove(&code) {
                            let _ = events.send(Ev::AckTimeout {
                                target: waiting.target,
                                text: waiting.text,
                            });
                        }
                    }
                }
            }
        }
    })
}

async fn refresh(session: &Session, events: &Sender<Ev>) {
    let mut channels = Vec::new();
    for index in 0..session.max_channels {
        if let Ok(channel) = session.mc.get_channel(index).await {
            if !channel.is_empty() {
                channels.push(ChannelItem {
                    index: channel.channel_idx,
                    name: channel.channel_name,
                    tag: channel.channel_secret[..4].try_into().unwrap_or([0; 4]),
                });
            }
        }
    }
    send(events, Ev::Channels(channels));
    if let Ok(list) = session.mc.get_contacts(0).await {
        send(events, Ev::Contacts(list.contacts.iter().map(ContactItem::from).collect()));
    }
    if let Ok(battery) = session.mc.get_bat().await {
        send(events, Ev::Battery(battery.level));
    }
}

async fn send_msg(
    mc: &MeshCore,
    target: &MsgTarget,
    text: &str,
) -> Result<Option<SentInfo>, String> {
    match target {
        MsgTarget::Contact(key) => {
            mc.send_msg(*key, text, None, 0).await.map(Some).map_err(|err| err.to_string())
        }
        MsgTarget::Prefix(prefix) => {
            mc.send_msg(*prefix, text, None, 0).await.map(Some).map_err(|err| err.to_string())
        }
        MsgTarget::Channel(index) => {
            mc.send_chan_msg(*index, text, None).await.map(|()| None).map_err(|err| err.to_string())
        }
    }
}

fn unix_now() -> u32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|since| since.as_secs() as u32).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_channel_link_carries_its_name_and_secret() {
        let channel = ChannelInfo {
            channel_idx: 0,
            channel_name: "Public".to_owned(),
            channel_secret: [0x8b; 16],
        };
        assert_eq!(
            channel_uri(&channel),
            "meshcore://channel/add?name=Public&secret=8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b"
        );
    }

    #[test]
    fn a_contact_card_is_the_phone_app_s_own_format() {
        let contact = ContactItem {
            key: PublicKey::new([0xdd; 32]),
            prefix: [0xdd; 6],
            name: "UZAO Yasenevo 1".to_owned(),
            favorite: false,
            kind: "rep",
        };
        assert_eq!(
            contact_card(&contact),
            format!(
                "meshcore://contact/add?name=UZAO+Yasenevo+1&public_key={}&type=2",
                "dd".repeat(32)
            )
        );
    }

    #[test]
    fn a_card_percent_encodes_a_utf8_name_as_the_phone_app_does() {
        let contact = ContactItem {
            key: PublicKey::new([0; 32]),
            prefix: [0; 6],
            name: "Серпухов🌅".to_owned(),
            favorite: false,
            kind: "chat",
        };
        assert_eq!(
            contact_card(&contact),
            format!(
                "meshcore://contact/add?name=%D0%A1%D0%B5%D1%80%D0%BF%D1%83%D1%85%D0%BE%D0%B2%F0%9F%8C%85&public_key={}&type=1",
                "00".repeat(32)
            )
        );
    }

    /// The real thing, against a board on `MESHCORE_PORT` (default
    /// `/dev/ttyACM0`). Ignored by default because it needs hardware and opens a
    /// serial port; run it with
    ///
    /// ```sh
    /// MESHCORE_SEND=1 cargo test a_board_opens -- --ignored --nocapture
    /// ```
    ///
    /// `MESHCORE_SEND=1` also puts one short message on the first channel, which
    /// is the only way to prove the send path end to end.
    #[test]
    #[ignore = "needs a MeshCore companion on a serial port"]
    fn a_board_opens_and_answers() {
        let port = std::env::var("MESHCORE_PORT").unwrap_or_else(|_| "/dev/ttyACM0".to_owned());
        let link = spawn();
        link.send(Cmd::Connect { port: port.clone() });
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut opened = None;
        let mut contacts = None;
        let mut channels = None;
        while Instant::now() < deadline {
            match link.poll() {
                Some(Ev::Opened { name, model, firmware, battery, .. }) => {
                    opened = Some((name, model, firmware, battery));
                }
                Some(Ev::Contacts(list)) => contacts = Some(list),
                Some(Ev::Channels(list)) => {
                    channels = Some(list);
                    break;
                }
                Some(Ev::Failed { port, error }) => panic!("{port}: {error}"),
                Some(_) => {}
                None => thread::sleep(Duration::from_millis(100)),
            }
        }
        let (name, model, firmware, battery) = opened.expect("the node never said who it is");
        let contacts = contacts.expect("no contact list");
        let channels = channels.expect("no channel list");
        eprintln!(
            "{port}: {name} ({model}, {firmware}, {battery:?} mV), {} contacts, channels {:?}",
            contacts.len(),
            channels
        );
        assert!(!name.is_empty());

        if std::env::var_os("MESHCORE_SEND").is_some() && !channels.is_empty() {
            let index = channels[0].index;
            let text = "meshcore-flipper link test";
            link.send(Cmd::Send { target: MsgTarget::Channel(index), text: text.to_owned() });
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut sent = false;
            while Instant::now() < deadline {
                match link.poll() {
                    Some(Ev::Sent { .. }) => {
                        sent = true;
                        break;
                    }
                    Some(Ev::SendFailed { error, .. }) => panic!("send refused: {error}"),
                    Some(_) => {}
                    None => thread::sleep(Duration::from_millis(100)),
                }
            }
            assert!(sent, "the device never acknowledged the message");
            eprintln!("sent {text:?} on channel {index}");
        }
        link.send(Cmd::Disconnect);
    }
}

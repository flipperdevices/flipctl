//! The paired Bluetooth devices, from BlueZ on the system bus.
//!
//! One `GetManagedObjects` call lists every device BlueZ knows with its properties;
//! the paired ones are the ones an app can use. `watch` forwards BlueZ's signals,
//! a device paired, connected or removed among them, so the list is read again only
//! when something happened. BlueZ not running is no devices, not an error.

use std::collections::HashMap;

use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub use flipper_data::bluetooth::BtDevice;

const BUS: &str = "org.bluez";
const DEVICE: &str = "org.bluez.Device1";

type Props = HashMap<String, OwnedValue>;
type Managed = HashMap<OwnedObjectPath, HashMap<String, Props>>;

fn str_of(p: &Props, k: &str) -> String {
    match p.get(k).map(|v| &**v) {
        Some(Value::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

fn bool_of(p: &Props, k: &str) -> bool {
    p.get(k).and_then(|v| bool::try_from(&**v).ok()).unwrap_or(false)
}

/// The paired devices, connected first, then by name.
pub fn devices(conn: &Connection) -> Vec<BtDevice> {
    let managed: Managed = match Proxy::new(conn, BUS, "/", "org.freedesktop.DBus.ObjectManager")
        .and_then(|om| om.call("GetManagedObjects", &()))
    {
        Ok(managed) => managed,
        Err(_) => return Vec::new(),
    };
    let mut all: Vec<BtDevice> = managed
        .values()
        .filter_map(|ifaces| ifaces.get(DEVICE))
        .filter(|p| bool_of(p, "Paired"))
        .map(|p| BtDevice {
            address: str_of(p, "Address"),
            name: str_of(p, "Alias"),
            icon: str_of(p, "Icon"),
            connected: bool_of(p, "Connected"),
        })
        .collect();
    all.sort_by(|a, b| (!a.connected, &a.name).cmp(&(!b.connected, &b.name)));
    all
}

/// Call `told` for every signal BlueZ sends, until it returns false or the bus
/// goes away. Blocks: run it on a thread of its own.
pub fn watch(conn: &Connection, mut told: impl FnMut() -> bool) -> zbus::Result<()> {
    let rule =
        zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(BUS)?.build();
    for message in MessageIterator::for_match_rule(rule, conn, Some(64))? {
        if message.is_err() || !told() {
            break;
        }
    }
    Ok(())
}

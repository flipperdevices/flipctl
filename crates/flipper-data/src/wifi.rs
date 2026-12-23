//! Wi-Fi networks: what a scan finds, what this device has saved, and the details
//! of the one in use.

/// One network the radio can see, deduplicated by SSID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Network {
    pub ssid: String,
    /// 0-100, as nmcli reports it.
    pub signal: i32,
    /// Raw SECURITY field, e.g. "WPA2", "WPA1 WPA2", "WPA2 802.1X", or empty for
    /// an open network. Interpreted where it is drawn, not here.
    pub security: String,
}

/// The scan list, and whether it can be believed yet.
///
/// `ready` is the whole reason this is a struct: an empty list means "nothing in
/// range" only once a scan has actually completed, and until then the modal has to
/// keep showing its spinner rather than claiming the air is empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub ready: bool,
    pub networks: Vec<Network>,
}

/// A profile NetworkManager has saved, i.e. a network this device has joined.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    /// The connection's name, which is what every nmcli call takes.
    pub name: String,
    /// The on-air name. Usually the same as `name`, but they can differ.
    pub ssid: String,
    /// Raw `802-11-wireless-security.key-mgmt`, e.g. "wpa-psk", "sae", or empty.
    pub security: String,
    pub autoconnect: bool,
    /// `connection.timestamp`, or 0 for a profile that has never connected.
    pub last_connected: i64,
}

/// One address family's settings, as configured and as assigned.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Family {
    /// "auto", "manual", "disabled", as nmcli names them.
    pub method: String,
    pub gateway: String,
    /// Comma-separated, straight from nmcli.
    pub dns: String,
    /// Assigned addresses. Empty for a profile that is not active: those keys only
    /// exist while there is a link.
    pub addresses: Vec<String>,
}

/// Everything the verbose page shows about one profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// The connection name this was read with.
    pub name: String,
    pub autoconnect: bool,
    /// The PSK, when it was asked for and the profile has one. Empty for an open
    /// network, and for a read that did not ask for secrets.
    pub password: String,
    pub ipv4: Family,
    pub ipv6: Family,
    /// False when the read failed, which is a profile that has gone or an nmcli
    /// that is not there. Distinct from a profile that is merely not active.
    pub known: bool,
}

/// The profile to join `ssid` with, if this device already has one.
///
/// Looked up by both the on-air name and the profile's own name, as the
/// prototype's map is: for a profile made by joining a network the two are the
/// same, but they can differ, and either should find it. Connecting by the
/// profile's name is what reuses its passphrase, which is what lets a network the
/// device already knows be joined from the list without being asked again.
pub fn saved_match(saved: &[Saved], ssid: &str) -> Option<String> {
    saved.iter().find(|s| s.ssid == ssid || s.name == ssid).map(|s| s.name.clone())
}

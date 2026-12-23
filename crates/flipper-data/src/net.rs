//! What NetworkManager says about the network as a whole.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Net {
    /// Both radios off. `nmcli radio all off` is what sets it.
    pub airplane: bool,
    pub wifi_enabled: bool,
    pub wifi_connected: bool,
    /// NetworkManager is bringing a Wi-Fi connection up: from scanning's end through
    /// association, authentication and the address.
    pub wifi_connecting: bool,
    /// Empty when not connected, or when the active connection has no name.
    pub ssid: String,
    /// NetworkManager's overall answer, which is the best any interface gets.
    pub connectivity: Connectivity,
    /// Some interface is behind a captive portal. Not the same as the overall answer
    /// being one: with a cable online beside a portal's Wi-Fi, the whole is full and
    /// only the Wi-Fi says portal.
    pub portal: bool,
}

/// How far NetworkManager's own check gets: it fetches a known page and compares
/// what comes back, so a network that answers with something else is behind a
/// captive portal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Connectivity {
    #[default]
    Unknown,
    None,
    Portal,
    Limited,
    Full,
}

impl Connectivity {
    /// nmcli's word for it.
    pub fn parse(word: &str) -> Self {
        match word.trim() {
            "none" => Self::None,
            "portal" => Self::Portal,
            "limited" => Self::Limited,
            "full" => Self::Full,
            _ => Self::Unknown,
        }
    }
}

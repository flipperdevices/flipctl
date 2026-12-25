//! The paired Bluetooth devices, as `flipper_sys::bluetooth::devices` finds them.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtDevice {
    /// `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    /// What the device calls itself, or what it was renamed to.
    pub name: String,
    /// BlueZ's icon name for its class: `audio-headphones`, `input-keyboard`.
    pub icon: String,
    pub connected: bool,
}

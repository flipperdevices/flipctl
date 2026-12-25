//! The network interfaces an app can use, as `flipper_sys::iface::scan` finds them.

/// What an interface is, which is what its row calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IfaceKind {
    Ethernet,
    Wifi,
    Modem,
    /// A network over USB: a phone sharing its connection, or a PC on the Flipper's
    /// own USB gadget.
    Usb,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Iface {
    /// The kernel's name: `end0`, `wlan0`.
    pub name: String,
    pub kind: IfaceKind,
    /// Something at the other end: a cable with a link, an access point joined.
    pub carrier: bool,
}

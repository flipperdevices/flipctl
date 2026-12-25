//! The serial ports an app can open, as `flipper_sys::serial::scan` finds them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialKind {
    /// A UART on the external GPIO header, enabled in GPIO Header settings.
    Header,
    /// A USB serial adapter or a device with a CDC ACM port.
    Usb,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialPort {
    /// The node an app opens: `/dev/ext_uart5`, `/dev/ttyUSB0`.
    pub path: String,
    pub kind: SerialKind,
    /// The header's bus, `UART5`, or what a USB device calls itself.
    pub name: String,
}

//! Choosing a serial port: a UART on the external header, or a USB serial device.

use flipper_data::serial::{SerialKind, SerialPort};
use flipper_gfx::font::ascii;

use crate::device::{numbered, Device, Kind};

/// What a USB serial device is called when it does not say.
pub const USB_SERIAL: &str = "USB Serial";

/// The header's ports first, then the USB ones under their own names.
pub fn devices(ports: &[SerialPort]) -> Vec<Device> {
    let mut sorted: Vec<&SerialPort> = ports.iter().collect();
    sorted.sort_by_key(|p| p.kind != SerialKind::Header);
    numbered(
        sorted
            .into_iter()
            .map(|p| match p.kind {
                SerialKind::Header => Device {
                    name: p.path.clone(),
                    label: format!("Header {}", p.name),
                    kind: Kind::HeaderUart,
                },
                SerialKind::Usb => Device {
                    name: p.path.clone(),
                    label: if p.name.is_empty() { USB_SERIAL.into() } else { ascii(&p.name) },
                    kind: Kind::UsbSerial,
                },
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_first_and_usb_by_name() {
        let port = |path: &str, kind, name: &str| SerialPort {
            path: path.into(),
            kind,
            name: name.into(),
        };
        let found: Vec<_> = devices(&[
            port("/dev/ttyUSB0", SerialKind::Usb, "CP2102 USB to UART Bridge Controller"),
            port("/dev/ttyACM0", SerialKind::Usb, ""),
            port("/dev/ext_uart5", SerialKind::Header, "UART5"),
        ])
        .into_iter()
        .map(|d| (d.label, d.kind))
        .collect();
        assert_eq!(
            found,
            [
                ("Header UART5".into(), Kind::HeaderUart),
                ("CP2102 USB to UART Bridge Controller".into(), Kind::UsbSerial),
                (USB_SERIAL.into(), Kind::UsbSerial),
            ]
        );
    }
}

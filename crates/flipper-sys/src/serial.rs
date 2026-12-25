//! The serial ports there are: the header's UARTs and USB serial devices.
//!
//! The header's UARTs are the `/dev/ext_uart*` links udev makes for the buses GPIO
//! Header settings enabled; every other on-board UART, the debug console's
//! included, is not an app's. USB ones are `ttyUSB*` and `ttyACM*`, named by the
//! USB device they belong to. The Flipper's own gadget port, `ttyGS0`, is the PC's
//! way in and is not listed.

use std::fs;
use std::path::{Path, PathBuf};

pub use flipper_data::serial::{SerialKind, SerialPort};

/// Where to read from: the real system, or a tree a test made.
pub struct Sys {
    pub dev: PathBuf,
    pub tty: PathBuf,
}

impl Default for Sys {
    fn default() -> Self {
        Self { dev: "/dev".into(), tty: "/sys/class/tty".into() }
    }
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

/// The header's ports first, by bus, then the USB ones by node.
pub fn scan(sys: &Sys) -> Vec<SerialPort> {
    let header = names(&sys.dev).into_iter().filter_map(|n| {
        let bus = n.strip_prefix("ext_uart")?.to_string();
        Some(SerialPort {
            path: sys.dev.join(&n).to_string_lossy().into_owned(),
            kind: SerialKind::Header,
            name: format!("UART{bus}"),
        })
    });
    let usb = names(&sys.tty)
        .into_iter()
        .filter(|n| n.starts_with("ttyUSB") || n.starts_with("ttyACM"))
        .map(|n| {
            let real = fs::canonicalize(sys.tty.join(&n).join("device")).unwrap_or_default();
            let name = real
                .ancestors()
                .find(|a| a.join("idVendor").exists())
                .map(|a| read(a.join("product")))
                .unwrap_or_default();
            SerialPort {
                path: sys.dev.join(&n).to_string_lossy().into_owned(),
                kind: SerialKind::Usb,
                name,
            }
        });
    header.chain(usb).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn the_header_and_usb_ports_and_nothing_else() {
        let root = std::env::temp_dir().join(format!("flipper-serial-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (dev, tty, devices) = (root.join("dev"), root.join("tty"), root.join("devices"));
        for n in ["ttyS2", "ext_uart5", "ext_uart2", "ttyUSB0", "ttyACM0", "ttyGS0"] {
            write(&dev.join(n), "");
        }
        fs::create_dir_all(&tty).unwrap();
        let usb = |node: &str, under: &str, product: &str| {
            let usbdev = devices.join(under);
            write(&usbdev.join("idVendor"), "10c4");
            write(&usbdev.join("product"), product);
            let iface = usbdev.join("1-1:1.0");
            fs::create_dir_all(&iface).unwrap();
            let t = devices.join("class").join(node);
            fs::create_dir_all(&t).unwrap();
            std::os::unix::fs::symlink(&iface, t.join("device")).unwrap();
            std::os::unix::fs::symlink(&t, tty.join(node)).unwrap();
        };
        usb("ttyUSB0", "usb1/1-1", "CP2102 USB to UART Bridge Controller");
        usb("ttyACM0", "usb1/1-2", "Pico");
        for n in ["ttyS2", "ttyGS0"] {
            fs::create_dir_all(tty.join(n)).unwrap();
        }

        let found: Vec<_> =
            scan(&Sys { dev: dev.clone(), tty }).into_iter().map(|p| (p.kind, p.name)).collect();
        assert_eq!(
            found,
            [
                (SerialKind::Header, "UART2".into()),
                (SerialKind::Header, "UART5".into()),
                (SerialKind::Usb, "Pico".into()),
                (SerialKind::Usb, "CP2102 USB to UART Bridge Controller".into()),
            ]
        );
        fs::remove_dir_all(&root).unwrap();
    }
}

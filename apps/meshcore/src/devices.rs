//! USB serial device discovery.
//!
//! A MeshCore companion is an ordinary USB CDC/ACM device - there is no single
//! VID:PID to look for, since the firmware runs on dozens of boards - so the
//! picker lists every USB serial port with the names the system gives it, and the
//! person chooses. What a port *is* comes from sysfs rather than from enumeration
//! order: `/dev/ttyACM0` says nothing about which board answered it, and two boards
//! on a hub swap numbers between boots.
//!
//! The transport interface is a USB one today. TCP and BLE are what the protocol
//! library already speaks; adding them means a second `Port` kind and a second
//! `Cmd::Connect` payload, not a second picker.

use std::path::{Path, PathBuf};

/// One serial port as the system describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    /// `/dev/ttyACM0` and friends.
    pub device: PathBuf,
    /// The USB product string, e.g. `HT-n5262`.
    pub product: Option<String>,
    /// The maker's string, when the board carries one.
    pub manufacturer: Option<String>,
    /// The board's own serial number, which survives a re-enumeration.
    pub serial: Option<String>,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
}

impl Port {
    /// The name the picker shows: the product, else the maker, else the port kind.
    pub fn label(&self) -> String {
        self.product
            .clone()
            .or_else(|| self.manufacturer.clone())
            .unwrap_or_else(|| "USB serial".to_owned())
    }

    /// The row's status: the port. The tty alone, not the CDC interface's name:
    /// the row already carries the product and the serial, and `ttyACM0` is what
    /// the person picks.
    pub fn tty(&self) -> String {
        self.device
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.device.display().to_string())
    }

    /// The last eight characters of the serial string: enough to tell two boards
    /// of one model apart in a 224px row, and stable across a re-plug.
    pub fn short_serial(&self) -> String {
        let serial = self.serial.as_deref().unwrap_or("");
        let tail: String = serial.chars().rev().take(8).collect();
        tail.chars().rev().collect()
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn read_hex_u16(path: &Path) -> Option<u16> {
    let text = read_trimmed(path)?;
    u16::from_str_radix(text.trim_start_matches("0x"), 16).ok()
}

/// Describe one tty through the sysfs node it points at.
///
/// A tty's `device` link lands on the interface node (CDC) or on the port node
/// (a USB-serial bridge); the node carrying `idVendor` is the device itself, one
/// or two parents up. Walking a few levels covers both layouts without naming
/// either.
fn describe_at(sys_tty: &Path, device: &Path) -> Option<Port> {
    let name = device.file_name()?.to_str()?;
    let link = sys_tty.join(name).join("device");
    let real = std::fs::canonicalize(&link).ok()?;

    let mut dir = Some(real.as_path());
    let mut found = None;
    for _ in 0..4 {
        let Some(at) = dir else { break };
        if let (Some(vid), Some(pid)) =
            (read_hex_u16(&at.join("idVendor")), read_hex_u16(&at.join("idProduct")))
        {
            found = Some((
                vid,
                pid,
                read_trimmed(&at.join("product")),
                read_trimmed(&at.join("manufacturer")),
                read_trimmed(&at.join("serial")),
            ));
            break;
        }
        dir = at.parent();
    }
    let (vid, pid, product, manufacturer, serial) = found.unwrap_or_default();

    Some(Port {
        device: device.to_path_buf(),
        product,
        manufacturer,
        serial,
        vid: (vid != 0).then_some(vid),
        pid: (pid != 0).then_some(pid),
    })
}

/// Every tty under `dev_dir` with a USB parent, in a stable order.
fn discover_in(sys_tty: &Path, dev_dir: &Path) -> Vec<Port> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dev_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("ttyACM") || name.starts_with("ttyUSB")) {
            continue;
        }
        let path = dev_dir.join(name.as_ref());
        if let Some(info) = describe_at(sys_tty, &path) {
            out.push(info);
        }
    }
    out.sort_by(|a, b| a.device.cmp(&b.device));
    out.dedup_by(|a, b| a.device == b.device);
    out
}

/// The USB serial ports attached right now.
pub fn discover() -> Vec<Port> {
    discover_in(Path::new("/sys/class/tty"), Path::new("/dev"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-devices").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn a_usb_device_is_described_through_its_interface() {
        // root/usb is the USB device; 1-3:1.0 is its CDC interface; the tty's
        // `device` link points at the interface, as sysfs does.
        let root = scratch("one");
        let dev = root.join("usb");
        let interface = dev.join("1-3:1.0");
        std::fs::create_dir_all(&interface).unwrap();
        std::fs::create_dir_all(root.join("class/tty/ttyACM0")).unwrap();
        std::fs::create_dir_all(root.join("dev")).unwrap();
        std::fs::write(dev.join("idVendor"), "0483\n").unwrap();
        std::fs::write(dev.join("idProduct"), "5740\n").unwrap();
        std::fs::write(dev.join("product"), "MeshCore T114\n").unwrap();
        std::fs::write(dev.join("manufacturer"), "Heltec\n").unwrap();
        std::fs::write(dev.join("serial"), "47A00CAF7896D2E5\n").unwrap();
        std::fs::write(interface.join("interface"), "MeshCore CLI\n").unwrap();
        std::os::unix::fs::symlink(&interface, root.join("class/tty/ttyACM0/device")).unwrap();
        std::fs::write(root.join("dev/ttyACM0"), "").unwrap();

        let ports = discover_in(&root.join("class/tty"), &root.join("dev"));
        assert_eq!(ports.len(), 1);
        let port = &ports[0];
        assert_eq!(port.device, root.join("dev/ttyACM0"));
        assert_eq!(port.label(), "MeshCore T114");
        assert_eq!(port.short_serial(), "7896D2E5");
        assert_eq!((port.vid, port.pid), (Some(0x0483), Some(0x5740)));
        assert_eq!(port.tty(), "ttyACM0");
    }

    #[test]
    fn a_non_usb_tty_is_not_offered() {
        let root = scratch("two");
        std::fs::create_dir_all(root.join("class/tty/ttyACM7")).unwrap();
        std::fs::create_dir_all(root.join("dev")).unwrap();
        std::fs::write(root.join("dev/ttyACM7"), "").unwrap();
        // No `device` link: canonicalize fails and the port is skipped.
        assert!(discover_in(&root.join("class/tty"), &root.join("dev")).is_empty());
    }

    #[test]
    fn a_board_without_a_product_still_has_a_label() {
        let port = Port {
            device: PathBuf::from("/dev/ttyUSB0"),
            product: None,
            manufacturer: None,
            serial: None,
            vid: Some(0x10c4),
            pid: Some(0xea60),
        };
        assert_eq!(port.label(), "USB serial");
        assert_eq!(port.short_serial(), "");
        assert_eq!(port.tty(), "ttyUSB0");
    }

    /// The live check: runs where boards are attached, and says what it saw.
    #[test]
    fn discovery_lists_attached_ports_without_a_panic() {
        for port in discover() {
            assert!(!port.tty().is_empty());
            assert!(port.vid.is_some(), "{:?} has no USB parent", port.device);
        }
    }
}

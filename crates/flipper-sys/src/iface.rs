//! The network interfaces there are, from `/sys/class/net`.
//!
//! Only interfaces with hardware under them: the loopback, bridges, tunnels and
//! veths all live under `/sys/devices/virtual` and are not somewhere an app sends
//! its traffic by choice.

use std::fs;
use std::path::{Path, PathBuf};

pub use flipper_data::iface::{Iface, IfaceKind};

/// Drivers of a phone or a PC sharing its connection over USB.
const USB_NET: &[&str] = &["rndis_host", "cdc_ncm", "cdc_ether", "cdc_eem", "ipheth"];

/// Drivers of a cellular modem's data interface.
const MODEM: &[&str] = &["qmi_wwan", "cdc_mbim", "mhi_net", "mhi_wwan_mbim"];

/// Every interface with hardware under it, sorted by name. `root` is
/// `/sys/class/net`, or a tree a test made.
pub fn scan(root: &Path) -> Vec<Iface> {
    let mut all: Vec<Iface> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| iface(&e.path()))
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

pub fn sys() -> PathBuf {
    "/sys/class/net".into()
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn iface(dir: &Path) -> Option<Iface> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let real = fs::canonicalize(dir).ok()?;
    let path = real.to_string_lossy();
    if path.contains("/virtual/") {
        return None;
    }
    let driver = fs::read_link(dir.join("device/driver"))
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let devtype = read(dir.join("uevent"))
        .lines()
        .find_map(|l| l.strip_prefix("DEVTYPE=").map(str::to_string))
        .unwrap_or_default();
    let kind = if dir.join("wireless").exists() || dir.join("phy80211").exists() {
        IfaceKind::Wifi
    } else if devtype == "wwan" || MODEM.contains(&driver.as_str()) {
        IfaceKind::Modem
    } else if USB_NET.contains(&driver.as_str()) || path.contains("gadget") {
        IfaceKind::Usb
    } else {
        IfaceKind::Ethernet
    };
    // `carrier` cannot be read while the interface is down, which is no carrier.
    let carrier = read(dir.join("carrier")) == "1";
    Some(Iface { name, kind, carrier })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A Flipper with its Ethernet, its Wi-Fi joined, a modem, a phone tethered, the
    /// USB gadget with no PC, and the loopback and a bridge, which are not listed.
    #[test]
    fn interfaces_are_named_for_what_they_are() {
        let root = std::env::temp_dir().join(format!("flipper-iface-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let class = root.join("class");
        let devices = root.join("devices");
        fs::create_dir_all(&class).unwrap();
        let add = |name: &str, under: &str, driver: Option<&str>, carrier: &str, uevent: &str| {
            let real = devices.join(under).join("net").join(name);
            write(&real.join("carrier"), carrier);
            write(&real.join("uevent"), uevent);
            if let Some(driver) = driver {
                let d = devices.join("drivers").join(driver);
                fs::create_dir_all(&d).unwrap();
                fs::create_dir_all(real.join("device")).unwrap();
                std::os::unix::fs::symlink(&d, real.join("device/driver")).unwrap();
            }
            std::os::unix::fs::symlink(&real, class.join(name)).unwrap();
            real
        };
        add("end0", "platform/2a220000.ethernet", Some("rk_gmac-dwmac"), "1", "INTERFACE=end0\n");
        let wlan =
            add("wlan0", "platform/pcie/0000:01:00.0", Some("mt7921e"), "1", "DEVTYPE=wlan\n");
        fs::create_dir_all(wlan.join("phy80211")).unwrap();
        add("wwan0", "platform/usb/1-1:1.4", Some("qmi_wwan"), "1", "DEVTYPE=wwan\n");
        add("usb1", "platform/usb/2-1:1.0", Some("rndis_host"), "1", "");
        add("usb0", "platform/23000000.usb/gadget.0", None, "", "");
        add("lo", "virtual", None, "1", "");
        add("br0", "virtual", None, "1", "DEVTYPE=bridge\n");

        let found: Vec<_> = scan(&class).into_iter().map(|i| (i.name, i.kind, i.carrier)).collect();
        assert_eq!(
            found,
            [
                ("end0".into(), IfaceKind::Ethernet, true),
                ("usb0".into(), IfaceKind::Usb, false),
                ("usb1".into(), IfaceKind::Usb, true),
                ("wlan0".into(), IfaceKind::Wifi, true),
                ("wwan0".into(), IfaceKind::Modem, true),
            ]
        );
        fs::remove_dir_all(&root).unwrap();
    }
}

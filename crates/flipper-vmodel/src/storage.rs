//! Choosing a disk: the board's own storage, an SD card, a USB drive.
//!
//! What `flipper_sys::storage::scan` found comes in as `Disk`s; each is offered by
//! what it is and, when it is mounted, how much room it has left, so two USB drives
//! read apart. Which disks are offered is the app's: one that saves files passes
//! only the mounted ones, Disk Benchmark passes them all.

use std::path::Path;

use flipper_data::storage::{Bus, Disk};

use crate::apps::human_size;
use crate::device::{numbered, Device, Kind};

pub const INTERNAL: &str = "Internal";
pub const SD_CARD: &str = "SD Card";
pub const USB_DRIVE: &str = "USB Drive";
pub const NVME: &str = "NVMe Drive";
pub const SATA: &str = "SATA Drive";

/// The disks, the board's own first, as rows offer them. `home` decides which
/// partition's free space is shown, as `Disk::target` decides where files go.
pub fn devices(disks: &[Disk], home: &Path) -> Vec<Device> {
    let mut ranked: Vec<(usize, Device)> = disks
        .iter()
        .map(|disk| {
            let (rank, label, kind) = match disk.bus {
                Bus::Ufs | Bus::Emmc => (0, INTERNAL, Kind::Internal),
                Bus::Sd => (1, SD_CARD, Kind::SdCard),
                Bus::Usb => (2, USB_DRIVE, Kind::UsbDrive),
                Bus::Nvme => (3, NVME, Kind::Internal),
                Bus::Sata | Bus::Other => (4, SATA, Kind::Internal),
            };
            let label = match disk.target(home).and_then(|p| p.free) {
                Some(free) => format!("{label} {}", human_size(free)),
                None => label.to_string(),
            };
            (rank, Device { name: disk.name.clone(), label, kind })
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    numbered(ranked.into_iter().map(|(_, d)| d).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_data::storage::Part;
    use std::path::PathBuf;

    fn disk(name: &str, bus: Bus, mount: Option<&str>, free: Option<u64>) -> Disk {
        let part = Part {
            name: format!("{name}1"),
            size: 32 << 30,
            fs: "ext4".into(),
            label: String::new(),
            mounts: mount.map(PathBuf::from).into_iter().collect(),
            free,
        };
        Disk {
            name: name.into(),
            bus,
            model: String::new(),
            link: String::new(),
            size: 32 << 30,
            parts: vec![part],
        }
    }

    #[test]
    fn the_board_comes_first_and_room_is_shown_when_mounted() {
        let disks = [
            disk("sde", Bus::Usb, Some("/media/user/stick"), Some(12 << 30)),
            disk("mmcblk0", Bus::Sd, None, None),
            disk("sda", Bus::Ufs, Some("/"), Some(41 << 30)),
        ];
        let found: Vec<_> = devices(&disks, Path::new("/home/user"))
            .into_iter()
            .map(|d| (d.name, d.label, d.kind))
            .collect();
        assert_eq!(
            found,
            [
                ("sda".into(), "Internal 41 GB".into(), Kind::Internal),
                ("mmcblk0".into(), SD_CARD.into(), Kind::SdCard),
                ("sde".into(), "USB Drive 12 GB".into(), Kind::UsbDrive),
            ]
        );
    }

    #[test]
    fn two_drives_alike_are_numbered() {
        let disks = [disk("sde", Bus::Usb, None, None), disk("sdf", Bus::Usb, None, None)];
        let labels: Vec<_> = devices(&disks, Path::new("/")).into_iter().map(|d| d.label).collect();
        assert_eq!(labels, [USB_DRIVE, "USB Drive 2"]);
    }
}

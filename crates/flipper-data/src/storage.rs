//! The disks an app can use, as `flipper_sys::storage::scan` finds them.

use std::path::{Path, PathBuf};

/// Filesystems a file cannot go in, or that cannot be written.
pub const UNUSABLE: &[&str] = &[
    "swap",
    "crypto_LUKS",
    "LVM2_member",
    "linux_raid_member",
    "iso9660",
    "squashfs",
    "erofs",
    "udf",
];

/// What a disk is, from the bus it hangs off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bus {
    Ufs,
    Emmc,
    Sd,
    Usb,
    Nvme,
    Sata,
    Other,
}

impl Bus {
    /// The short name Disk Benchmark's rows use.
    pub fn name(self) -> &'static str {
        match self {
            Bus::Ufs => "UFS",
            Bus::Emmc => "eMMC",
            Bus::Sd => "SD card",
            Bus::Usb => "USB",
            Bus::Nvme => "NVMe",
            Bus::Sata => "SATA",
            Bus::Other => "Disk",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    /// The kernel's name: `sda`, `mmcblk0`.
    pub name: String,
    pub bus: Bus,
    pub model: String,
    /// How it is connected, as fast as the bus says.
    pub link: String,
    pub size: u64,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub size: u64,
    pub fs: String,
    pub label: String,
    /// Where it is mounted writable.
    pub mounts: Vec<PathBuf>,
    /// Bytes free at its first mount, when it is mounted.
    pub free: Option<u64>,
}

impl Disk {
    /// The partition a file goes on: one already mounted where it can, the one
    /// holding `home` first, then the largest with a filesystem.
    pub fn target(&self, home: &Path) -> Option<&Part> {
        let usable =
            || self.parts.iter().filter(|p| !p.fs.is_empty() && !UNUSABLE.contains(&p.fs.as_str()));
        usable()
            .filter(|p| p.mounts.iter().any(|m| home.starts_with(m)))
            .chain(usable().filter(|p| !p.mounts.is_empty()).max_by_key(|p| p.size))
            .chain(usable().max_by_key(|p| p.size))
            .next()
    }

    /// Where a file can be written today: the target's first mount.
    pub fn mounted(&self, home: &Path) -> Option<&Path> {
        self.target(home)?.mounts.first().map(PathBuf::as_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_disk_has_no_target() {
        let part = Part {
            name: "sdf1".into(),
            size: 8 << 30,
            fs: "swap".into(),
            label: String::new(),
            mounts: vec![],
            free: None,
        };
        let disk = Disk {
            name: "sdf".into(),
            bus: Bus::Usb,
            model: String::new(),
            link: String::new(),
            size: 8 << 30,
            parts: vec![part],
        };
        assert_eq!(disk.target(Path::new("/home/user")), None);
    }
}

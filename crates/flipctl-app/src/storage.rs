//! The disk row, kept current as drives come and go and are mounted.
//!
//! The kernel announces a disk and its partitions over its uevent socket; the mount
//! that usually follows a moment later is flagged on the mount table. Free space
//! drifts on its own, so the disks are listed again every few seconds as well.

use std::path::PathBuf;
use std::time::Duration;

pub use flipper_sys::storage::{Bus, Disk, Part};
pub use flipper_vmodel::storage::*;

use crate::devices::{uevent_of, Signal, Watched, UEVENT};

/// How often free space is read again while nothing else happens.
const FREE_EVERY: Duration = Duration::from_secs(10);

/// The disks, offered by what they are and the room left under `home`'s rules.
pub fn watch() -> Watched<Disk> {
    let signals = vec![
        Signal::Netlink { protocol: UEVENT, groups: 1, matters: |m| uevent_of(m, "block") },
        Signal::Flagged("/proc/self/mountinfo".into()),
    ];
    let sys = || flipper_sys::storage::scan(&flipper_sys::storage::Sys::default());
    Watched::watch("storage devices", signals, Some(FREE_EVERY), sys, offer())
}

/// What `watch` offers, for an app's tests to feed with `Watched::idle`.
pub fn offer() -> impl Fn(&[Disk]) -> Vec<crate::devices::Device> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()));
    move |disks| devices(disks, &home)
}

//! The input device row, kept current as devices are plugged in, paired or removed.

pub use flipper_sys::input::{InputDevice, InputKind};
pub use flipper_vmodel::input::*;

use crate::devices::{uevent_of, Signal, Watched, UEVENT};

/// The devices `filter` keeps. The kinds are copied, so the filter need not
/// outlive the call.
pub fn watch(place: Place, kinds: &[InputKind]) -> Watched<InputDevice> {
    let kinds = kinds.to_vec();
    let signals =
        vec![Signal::Netlink { protocol: UEVENT, groups: 1, matters: |m| uevent_of(m, "input") }];
    let scan = || flipper_sys::input::scan(&flipper_sys::input::sys());
    Watched::watch("input devices", signals, None, scan, move |all: &[InputDevice]| {
        devices(all, Filter { place, kinds: &kinds })
    })
}

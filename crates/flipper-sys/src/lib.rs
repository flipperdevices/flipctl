//! The Flipper One's system, read and changed: network, power, modems, boot profiles
//! and updates, and the status bar's reading of them.
//!
//! Nothing is drawn here and nothing is hosted: the screens are flipper-ui's and the
//! apps flipper-host's, both built on this.

pub mod battery;
#[cfg(feature = "bluetooth")]
pub mod bluetooth;
pub mod boot;
pub mod charging;
pub mod cmd;
pub mod component;
pub mod fetch;
#[cfg(feature = "device")]
pub mod haptic;
pub mod iface;
pub mod input;
pub mod job;
pub mod json;
pub mod leds;
pub mod modem_manager;
pub mod net;
pub mod net_leds;
pub mod netlink;
pub mod nl80211;
pub mod old_flipctl_loader;
pub mod profile_update;
pub mod route_watch;
pub mod rundir;
pub mod serial;
pub mod settings;
pub mod simsel;
pub mod source;
pub mod status;
pub mod storage;
pub mod sysinfo;
pub mod system;
pub mod update;
pub mod usb_pd;
pub mod wake;
pub mod watch;
pub mod wifi;

pub use status::{Ethernet, Status, StatusSource};

//! What flipctl knows about the Flipper One, as plain records.
//!
//! flipper-sys and flipper-host fill these in and re-export them; flipper-vmodel
//! shows them. Nothing here reads or writes anything: no files, no commands, no
//! sockets, no environment. `ci/test.sh` holds it to that.

pub mod app;
pub mod bluetooth;
pub mod boot;
pub mod catalogue;
pub mod component;
pub mod fetch;
pub mod iface;
pub mod input;
pub mod leds;
pub mod modem_manager;
pub mod net;
pub mod net_leds;
pub mod profile_update;
pub mod serial;
pub mod simsel;
pub mod status;
pub mod storage;
pub mod sysinfo;
pub mod update;
pub mod usb_pd;
pub mod wifi;

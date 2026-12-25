//! The view models of flipctl's screens.
//!
//! Each screen's state, what its keys do and the rows it shows, as plain Rust:
//! a key goes in, `screen::Outcome`s and a view come out. Nothing here draws.
//! flipper-ui puts a view on the panel (Slint) or a serial console (tui), and
//! flipctl-shell carries the outcomes out.

pub mod anim;
pub mod apps;
pub mod audio;
pub mod bluetooth;
pub mod boot_menu;
pub mod detail;
pub mod device;
pub mod dialog;
pub mod dropdown;
pub mod idle;
pub mod input;
pub mod keyboard;
pub mod layout;
pub mod mascot;
pub mod menu;
pub mod modem;
pub mod network;
pub mod popup;
pub mod screen;
pub mod serial;
pub mod storage;
pub mod switcher;
pub mod usb_power;
pub mod wifi;
pub mod wifi_page;

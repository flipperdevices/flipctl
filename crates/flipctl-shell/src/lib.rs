//! flipctl's screens and its render loop: what the binary runs once it has read its
//! arguments.

#[cfg(feature = "slint")]
mod apps;
#[cfg(feature = "slint")]
mod detail;
#[cfg(feature = "slint")]
mod dialog;
#[cfg(feature = "wayland")]
mod hosted;
#[cfg(feature = "slint")]
mod menu;
#[cfg(all(feature = "device", feature = "slint"))]
mod outcome;
mod panel;
mod png;
#[cfg(all(feature = "device", feature = "slint"))]
mod router;
#[cfg(all(test, feature = "device", feature = "slint"))]
mod scenarios;
#[cfg(feature = "slint")]
mod screens;
#[cfg(all(feature = "device", feature = "slint"))]
mod switcher;
#[cfg(all(feature = "device", feature = "slint"))]
mod turn;
#[cfg(all(feature = "device", feature = "slint", feature = "remote"))]
mod web;
#[cfg(all(feature = "device", feature = "slint"))]
mod wifi;

pub use panel::{panel, Options};
pub use png::png;

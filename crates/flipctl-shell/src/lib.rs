//! flipctl's screens and its render loop: what the binary runs once it has read its
//! arguments.

#[cfg(feature = "slint")]
mod apps;
#[cfg(feature = "slint")]
mod demo;
#[cfg(feature = "slint")]
mod detail;
#[cfg(feature = "slint")]
mod dialog;
#[cfg(feature = "wayland")]
mod hosted;
mod panel;
mod png;
#[cfg(feature = "slint")]
mod screens;
#[cfg(feature = "slint")]
mod switcher;
#[cfg(feature = "slint")]
mod wifi;

pub use panel::panel;
pub use png::png;

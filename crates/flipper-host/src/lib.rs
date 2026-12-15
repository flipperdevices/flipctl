//! Apps on the Flipper One: the ones in `~/Apps` and the catalogue, read without
//! being run; starting them; the socket they ask flipctl on; and, with `wayland`,
//! the compositor their windows are hosted in and read back from.
//!
//! Built on flipper-sys and flipper-gfx. No screens: flipper-ui draws them.

pub mod app;
pub mod bundle;
pub mod catalogue;
pub mod claim;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod ipc;
pub mod screen_rec;
pub mod script;
#[cfg(feature = "wayland")]
pub mod sway;
#[cfg(feature = "wayland")]
pub mod wl;
#[cfg(feature = "wayland")]
pub mod wl_sink;

pub use app::{AppEntry, Rotate};

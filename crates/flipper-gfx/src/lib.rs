//! What everything on the Flipper One's 256x144 panel is drawn with: grey pixels,
//! the bitmap fonts, the theme generated from tokens.toml, the keys, and the panel
//! itself, through DRM/KMS and evdev or through Slint's software renderer.
//!
//! No screens and no system: those are flipper-ui's, built on this.

#[cfg(feature = "device")]
pub mod evdev;
pub mod font;
pub mod key;
#[cfg(feature = "device")]
pub mod kms;
pub mod paint;
pub mod pixel;
pub mod platform;
pub mod scale;
#[cfg(feature = "slint")]
pub mod slint_render;

/// Design tokens, generated from tokens.toml at build time.
#[allow(dead_code)]
pub mod theme {
    include!(concat!(env!("OUT_DIR"), "/theme.rs"));
}

pub use font::BitmapFont;
pub use key::{FlipperKey, KeyEvent};
pub use paint::Surface;
pub use pixel::{Gray8, Rect};
pub use platform::{Frame, FrameSink, InputSource};
pub use theme::{PANEL_H, PANEL_W};

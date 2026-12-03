//! FlipCTL painters. Each draws a laid-out [`Frame`](flipctl_contract::Frame)
//! for one kind of display and does no layout of its own.
//!
//! - [`lcd`]: a grayscale framebuffer with bitmap fonts (Flipper One and
//!   other small panels), tinted like an orange backlight.
//! - [`tui`]: terminal cells (ratatui), with braille for pixel art.
//! - [`html`]: absolutely positioned HTML styled by the page's CSS.

pub mod html;
pub mod lcd;
pub mod tui;

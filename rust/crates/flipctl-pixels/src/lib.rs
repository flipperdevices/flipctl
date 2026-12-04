//! Pixel assets for FlipCTL's LCD painter: proportional bitmap fonts and a
//! named icon set, some animated. Layout uses the same fonts to measure
//! text, so what it wraps is exactly what gets drawn.
//!
//! Fonts are Pixel Operator by Jayvee Enaguas (CC0 1.0), rasterized by
//! `tools/gen-fonts.py`. Icons are drawn as text in `src/icons.txt`.

mod font;
#[rustfmt::skip]
mod fonts;
mod icons;

pub use font::{Face, Glyph};
pub use icons::{icon, icon_names, Icon};

/// A face by the name profiles use (`"operator"`, `"operator-bold"`,
/// `"operator-8"`, `"operator-8-bold"`).
pub fn face(name: &str) -> Option<&'static Face> {
    Some(match name {
        "operator" => &fonts::OPERATOR,
        "operator-bold" => &fonts::OPERATOR_BOLD,
        "operator-8" => &fonts::OPERATOR_8,
        "operator-8-bold" => &fonts::OPERATOR_8_BOLD,
        _ => return None,
    })
}

/// The bold variant of a face, used for focus and titles.
pub fn bold(name: &str) -> Option<&'static Face> {
    face(&format!("{}-bold", name.trim_end_matches("-bold")))
}

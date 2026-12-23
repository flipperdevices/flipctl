//! The timings of the network LEDs' animation, which a person can adjust.

/// One adjustable timing of the animation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Param {
    FadeIn,
    Breathe,
    Floor,
    Solid,
    FadeOut,
}

impl Param {
    pub const ALL: [Param; 5] =
        [Param::FadeIn, Param::Breathe, Param::Floor, Param::Solid, Param::FadeOut];

    pub fn label(self) -> &'static str {
        match self {
            Param::FadeOut => "Fade Out",
            Param::FadeIn => "Fade In",
            Param::Breathe => "Breathe",
            Param::Solid => "Solid",
            Param::Floor => "Floor",
        }
    }
}

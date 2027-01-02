//! Looping panel animations: a strip of distinct frames and a timeline over them,
//! both made by `tools/anim-to-strip.py`.

/// Where a strip's frames go on the panel (anywhere, even partly off it), and how
/// long each step shows.
pub struct Anim {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// (frame in the strip, ms), played in order and looped.
    pub timeline: &'static [(u16, u16)],
}

/// The Desktop profile's idle screen.
pub const LINUX_HOME_SCREEN_ANIMATION: Anim = include!(
    "../../flipper-ui/assets/animations/linux_home_screen_animation/linux_home_screen_animation_strip.rs"
);

impl Anim {
    /// The strip frame showing `ms` after the loop started.
    pub fn frame_at(&self, ms: u128) -> i32 {
        self.step_at(ms).map_or(0, |(frame, _)| frame)
    }

    /// How long the frame showing `ms` after the loop started stays, in milliseconds.
    /// `None` for an animation that never moves.
    pub fn left_at(&self, ms: u128) -> Option<u64> {
        self.step_at(ms).map(|(_, left)| left)
    }

    fn step_at(&self, ms: u128) -> Option<(i32, u64)> {
        let total: u128 = self.timeline.iter().map(|&(_, d)| d as u128).sum();
        if total == 0 {
            return None;
        }
        let mut t = ms % total;
        for &(frame, d) in self.timeline {
            if t < d as u128 {
                return Some((frame as i32, (d as u128 - t) as u64));
            }
            t -= d as u128;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Anim = Anim { x: 0, y: 0, w: 1, h: 1, timeline: &[(0, 100), (2, 50), (1, 10)] };

    #[test]
    fn steps_and_loops() {
        assert_eq!(A.frame_at(0), 0);
        assert_eq!(A.frame_at(99), 0);
        assert_eq!(A.frame_at(100), 2);
        assert_eq!(A.frame_at(155), 1);
        assert_eq!(A.frame_at(160), 0);
        assert_eq!(A.frame_at(160 * 3 + 120), 2);
        assert_eq!(A.left_at(0), Some(100));
        assert_eq!(A.left_at(99), Some(1));
        assert_eq!(A.left_at(155), Some(5));
    }

    #[test]
    fn linux_home_screen_has_a_timeline() {
        let a = LINUX_HOME_SCREEN_ANIMATION;
        assert!(!a.timeline.is_empty() && a.timeline.iter().all(|&(_, ms)| ms > 0));
    }
}

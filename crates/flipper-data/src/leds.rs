//! The LED groups flipctl sets, and the steps their brightness moves through.
//!
//! The MCU scales every LED in a group by a setting from 0 (off) to 255 (full);
//! people choose a percentage.

/// The LED groups, in the order the screen lists them.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Group {
    Link,
    Power,
}

impl Group {
    pub const ALL: [Group; 2] = [Group::Link, Group::Power];
}

/// The setting for a percentage.
pub fn raw(percent: u8) -> u8 {
    ((u32::from(percent.min(100)) * 255 + 50) / 100) as u8
}

/// The percentage a setting shows as.
pub fn percent(raw: u8) -> u8 {
    ((u32::from(raw) * 100 + 127) / 255) as u8
}

/// The percentages left and right step through: 5% for a dim room, then tenths.
pub const STEPS: [u8; 12] = [0, 5, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];

/// The next step from `raw`, up or down. A value set off the steps from the
/// MCU's menu moves to the nearest step in that direction.
pub fn step(raw_now: u8, up: bool) -> u8 {
    let steps = STEPS.iter().map(|&p| raw(p));
    if up {
        steps.into_iter().find(|&s| s > raw_now).unwrap_or(raw_now)
    } else {
        steps.rev().find(|&s| s < raw_now).unwrap_or(raw_now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_tenths() {
        let mut at = 0;
        let mut seen = vec![percent(at)];
        while step(at, true) != at {
            at = step(at, true);
            seen.push(percent(at));
        }
        assert_eq!(seen, STEPS);
        assert_eq!(at, 255);
        assert_eq!(step(0, false), 0);
    }

    #[test]
    fn off_step_value_moves_to_the_next_step() {
        assert_eq!(percent(140), 55);
        assert_eq!(percent(step(140, true)), 60);
        assert_eq!(percent(step(140, false)), 50);
    }

    #[test]
    fn round_trips() {
        for p in STEPS {
            assert_eq!(percent(raw(p)), p);
        }
    }
}

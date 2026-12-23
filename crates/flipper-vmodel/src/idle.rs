//! The idle screen's address list, laid out from the links `status` reads.

use flipper_data::status::Link;

/// What the home screen is, by the booted profile: Desktop Computer has the
/// animated computer and Basic the dolphin, both with the widgets; every other
/// profile keeps the readouts and the address list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Desktop,
    Basic,
    Classic,
}

impl Face {
    pub fn of(profile: &str) -> Self {
        match crate::boot_menu::icon_key(profile, "") {
            "desktop" => Face::Desktop,
            "basic" => Face::Basic,
            _ => Face::Classic,
        }
    }
}

/// One line of the idle screen's address list: an interface's first line carries its
/// name, and every line after it is one more address.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IdleLine {
    /// The interface, on the first line of its card; empty on the lines below.
    pub name: String,
    pub label: &'static str,
    pub value: String,
    /// Top of the line, from the top of the first card.
    pub y: i32,
}

/// The idle screen's address list, laid out: one line per address, cards stacked with
/// a gap between them. Here rather than in the component because a card is as tall as
/// its interface has addresses, and Slint cannot carry a running total down a model.
pub fn idle_lines(links: &[Link]) -> Vec<IdleLine> {
    use flipper_gfx::theme::metric::{IDLE_CARD_GAP, IDLE_LINE_H};
    let mut out = Vec::new();
    let mut y = 0;
    for link in links {
        let addrs =
            link.v4.iter().map(|a| ("IPv4:", a)).chain(link.v6.iter().map(|a| ("IPv6:", a)));
        for (i, (label, value)) in addrs.enumerate() {
            out.push(IdleLine {
                name: if i == 0 { link.name.clone() } else { String::new() },
                label,
                value: value.clone(),
                y,
            });
            y += IDLE_LINE_H;
        }
        y += IDLE_CARD_GAP;
    }
    out
}

/// The furthest the list can scroll, in lines: the first line from which everything to
/// the end fits in `room` pixels.
pub fn idle_scroll_max(lines: &[IdleLine], room: i32) -> usize {
    let Some(last) = lines.last() else { return 0 };
    let bottom = last.y + flipper_gfx::theme::metric::IDLE_LINE_H;
    lines.iter().position(|line| bottom - line.y <= room).unwrap_or(lines.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_gfx::theme::metric::{IDLE_CARD_GAP, IDLE_LINE_H};

    fn link(name: &str, v4: &[&str], v6: &[&str]) -> Link {
        Link {
            name: name.into(),
            v4: v4.iter().map(|a| a.to_string()).collect(),
            v6: v6.iter().map(|a| a.to_string()).collect(),
        }
    }

    /// Every address is a line, the name is on a card's first one only, and IPv4
    /// comes before IPv6. An interface with only IPv6 still gets a card.
    #[test]
    fn every_address_is_a_line() {
        let lines = idle_lines(&[
            link("ETH0", &["192.168.1.2", "10.0.0.2"], &["fe80::1"]),
            link("WG0", &[], &["fd00::2"]),
        ]);
        let shown: Vec<_> =
            lines.iter().map(|l| (l.name.as_str(), l.label, l.value.as_str(), l.y)).collect();
        let second = 3 * IDLE_LINE_H + IDLE_CARD_GAP;
        assert_eq!(
            shown,
            [
                ("ETH0", "IPv4:", "192.168.1.2", 0),
                ("", "IPv4:", "10.0.0.2", IDLE_LINE_H),
                ("", "IPv6:", "fe80::1", 2 * IDLE_LINE_H),
                ("WG0", "IPv6:", "fd00::2", second),
            ]
        );
    }

    /// Two two-address cards are the old 26px pitch, so a machine with one address of
    /// each kind per port looks as it did.
    #[test]
    fn a_two_line_card_keeps_the_old_pitch() {
        let lines = idle_lines(&[link("ETH0", &["a"], &["b"]), link("ETH1", &["c"], &["d"])]);
        assert_eq!(lines[2].y, 26);
    }

    /// The list stops scrolling once its last line is on screen, and a list that fits
    /// does not scroll at all.
    #[test]
    fn the_list_scrolls_only_as_far_as_its_end() {
        let lines =
            idle_lines(&[link("ETH0", &["a", "b", "c"], &["d"]), link("ETH1", &["e"], &[])]);
        // Five lines and one gap: 62px.
        assert_eq!(idle_scroll_max(&lines, 62), 0);
        assert_eq!(idle_scroll_max(&lines, 61), 1);
        assert_eq!(idle_scroll_max(&lines, 26), 3);
        // Room for less than one line still leaves the last one reachable.
        assert_eq!(idle_scroll_max(&lines, 0), lines.len() - 1);
        assert_eq!(idle_scroll_max(&[], 50), 0);
    }
}

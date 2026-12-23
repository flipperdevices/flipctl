//! Layout arithmetic shared between the Rust side and the tests.
//!
//! The .slint components mirror these rules inline; the tests here are what stop
//! the two drifting.

use flipper_gfx::theme::metric;
use flipper_gfx::FlipperKey;

/// The column a hosted app's gauge bar starts in, given its own label.
///
/// Only for an app: the label is the app's to choose, so the bar has to be placed
/// around it. A labelled bar clears its label and never starts before
/// the fixed column, and a gauge with no label starts at the margin and takes the
/// whole line.
///
/// A first-party screen does not call this. Those screens are fixed geometry and
/// their gauges sit at `metric::GAUGE_COL` whatever the label reads, which is what
/// keeps the battery and disk bars still.
pub fn gauge_col_fit(label_w: u16) -> i32 {
    if label_w == 0 {
        return 0;
    }
    metric::GAUGE_COL.max(i32::from(label_w) + metric::GAUGE_LABEL_GAP)
}

/// Left edge of bottom-bar slot `slot`, counting from 0.
///
/// A uniform grid, because the approved geometry adds up: 5 * 48 + 4 * 4 = 256,
/// so both outer edges land flush without special-casing either end.
///
/// ```text
///  0..47   52..99   104..151   156..203   208..255
/// ```
///
/// canvas.js did special-case it, tiling from the left with a 2px gap and then
/// anchoring the right button at `screenW - w`, which left a 10px hole before the
/// last slot. The approved design removes that asymmetry.
pub fn soft_slot_x(slot: usize) -> i32 {
    slot as i32 * (metric::BUTTON_W + metric::BUTTON_GAP)
}

/// Whether slot `slot` runs to a screen edge, and so drops the chamfer and the
/// vertical border on that side.
///
/// Measured from the design export: slot 0 carries a border only on its right and
/// its top edge starts at x0; slot 4 carries one only on its left and its top edge
/// runs to x255.
pub fn soft_slot_flush(slot: usize) -> (bool, bool) {
    let last = FlipperKey::SOFT_ROW.len() - 1;
    (slot == 0, slot == last)
}

/// Total width the slots occupy. Equal to the panel width by construction; the
/// test asserts it so a change to either token cannot silently break the fit.
pub fn soft_row_width() -> i32 {
    let n = FlipperKey::SOFT_ROW.len() as i32;
    n * metric::BUTTON_W + (n - 1) * metric::BUTTON_GAP
}

/// Where a menu row's label starts: past the icon, or where the icon would be.
fn menu_label_x(icon: bool) -> i32 {
    if icon {
        metric::ICON_PAD + metric::MENU_ICON_W + metric::ICON_TEXT_GAP
    } else {
        metric::ICON_PAD
    }
}

/// The right edge a menu row's status ends at.
fn menu_status_end(scrolls: bool) -> i32 {
    let width = if scrolls { metric::SELECTOR_W_SCROLL } else { metric::SELECTOR_W_FULL };
    width - metric::STATUS_PAD_R
}

/// A label's width in the wider of its two faces, so a cut made to it holds whether
/// the row is selected or not and does not jump when it is.
fn label_width(label: &str) -> i32 {
    use flipper_gfx::font::{ROW, ROW_ACTIVE};
    i32::from(ROW.text_width(label).max(ROW_ACTIVE.text_width(label)))
}

/// How wide a menu row's status may be before it runs into the label, or into the
/// tag after it. MenuLine draws the status right-aligned whatever its length, so a
/// long Wi-Fi network name drew over the label.
pub fn menu_status_room(label: &str, tag: &str, icon: bool, scrolls: bool) -> i32 {
    use flipper_gfx::font::ROW;
    let mut used = menu_label_x(icon) + label_width(label) + metric::LABEL_TAG_GAP;
    if !tag.is_empty() {
        used += i32::from(ROW.text_width(tag)) + metric::LABEL_TAG_GAP;
    }
    menu_status_end(scrolls) - used
}

/// A menu row's status cut to the room it has, ending in ".." when it had to.
pub fn menu_status(status: &str, room: i32) -> String {
    use flipper_gfx::font::ROW;
    cut(status, room, |s| i32::from(ROW.text_width(s)))
}

/// A menu row's label cut short of its tag and status, ending in ".." when it had
/// to, for a list whose status is the part that must stay whole: an app's size.
pub fn menu_label(label: &str, tag: &str, status: &str, icon: bool, scrolls: bool) -> String {
    use flipper_gfx::font::ROW;
    let mut room = menu_status_end(scrolls) - menu_label_x(icon);
    if !status.is_empty() {
        room -= i32::from(ROW.text_width(status)) + metric::LABEL_TAG_GAP;
    }
    if !tag.is_empty() {
        room -= i32::from(ROW.text_width(tag)) + metric::LABEL_TAG_GAP;
    }
    cut(label, room, label_width)
}

/// `text` as it fits in `room` by `width`, ending in ".." when it had to be cut.
fn cut(text: &str, room: i32, width: impl Fn(&str) -> i32) -> String {
    if room <= 0 {
        return String::new();
    }
    if width(text) <= room {
        return text.to_string();
    }
    let mut out = String::new();
    for c in text.chars() {
        out.push(c);
        if width(&format!("{out}..")) > room {
            out.pop();
            break;
        }
    }
    out.push_str("..");
    out
}

#[cfg(test)]
mod menu_tests {
    use super::*;
    use flipper_gfx::font::ROW;

    #[test]
    fn a_long_network_name_stops_short_of_the_label() {
        let room = menu_status_room("Wi-Fi", "", true, false);
        let cut = menu_status("WEST-WAREHOUSE-WIRELESS-WIFI-5G", room);
        assert!(cut.ends_with(".."), "{cut}");
        assert!(i32::from(ROW.text_width(&cut)) <= room, "{cut}");
        assert_eq!(menu_status("Flipper Lab", room), "Flipper Lab");
    }

    #[test]
    fn a_tag_takes_its_room_from_the_status() {
        assert!(
            menu_status_room("5G Modem", "USB 1", true, false)
                < menu_status_room("5G Modem", "", true, false)
        );
        assert!(
            menu_status_room("Wi-Fi", "", true, true) < menu_status_room("Wi-Fi", "", true, false)
        );
    }

    /// The report: a long app name ran over the size after it.
    #[test]
    fn a_long_app_name_stops_short_of_its_size() {
        let name = "Bluetooth Signal History and Channel Statistics";
        let cut = menu_label(name, "", "64 MB", false, false);
        assert!(cut.ends_with(".."), "{cut}");
        assert!(menu_status_room(&cut, "", false, false) >= i32::from(ROW.text_width("64 MB")));
        assert_eq!(menu_label("Bluetooth History", "", "64 MB", false, false), "Bluetooth History");
        let tagged = menu_label(name, "python", "64 MB", true, true);
        assert!(
            menu_status_room(&tagged, "python", true, true) >= i32::from(ROW.text_width("64 MB"))
        );
    }
}

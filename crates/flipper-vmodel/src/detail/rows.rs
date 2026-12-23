//! The row type every detail screen is drawn from, and the builders they share.

/// One row of a detail screen. Kinds are documented on detail.slint's
/// `DetailRow`, which this is copied into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DetailRow {
    pub kind: i32,
    pub label: String,
    pub value: String,
    /// Gauge fill, 0..=100.
    pub percent: i32,
    /// Drawn in the dim tone rather than ink.
    pub dim: bool,
}

pub(super) fn row(label: &str, value: &str) -> DetailRow {
    DetailRow { kind: 0, label: label.into(), value: value.into(), percent: 0, dim: false }
}

/// A secondary row, in the dim tone.
pub(super) fn dim(label: &str, value: &str) -> DetailRow {
    DetailRow { dim: true, ..row(label, value) }
}

pub(super) fn divider() -> DetailRow {
    DetailRow { kind: 1, ..row("", "") }
}

pub(super) fn gauge(label: &str, percent: i32) -> DetailRow {
    DetailRow { kind: 2, percent: percent.clamp(0, 100), ..row(label, "") }
}

/// A full-width line with no value column.
pub(super) fn text(label: &str) -> DetailRow {
    DetailRow { kind: 3, ..row(label, "") }
}

/// A label and its value, or, when the two do not fit on one row, the label on
/// its own and the value wrapped onto full-width lines under it: tokens.toml's
/// rule is that long text wraps on a detail screen rather than being cut. An
/// unknown value is a dash, since the fonts have nothing else to show it with.
pub(super) fn long(label: &str, value: &str) -> Vec<DetailRow> {
    use flipper_gfx::font::ROW;
    use flipper_gfx::theme::metric::MARGIN_H;
    let value = if value.is_empty() { "-" } else { value };
    let room = i32::from(flipper_gfx::PANEL_W) - 2 * MARGIN_H;
    let width = |t: &str| i32::from(ROW.text_width(t));
    if width(label) + MARGIN_H + width(value) <= room {
        return vec![row(label, value)];
    }
    let mut out = vec![row(label, "")];
    out.extend(wrapped(value));
    out
}

/// Text on full-width lines, broken between words, and inside a word only when
/// the word alone is wider than a line: a hash has no space to break at.
pub(super) fn wrapped(value: &str) -> Vec<DetailRow> {
    use flipper_gfx::font::ROW;
    use flipper_gfx::theme::metric::MARGIN_H;
    let room = i32::from(flipper_gfx::PANEL_W) - 2 * MARGIN_H;
    let width = |t: &str| i32::from(ROW.text_width(t));
    let mut out = Vec::new();
    let mut line = String::new();
    for word in value.split_whitespace() {
        let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if width(&next) <= room {
            line = next;
            continue;
        }
        if !line.is_empty() {
            out.push(text(&line));
            line.clear();
        }
        for c in word.chars() {
            if width(&format!("{line}{c}")) > room && !line.is_empty() {
                out.push(text(&line));
                line.clear();
            }
            line.push(c);
        }
    }
    if !line.is_empty() {
        out.push(text(&line));
    }
    out
}

/// Where moving `forward` (the right key, to a newer build) along a newest-first
/// list of `total` versions from `at` lands: towards its start. No wrapping: the
/// ends of a list of versions are ends, and the chevrons go out at them to say so.
pub(super) fn step_index(at: usize, total: usize, forward: bool) -> usize {
    if total == 0 {
        return 0;
    }
    if forward {
        at.saturating_sub(1)
    } else {
        (at + 1).min(total - 1)
    }
}

/// A value the left and right keys change, between the chevrons the settings
/// rows use. A detail screen has no cursor, so a screen may have one of these
/// and the keys act on it wherever they are pressed.
pub(super) fn chevron(label: &str, value: &str) -> DetailRow {
    DetailRow { kind: 4, ..row(label, value) }
}

/// One row of a three-column table, as its lines and their right-column text:
/// `left` in the left column, `middle` in the cell, `right` in the right column,
/// each cut to its width in pixels from tokens.toml. A one-line cell is
/// right-aligned against the right column. One too wide for that wraps, starting
/// a gap after `left` rather than at the column's edge, so a short `left` leaves
/// no hole, and its lines start together there.
pub(super) fn table_row(left: &str, middle: &str, right: &str) -> Vec<(DetailRow, String)> {
    use flipper_gfx::font::ROW;
    use flipper_gfx::theme::metric::{MARGIN_H, TABLE_GAP, TABLE_LEFT_W, TABLE_RIGHT_W};
    let width = |t: &str| i32::from(ROW.text_width(t));
    let cell = i32::from(flipper_gfx::PANEL_W)
        - 2 * MARGIN_H
        - TABLE_LEFT_W
        - TABLE_RIGHT_W
        - 2 * TABLE_GAP;
    let left = cut(left, TABLE_LEFT_W, "..");
    let right = cut(right, TABLE_RIGHT_W, "");
    if width(middle) <= cell {
        return vec![(DetailRow { kind: 7, ..row(&left, middle) }, right)];
    }
    let wide = cell + TABLE_LEFT_W - width(&left);
    cell_lines(middle, wide, width)
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let (kind, aside) = if i == 0 { (6, right.clone()) } else { (8, String::new()) };
            (DetailRow { kind, ..row(&left, line) }, aside)
        })
        .collect()
}

/// `text` cut to `budget` pixels of the row face, ending in `tail` when it had to
/// be: ".." for a name, nothing for a hash, whose prefix is how one is shortened.
pub(super) fn cut(text: &str, budget: i32, tail: &str) -> String {
    use flipper_gfx::font::ROW;
    let width = |t: &str| i32::from(ROW.text_width(t));
    if width(text) <= budget {
        return text.to_string();
    }
    let mut out = String::new();
    for c in text.chars() {
        out.push(c);
        if width(&format!("{out}{tail}")) > budget {
            out.pop();
            break;
        }
    }
    out + tail
}

/// `text` cut into lines no wider than `budget`, after a `/`, `-`, `.` or `_`
/// where one falls on the line, which is where a branch name reads as broken
/// rather than cut, and anywhere otherwise.
pub(super) fn cell_lines(text: &str, budget: i32, width: impl Fn(&str) -> i32) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while width(rest) > budget {
        let ends: Vec<usize> = rest
            .char_indices()
            .map(|(i, c)| i + c.len_utf8())
            .take_while(|&end| width(&rest[..end]) <= budget)
            .collect();
        let Some(&last) = ends.last() else { break };
        let cut = ends
            .iter()
            .rev()
            .find(|&&end| rest[..end].ends_with(['/', '-', '.', '_']))
            .copied()
            .unwrap_or(last);
        out.push(rest[..cut].to_string());
        rest = &rest[cut..];
    }
    out.push(rest.to_string());
    out
}

/// Sections as one page, a divider between each.
pub(super) fn joined(sections: Vec<(&'static str, Vec<DetailRow>)>) -> Vec<DetailRow> {
    let mut out = Vec::new();
    for (i, (_, mut rows)) in sections.into_iter().enumerate() {
        if i > 0 {
            out.push(divider());
        }
        if let Some(first) = rows.first_mut() {
            headed(first);
        }
        out.extend(rows);
    }
    out
}

/// The first row of a section, its label in the bold face so the section reads
/// by its name. Left plain when the bold label would run into the value.
fn headed(first: &mut DetailRow) {
    use flipper_gfx::font::{ROW, ROW_ACTIVE};
    use flipper_gfx::theme::metric::MARGIN_H;
    let room = i32::from(flipper_gfx::PANEL_W) - 2 * MARGIN_H;
    let label = i32::from(ROW_ACTIVE.text_width(&first.label));
    let value = i32::from(ROW.text_width(&first.value));
    if first.kind == 0 && label + MARGIN_H + value <= room {
        first.kind = 5;
    }
}

/// The Version row of a channel with nothing to offer, kept so that Channel does
/// not move when the channel changes.
pub(super) fn no_version() -> DetailRow {
    dim("Version", "-")
}

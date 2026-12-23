//! The detail screen's gauge rows, rendered.
//!
//! A gauge shares its row with a label, and the bar used to start in a fixed
//! column that a long label ran straight into. The check is on real pixels: find
//! the bar's own border, then look for ink to the left of it. A structural
//! argument about the layout would have passed while the screen was wrong.

#![cfg(feature = "screens")]

use flipper_ui::slint_render::{render_frame, FlipperSlintPlatform};
use flipper_ui::theme::{self, metric};
use flipper_ui::ui::{DetailRow, Root, Screen};
use slint::ComponentHandle;

/// Where the bar in row `index` starts, read off the rendered frame.
///
/// A bar is the longest horizontal run of ink in the row's band: the label is
/// glyphs with gaps, the bar's border is one unbroken line. Reading the pixels
/// rather than the properties is the point, since the bug was in what got drawn.
fn bar_column(frame: &[flipper_ui::pixel::Gray8], index: usize) -> i32 {
    let w = usize::from(theme::PANEL_W);
    // Anything that is not the white ground: a dim gauge draws in the grey tone,
    // and a threshold at black would not find its bar at all.
    let inked = |x: usize, y: usize| frame[y * w + x].0 < 0xd0;
    let top = usize::from(metric::SUBMENU_CONTAINER_Y as u16)
        + index * usize::from(metric::ITEM_H as u16);

    let (x, run) = (top..top + usize::from(metric::ITEM_H as u16))
        .map(|y| {
            let mut best = (0usize, 0usize);
            let mut start = None;
            for x in 0..=w {
                match (x < w && inked(x, y), start) {
                    (true, None) => start = Some(x),
                    (false, Some(s)) => {
                        if x - s > best.1 {
                            best = (s, x - s);
                        }
                        start = None;
                    }
                    _ => {}
                }
            }
            best
        })
        .max_by_key(|(_, run)| *run)
        .expect("the band has rows");

    assert!(run > 20, "row {index}: no bar, longest run was {run}px");
    x as i32
}

fn row(kind: i32, label: &str, value: &str, percent: i32) -> DetailRow {
    DetailRow { kind, label: label.into(), value: value.into(), percent, dim: false }
}

// The rendered fitted column belongs to a hosted app: `fit_gauges` is set on the body
// by the app that wants it, and flipctl's own window never asks for it. What is
// asserted here is the arithmetic it uses and the fixed column it leaves alone.

/// A sized column is the wider of the fixed column and what the label needs.
#[test]
fn a_sized_gauge_column_clears_its_label() {
    // A short percentage fits the fixed column, so an app labelling its gauge the
    // way the battery screen does lines up with it.
    let pct = flipper_ui::font::ROW.text_width("99%");
    assert_eq!(flipper_vmodel::layout::gauge_col_fit(pct), metric::GAUGE_COL);

    // "100%" does not fit, and a sized gauge moves rather than overlapping: 2px,
    // once, as the reading tops out. An app that wants the bar to hold still pads
    // the label to a fixed width, which is the app's call to make. A first-party
    // screen never moves, which is what the fixed column is for.
    let full = flipper_ui::font::ROW.text_width("100%");
    assert_eq!(
        flipper_vmodel::layout::gauge_col_fit(full),
        i32::from(full) + metric::GAUGE_LABEL_GAP
    );

    // No label, no column: the bar starts at the margin.
    assert_eq!(flipper_vmodel::layout::gauge_col_fit(0), 0);

    // A word does not fit, and pushes the bar right by its own width plus the gap.
    let word = flipper_ui::font::ROW.text_width("Download");
    assert_eq!(
        flipper_vmodel::layout::gauge_col_fit(word),
        i32::from(word) + metric::GAUGE_LABEL_GAP
    );
    assert!(
        i32::from(word) + metric::GAUGE_LABEL_GAP > metric::GAUGE_COL,
        "the test is pointless if the word fits the fixed column"
    );
}

/// A first-party screen pins its gauges to the approved column whatever the
/// label says. This is the regression that mattered: sizing them moved the
/// battery and disk bars two pixels, on screens that are fixed geometry.
#[test]
fn a_first_party_gauge_sits_in_the_approved_column() {
    let window = FlipperSlintPlatform::install();
    let screen = Root::new().expect("create Root");

    // The battery screen's shape: a status row, its gauge, a divider.
    for label in ["0%", "100%"] {
        let rows =
            vec![row(0, "Discharging", "3h left", 0), row(2, label, "", 61), row(1, "", "", 0)];
        screen.set_screen(Screen::Detail);
        screen.set_breadcrumb("> Battery info".into());
        screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
        screen.set_detail_offset(0);
        screen.show().expect("show");
        slint::platform::update_timers_and_animations();

        let frame = render_frame(&window).expect("a fresh screen always paints");
        let bar = bar_column(&frame, 1);
        assert_eq!(
            bar,
            metric::MARGIN_H + metric::GAUGE_COL,
            "gauge labelled {label} moved off the approved column"
        );
    }
}

/// A dim row dims all of it. The label already did; the bar was drawn in ink
/// whatever the row said, so a dim gauge read as a black bar under a grey label.
#[test]
fn a_dim_gauge_draws_in_the_dim_tone() {
    let window = FlipperSlintPlatform::install();
    let screen = Root::new().expect("create Root");

    let rows =
        vec![row(2, "Download", "", 60), DetailRow { dim: true, ..row(2, "Verify", "", 60) }];
    screen.set_screen(Screen::Detail);
    screen.set_breadcrumb("> Update".into());
    screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    screen.set_detail_offset(0);
    screen.show().expect("show");
    slint::platform::update_timers_and_animations();

    let frame = render_frame(&window).expect("a fresh screen always paints");
    let w = usize::from(theme::PANEL_W);
    let tone = |index: usize| {
        let x = bar_column(&frame, index) as usize + 4;
        let top = usize::from(metric::SUBMENU_CONTAINER_Y as u16)
            + index * usize::from(metric::ITEM_H as u16);
        // The border's own row: the fill sits inside it and the value is the same
        // tone either way, so the border is the honest sample.
        (top..top + usize::from(metric::ITEM_H as u16))
            .map(|y| frame[y * w + x].0)
            .min()
            .expect("the band has rows")
    };

    assert_eq!(tone(0), 0x00, "an ordinary gauge is ink");
    assert_eq!(tone(1), theme::color::STATUS_DIM.0, "a dim gauge is the dim tone");
}

/// With no breadcrumb, which is how every app draws, the rows start in the band the
/// breadcrumb would take and one more fits, rather than the band staying blank.
#[test]
fn no_breadcrumb_starts_under_the_status_bar() {
    let window = FlipperSlintPlatform::install();
    let screen = Root::new().expect("create Root");

    let labels: Vec<String> = (0..12).map(|i| format!("Row {i}")).collect();
    let rows: Vec<DetailRow> = labels.iter().map(|l| row(0, l, "x", 0)).collect();
    screen.set_screen(Screen::Detail);
    screen.set_breadcrumb("".into());
    screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    screen.set_detail_offset(0);
    screen.show().expect("show");
    slint::platform::update_timers_and_animations();

    let frame = render_frame(&window).expect("a fresh screen always paints");
    let w = usize::from(theme::PANEL_W);
    let pitch = usize::from(metric::ITEM_H as u16);
    let top = usize::from(metric::DETAIL_CONTAINER_Y as u16);
    let visible = theme::count::DETAIL_VISIBLE_ROWS_BARE as usize;
    // The label column only: the scrollbar runs down the right edge the whole height.
    let inked = |y: usize| (0..w / 2).any(|x| frame[y * w + x].0 < 0xd0);
    let band = |i: usize| (top + i * pitch..top + (i + 1) * pitch).any(inked);

    assert_eq!(top, usize::from(metric::BREADCRUMB_Y as u16), "rows take the breadcrumb band");
    for i in 0..visible {
        assert!(band(i), "row {i} drew nothing");
    }
    let bottom = top + visible * pitch;
    assert!(bottom <= 130, "the last row ends at {bottom}, into the soft strip at 130");
    assert!(
        !(bottom..130).any(inked),
        "row {visible} should be scrolled out of view, not drawn above the soft strip"
    );
}

/// The inked columns of row `index`, left to right.
fn ink_columns(frame: &[flipper_ui::pixel::Gray8], index: usize) -> Vec<usize> {
    let w = usize::from(theme::PANEL_W);
    let top = usize::from(metric::SUBMENU_CONTAINER_Y as u16)
        + index * usize::from(metric::ITEM_H as u16);
    (0..w)
        .filter(|&x| {
            (top..top + usize::from(metric::ITEM_H as u16)).any(|y| frame[y * w + x].0 < 0xd0)
        })
        .collect()
}

/// A three-column table keeps its columns. Each edge is checked against a plain row
/// drawing the same word, so a glyph's own bearing cancels out: a one-line cell ends
/// the right column and a gap short of the margin, the right column ends on the
/// margin as a plain value does, and a cell that wraps starts a gap after its own
/// label, with its next line on that edge.
#[test]
fn a_table_keeps_its_columns() {
    let window = FlipperSlintPlatform::install();
    let screen = Root::new().expect("create Root");

    let rows = vec![
        row(0, "refs", "dev", 0),
        row(7, "", "dev", 0),
        row(6, "buildscripts", "refs", 0),
        row(8, "buildscripts", "refs", 0),
    ];
    let asides: Vec<slint::SharedString> = vec!["".into(), "dev".into(), "".into(), "".into()];
    screen.set_screen(Screen::Detail);
    screen.set_breadcrumb("> Software Revisions".into());
    screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    screen.set_detail_asides(slint::ModelRc::new(slint::VecModel::from(asides)));
    screen.set_detail_offset(0);
    screen.show().expect("show");
    slint::platform::update_timers_and_animations();
    let frame = render_frame(&window).expect("a fresh screen always paints");

    let reference = ink_columns(&frame, 0);
    let (label_start, value_end) = (reference[0] as i32, *reference.last().unwrap() as i32);

    let line = ink_columns(&frame, 1);
    assert_eq!(*line.last().unwrap() as i32, value_end, "the right column is off the margin");
    let cell_end = line
        .iter()
        .map(|&x| x as i32)
        .filter(|&x| x <= value_end - metric::TABLE_RIGHT_W)
        .max()
        .expect("the cell has ink");
    assert_eq!(cell_end, value_end - metric::TABLE_RIGHT_W - metric::TABLE_GAP);

    let after = label_start
        + i32::from(flipper_ui::font::ROW.text_width("buildscripts"))
        + metric::TABLE_GAP;
    let wrapped = ink_columns(&frame, 2);
    let cell_start = wrapped.iter().map(|&x| x as i32).find(|&x| x >= after - 1).unwrap();
    assert_eq!(cell_start, after, "the wrapped cell is off its label");
    // From the cell's edge on: the line above's descenders reach into this band.
    let next = ink_columns(&frame, 3);
    let next_start = next.iter().map(|&x| x as i32).find(|&x| x >= after - 1).unwrap();
    assert_eq!(next_start, cell_start, "the next line is off the cell's edge");
}

/// Render `rows` on a detail screen under a breadcrumb and return the frame.
fn render_rows(rows: Vec<DetailRow>) -> Vec<flipper_ui::pixel::Gray8> {
    let window = FlipperSlintPlatform::install();
    let screen = Root::new().expect("create Root");
    screen.set_screen(Screen::Detail);
    screen.set_breadcrumb("> Network > 5G Modem".into());
    screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    screen.set_detail_offset(0);
    screen.show().expect("show");
    slint::platform::update_timers_and_animations();
    render_frame(&window).expect("a fresh screen always paints")
}

/// A message on an empty screen sits in the middle of it, left and right.
#[test]
fn a_centred_row_is_centred() {
    let frame = render_rows(vec![row(10, "", "No modem found", 0)]);
    let cols = ink_columns(&frame, 0);
    let (first, last) = (cols[0], *cols.last().expect("the message drew something"));
    let centre = usize::from(theme::PANEL_W) / 2;
    let off = (first + last) as i32 / 2 - centre as i32;
    assert!(off.abs() <= 1, "the message is {off}px off centre ({first}..{last})");
}

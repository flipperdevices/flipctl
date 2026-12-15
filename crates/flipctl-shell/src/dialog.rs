//! Modals and the on-screen keyboard, and wrapping text to fit them.

use crate::demo;

/// Break one line of output into lines that fit the log body.
///
/// `[rule] overflow = "wrap"` says long text wraps wherever there is vertical
/// room, and a scrolling log has plenty. Clipping instead loses the end of exactly
/// the lines that matter: apt reports its real problem in one long sentence, and
/// "E: Unable to locate package definitely-not-a-real-packa" is not an error
/// message.
///
/// Breaks at spaces, and splits a single token that cannot fit on its own, because
/// a package name or a path is often longer than the screen and dropping the tail
/// of it would be the same bug again.
pub(crate) fn wrap_log(line: &str) -> Vec<String> {
    use flipper_ui::font::TITLE;
    use flipper_ui::theme::metric::MARGIN_H;

    let budget = flipper_ui::theme::PANEL_W - 2 * MARGIN_H as u16;
    let fits = |s: &str| TITLE.text_width(s) <= budget;

    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in line.split_whitespace() {
        let candidate = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if fits(&candidate) {
            cur = candidate;
            continue;
        }
        if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        // A word too long for a line of its own is cut at the last character that
        // fits, and continues on the next.
        let mut rest = word;
        while !fits(rest) {
            let mut take = rest.len();
            while take > 1 && !fits(&rest[..take]) {
                take -= 1;
                while take > 1 && !rest.is_char_boundary(take) {
                    take -= 1;
                }
            }
            out.push(rest[..take].to_string());
            rest = &rest[take..];
        }
        cur = rest.to_string();
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Put a choice popup's layout on the window.
pub(crate) fn apply_choice(screen: &flipper_ui::ui::Root, choice: &flipper_ui::popup::Choice) {
    let v = flipper_ui::popup::view(choice);
    let lines = |lines: &[flipper_ui::popup::Line]| {
        slint::ModelRc::new(slint::VecModel::from(
            lines
                .iter()
                .map(|l| flipper_ui::ui::ChoiceLine {
                    x: l.x as f32,
                    y: l.y as f32,
                    text: l.text.as_str().into(),
                })
                .collect::<Vec<_>>(),
        ))
    };
    screen.set_choice_view(flipper_ui::ui::ChoiceView {
        x: v.x as f32,
        y: v.y as f32,
        w: v.w as f32,
        h: v.h as f32,
        title: v.title.text.as_str().into(),
        title_x: v.title.x as f32,
        title_y: v.title.y as f32,
        row_x: v.row_x as f32,
        row_w: v.row_w as f32,
        sel_y: v.sel_y as f32,
    });
    screen.set_choice_hints(lines(&v.hints));
    screen.set_choice_rows(slint::ModelRc::new(slint::VecModel::from(
        v.rows
            .iter()
            .map(|r| flipper_ui::ui::ChoiceRow {
                y: r.y as f32,
                text: r.text.as_str().into(),
                note: r.note.as_str().into(),
                note_x: r.note_x as f32,
                rule: r.rule,
            })
            .collect::<Vec<_>>(),
    )));
}

/// The width a keyboard warning wraps at.
pub(crate) const KB_WARNING_W: i32 =
    flipper_ui::PANEL_W as i32 - 2 * flipper_ui::theme::metric::MARGIN_H;

/// The width of a dialog's text, and how many of its lines fit the frame.
pub(crate) const DIALOG_TEXT_W: i32 =
    flipper_ui::theme::metric::MODAL_W - 2 * flipper_ui::theme::metric::PAD_LEFT;
pub(crate) const DIALOG_MAX_LINES: usize =
    (flipper_ui::theme::metric::MODAL_H / flipper_ui::theme::metric::MODAL_LINE_H) as usize;

/// Hand the placed keyboard and the field to Slint.
pub(crate) fn apply_text_input(
    screen: &flipper_ui::ui::Root,
    input: &flipper_ui::keyboard::TextInput,
    warning: &str,
    cursor_on: bool,
) {
    use flipper_ui::keyboard::{self, Focus};
    use flipper_ui::theme::metric::KB_INPUT_PAD;
    let field_w = keyboard::field_w(i32::from(flipper_ui::font::TITLE.text_width(&input.text)));
    let fitted = keyboard::fit_input(&input.text, input.cursor, field_w - 2 * KB_INPUT_PAD);
    let cells: Vec<flipper_ui::ui::KbCell> = input
        .placed()
        .into_iter()
        .map(|c| flipper_ui::ui::KbCell {
            x: c.x as f32,
            y: c.y as f32,
            w: c.w as f32,
            text: c.text.as_str().into(),
            icon: c.icon,
            icon_w: c.icon_w as f32,
            icon_h: c.icon_h as f32,
            selected: c.selected,
            pressed: c.pressed,
            clip_h: c.clip_h as f32,
        })
        .collect();
    let (cx, cy, cw, ch) = input.chrome();

    screen.set_kb_title(input.title.as_str().into());
    screen.set_kb_text(fitted.visible.as_str().into());
    screen.set_kb_field_w(field_w as f32);
    screen.set_kb_cursor_dx(fitted.cursor_dx as f32);
    screen.set_kb_cursor_on(cursor_on);
    screen.set_kb_field_focused(input.focus == Focus::Field);
    let mut warning = flipper_ui::font::wrap(warning, KB_WARNING_W, 2).into_iter();
    screen.set_kb_warning(warning.next().unwrap_or_default().into());
    screen.set_kb_warning2(warning.next().unwrap_or_default().into());
    screen.set_kb_cells(slint::ModelRc::new(slint::VecModel::from(cells)));
    screen.set_kb_chrome_x(cx as f32);
    screen.set_kb_chrome_y(cy as f32);
    screen.set_kb_chrome_w(cw as f32);
    screen.set_kb_chrome_h(ch as f32);
    screen.set_kb_lang_label(input.layout.label().into());
    screen.set_kb_tab_label(input.layout.tab_label().into());
    screen.set_kb_tab_focus(input.tab_focus());
    screen.set_kb_tab_pressed(input.tab_pressed());
    screen.set_kb_buttons(demo::labels(&["Cancel", "", "", "", "Done"]));
    screen.set_kb_discard(input.discard.map_or(-1, |at| at as i32));
}

/// The package names, wrapped to lines that fit the dialog.
///
/// Measured against the frame's inner width with the real advance table, because a
/// character count either overflows or wastes room: HaxrCorp is not fixed pitch.
/// At most three lines, so the dialog cannot grow past its frame; anything beyond
/// that is summarised.
pub(crate) fn dialog_wrap(apt: &[String]) -> Vec<String> {
    use flipper_ui::font::TITLE;

    const MAX_LINES: usize = 3;
    let budget = DIALOG_TEXT_W as u16;
    let names: Vec<String> = apt.to_vec();

    let mut lines: Vec<String> = Vec::new();
    for name in &names {
        match lines.last_mut() {
            Some(last) if TITLE.text_width(&format!("{last} {name}")) <= budget => {
                last.push(' ');
                last.push_str(name);
            }
            _ => {
                if lines.len() == MAX_LINES {
                    let shown: usize = lines.iter().map(|l| l.split(' ').count()).sum();
                    let rest = names.len() - shown;
                    let last = lines.last_mut().expect("MAX_LINES > 0");
                    *last = format!("{} and {rest} more", last);
                    break;
                }
                lines.push(name.clone());
            }
        }
    }
    lines
}

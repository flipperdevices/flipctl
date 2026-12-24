//! A secret on the keyboard, as pixels.
//!
//! A secret has to draw exactly what a field of literal `*` draws. The frame is built
//! from `TextInput::view`, as the boot menu builds its own; flipctl's
//! `apply_text_input` is in the binary and is not run here.

#![cfg(feature = "screens")]

use flipper_ui::keyboard::TextInput;
use flipper_ui::slint_render::{render_frame, FlipperSlintPlatform};
use flipper_ui::ui::{KbCell, Root, Screen};
use flipper_ui::Gray8;
use slint::ComponentHandle;

/// `TextInput::view` onto the screen's properties.
fn apply(screen: &Root, input: &TextInput) {
    let v = input.view("", true);
    let cells: Vec<KbCell> = v
        .cells
        .iter()
        .map(|c| KbCell {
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
    screen.set_kb_title(v.title.as_str().into());
    screen.set_kb_text(v.text.as_str().into());
    screen.set_kb_field_w(v.field_w);
    screen.set_kb_cursor_dx(v.cursor_dx);
    screen.set_kb_cursor_on(v.cursor_on);
    screen.set_kb_field_focused(v.field_focused);
    screen.set_kb_warning(v.warning.as_str().into());
    screen.set_kb_cells(slint::ModelRc::new(slint::VecModel::from(cells)));
    screen.set_kb_chrome_x(v.chrome.0);
    screen.set_kb_chrome_y(v.chrome.1);
    screen.set_kb_chrome_w(v.chrome.2);
    screen.set_kb_chrome_h(v.chrome.3);
    screen.set_kb_lang_label(v.lang_label.into());
    screen.set_kb_tab_label(v.tab_label.into());
    screen.set_kb_tab_focus(v.tab_focus);
    screen.set_kb_tab_pressed(v.tab_pressed);
    screen.set_kb_discard(v.discard);
    screen.set_screen(Screen::TextInput);
}

/// A password, a run of narrow letters whose mask is wider than they are, so the
/// field has to grow to the mask, and a key long enough to be windowed.
#[test]
fn a_secret_draws_as_a_field_of_stars() {
    let window = FlipperSlintPlatform::install();
    let screen = Root::new().expect("create Root");
    screen.show().expect("show");
    screen.set_real_frame(true);
    screen.set_battery(87);

    let frame = |input: &TextInput| -> Vec<Gray8> {
        apply(&screen, input);
        slint::platform::update_timers_and_animations();
        render_frame(&window).expect("a different field needs painting")
    };

    let narrow = "i".repeat(40);
    for secret in ["hunter2", narrow.as_str(), "0123456789abcdef0123456789abcdef0123456789abcdef"] {
        let stars = "*".repeat(secret.len());
        // In this order, so each frame follows one that differs from it: a frame
        // that changes nothing is not painted at all.
        let of_stars = frame(&TextInput::new("QRZ password", &stars));
        let in_clear = frame(&TextInput::new("QRZ password", secret));
        let masked = frame(&TextInput::secret("QRZ password", secret));

        assert!(of_stars != in_clear, "{secret}: the field draws its text");
        assert!(masked == of_stars, "{secret}: a secret draws as stars");
    }
}

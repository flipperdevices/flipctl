//! MeshCore: a companion radio on the Flipper One panel.
//!
//! The page is an ordinary 256x144 Wayland client drawn with flipctl's widgets:
//! the framework's menu and detail bodies, its on-screen keyboard, and a list and a
//! chat of this app's own where the framework's rows do not fit. Everything the
//! page decides is in the `app` modules; everything it places is in `view.rs`;
//! the link to the radio is `mesh.rs`, on a thread of its own.
//!
//! Screens, in the order a first run walks them:
//!
//! * **Devices** - the USB serial ports the system has, with the product and serial
//!   so two boards of one model can be told apart.
//! * **Main** - favorites, channels and contacts in one list.
//! * **Chat** - the conversation, its messages wrapped to the panel, and Ok to
//!   write on the framework's keyboard.
//! * **Settings** - the bridge to the phone app first, then the device's own
//!   settings: advertise, name, radio, nearby nodes, regions and the rest. About
//!   says what the node is.

mod app;
mod ble_bridge;
mod devices;
mod mesh;
mod settings;
mod store;
mod view;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use flipctl_app::{apply_status, Key, StatusSource};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

slint::include_modules!();

use app::App;

/// How often the page looks at the link: fast enough for a message to land while
/// the person is still reading the conversation.
const TICK: Duration = Duration::from_millis(100);

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let state = Rc::new(RefCell::new(App::new()));
    apply(&ui, &state.borrow());

    let mut status = StatusSource::new(Duration::from_secs(2));
    apply_status!(&ui, PanelStatus, status.current());

    // The link's events and the keyboard's blinking caret both arrive on the
    // clock; nothing in the page blocks on the radio.
    let clock = slint::Timer::default();
    let ticking = ui.as_weak();
    let ticked = Rc::clone(&state);
    clock.start(slint::TimerMode::Repeated, TICK, move || {
        let Some(ui) = ticking.upgrade() else {
            return;
        };
        let mut app = ticked.borrow_mut();
        let changed = app.poll();
        if let Some(field) = app.kb.as_mut() {
            field.animating();
            apply_kb(&ui, &app);
        }
        if changed {
            apply(&ui, &app);
        }
        if let Some(now) = status.poll() {
            apply_status!(&ui, PanelStatus, now);
        }
    });

    let keys = ui.as_weak();
    let keyed = Rc::clone(&state);
    ui.on_keyed(move |text, down| {
        let Some(ui) = keys.upgrade() else {
            return;
        };
        let Some(pressed) = Key::from_slint(text.as_str()) else {
            return;
        };
        ui.set_pressed_slot(if down {
            pressed.soft_slot().map_or(-1, |slot| slot as i32)
        } else {
            -1
        });
        let mut app = keyed.borrow_mut();
        if down {
            // The journal is how a driving script learns which key arrived and on
            // which page, which is what makes a press that "did nothing" a fact
            // rather than a guess.
            eprintln!("key {pressed:?} on {:?}", app.screen);
        }
        if !app.key(pressed, down) {
            let _ = slint::quit_event_loop();
            return;
        }
        apply(&ui, &app);
    });

    ui.run()
}

/// Put the state on screen. Every value is built from the state; nothing is
/// updated in place, so what is drawn cannot disagree with what is true.
fn apply(ui: &AppWindow, app: &App) {
    ui.set_screen(app.screen.index());
    ui.set_keyboard(app.kb.is_some());

    ui.set_device_items(ModelRc::new(VecModel::from(view::device_items(app))));
    ui.set_device_row(app.port_sel as i32);
    ui.set_device_scroll(app.device_scroll as i32);
    ui.set_device_header(
        if app.ports.is_empty() {
            "USB serial - nothing found, Back rescans"
        } else {
            "USB serial devices"
        }
        .into(),
    );

    ui.set_main_header(view::main_header(app).into());
    ui.set_nav_rows(ModelRc::new(VecModel::from(view::nav_rows(app))));
    // The bar counts rows, as the framework's own lists do: the whole list
    // against the viewport.
    ui.set_main_scroll_total(app.rows.len() as i32);
    ui.set_main_scroll_visible(app.rows.len().min(view::VISIBLE_ROWS) as i32);
    ui.set_main_scroll_offset(app.main_scroll as i32);

    let chat = view::chat_view(app);
    ui.set_chat_title(chat.title.into());
    ui.set_chat_subtitle(chat.subtitle.into());
    ui.set_chat_bubbles(ModelRc::new(VecModel::from(chat.bubbles)));
    ui.set_chat_lines(ModelRc::new(VecModel::from(chat.lines)));
    ui.set_chat_empty(chat.empty.into());
    ui.set_chat_scroll_total(chat.scroll_total);
    ui.set_chat_scroll_visible(chat.scroll_visible);
    ui.set_chat_scroll_offset(chat.scroll_offset);

    let info = view::info_view(app);
    ui.set_info_favourite(info.favourite);
    ui.set_info_rows(ModelRc::new(VecModel::from(info.rows)));
    ui.set_info_qr(ModelRc::new(VecModel::from(info.qr)));
    ui.set_info_qr_x(info.qr_x);
    ui.set_info_qr_y(info.qr_y);
    ui.set_info_qr_cell(info.qr_cell);

    ui.set_setting_items(ModelRc::new(VecModel::from(view::menu_items(app))));
    ui.set_setting_row(app.set_row as i32);
    ui.set_setting_scroll(app.set_scroll as i32);
    ui.set_arrow_pressed(app.arrow);

    ui.set_about_rows(ModelRc::new(VecModel::from(view::about_rows(app))));
    ui.set_about_offset(app.about as i32);

    let bridge = view::bridge_view(app);
    ui.set_bridge_title(bridge.title.into());
    ui.set_bridge_subtitle(bridge.subtitle.into());
    ui.set_bridge_lines(ModelRc::new(VecModel::from(bridge.lines)));
    ui.set_bridge_buttons(strings(&["Close", "", "", "", ""]));

    apply_kb(ui, app);

    match &app.dialog {
        Some(dialog) => {
            let lines: Vec<SharedString> =
                dialog.all_lines().into_iter().map(SharedString::from).collect();
            ui.set_dialog(ModelRc::new(VecModel::from(lines)));
            // The link-lost notice carries no button: nothing dismisses it but
            // the reconnect.
            ui.set_dialog_right(
                if dialog.lost {
                    ""
                } else if dialog.retry {
                    "Retry"
                } else {
                    "Ok"
                }
                .into(),
            );
        }
        None => {
            ui.set_dialog(ModelRc::new(VecModel::from(Vec::<SharedString>::new())));
            ui.set_dialog_right("".into());
        }
    }
}

/// A list of soft-key labels, as Slint takes them.
fn strings(items: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items.iter().map(|item| SharedString::from(*item)).collect::<Vec<_>>(),
    ))
}

/// The keyboard's half of the screen, as the framework's own apps put it up.
fn apply_kb(ui: &AppWindow, app: &App) {
    let Some(field) = app.kb.as_ref() else {
        return;
    };
    let v = field.view("", field.cursor_visible());
    ui.set_kb_title(v.title.as_str().into());
    ui.set_kb_text(v.text.as_str().into());
    ui.set_kb_field_w(v.field_w);
    ui.set_kb_cursor_dx(v.cursor_dx);
    ui.set_kb_cursor_on(v.cursor_on);
    ui.set_kb_field_focused(v.field_focused);
    ui.set_kb_warning(v.warning.as_str().into());
    let cells: Vec<KbCell> = v
        .cells
        .iter()
        .map(|cell| KbCell {
            x: cell.x as f32,
            y: cell.y as f32,
            w: cell.w as f32,
            text: cell.text.as_str().into(),
            icon: cell.icon,
            icon_w: cell.icon_w as f32,
            icon_h: cell.icon_h as f32,
            selected: cell.selected,
            pressed: cell.pressed,
            clip_h: cell.clip_h as f32,
        })
        .collect();
    ui.set_kb_cells(ModelRc::new(VecModel::from(cells)));
    ui.set_kb_chrome_x(v.chrome.0);
    ui.set_kb_chrome_y(v.chrome.1);
    ui.set_kb_chrome_w(v.chrome.2);
    ui.set_kb_chrome_h(v.chrome.3);
    ui.set_kb_lang_label(v.lang_label.into());
    ui.set_kb_tab_label(v.tab_label.into());
    ui.set_kb_tab_focus(v.tab_focus);
    ui.set_kb_tab_pressed(v.tab_pressed);
    ui.set_kb_discard(v.discard);
    let button = if app.kb_edit == crate::app::EditKind::Message { "Send" } else { "Save" };
    ui.set_kb_buttons(strings(&["Cancel", "", "", "", button]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Conn, Screen};
    use crate::mesh::{ChannelItem, ContactItem, MsgTarget};
    use crate::settings::Settings;
    use flipctl_app::theme;
    use flipctl_app::Key;
    use meshcore::PublicKey;
    use std::path::PathBuf;

    fn contact(name: &str, favourite: bool) -> ContactItem {
        let mut bytes = [0u8; 32];
        for (at, byte) in name.bytes().enumerate().take(32) {
            bytes[at] = byte;
        }
        let key = PublicKey::new(bytes);
        ContactItem { key, prefix: key.prefix(), name: name.to_owned(), favourite, kind: "chat" }
    }

    fn app() -> App {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-render/settings.json");
        let _ = std::fs::remove_file(&path);
        let mut app = App::headless(Settings::default(), Some(path));
        app.conn = Conn::Up;
        app.name = "1D6221AC".to_owned();
        app.model = "Heltec T114".to_owned();
        app.contacts = vec![contact("Alice", true), contact("Bob", false), contact("Hill", false)];
        app.channels = vec![
            ChannelItem { index: 0, name: "Public".to_owned() },
            ChannelItem { index: 1, name: "qwe".to_owned() },
        ];
        app.build_rows(None);
        app
    }

    /// The panel, once per thread: installing the platform twice is a panic.
    fn shot(name: &str, app: &App) -> Vec<u8> {
        let window = flipctl_app::render::panel();
        let ui = AppWindow::new().expect("window");
        apply(&ui, app);
        ui.show().expect("show");
        let frame = flipctl_app::render::frame(&window);
        drop(ui);
        if std::env::var_os("MESHCORE_RENDER").is_some() {
            flipctl_app::render::save(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("target/render")
                    .join(format!("{name}.png")),
                &frame,
            );
        }
        frame
    }

    /// Every pixel is a design token, as every screen on this panel is: the panel
    /// has no antialiasing, so an off-token grey is a rendering fault.
    fn only_tokens(frame: &[u8]) {
        let tokens: Vec<u8> = theme::ALL_COLORS.iter().map(|(_, _, red, ..)| *red).collect();
        for (at, pixel) in frame.iter().enumerate() {
            assert!(tokens.contains(pixel), "pixel {at} is {pixel}, not a token");
        }
    }

    #[test]
    fn the_device_picker_draws_on_tokens() {
        let mut app = app();
        app.screen = Screen::Devices;
        app.conn = Conn::Idle;
        let frame = shot("devices", &app);
        assert_eq!(frame.len(), 256 * 144);
        only_tokens(&frame);
        assert_eq!(frame[0], 0);
    }

    #[test]
    fn a_device_row_never_prints_over_its_status() {
        let mut app = app();
        app.ports = vec![crate::devices::Port {
            device: std::path::PathBuf::from("/dev/ttyACM0"),
            product: Some("LilyGO T-LoRa V2.1-1.6 with a long name".to_owned()),
            manufacturer: None,
            serial: Some("47A00CAF7896D2E5".to_owned()),
            vid: Some(0x0483),
            pid: Some(0x5740),
        }];
        let item = &view::device_items(&app)[0];
        // A MenuLine draws the label past its icon slot and right-aligns the
        // status; the tag sits between the two.
        let tag_x = view::MENU_TEXT_X + view::rw(&item.label) + 6;
        let tag_end = tag_x + if item.tag.is_empty() { 0 } else { view::rw(&item.tag) };
        let status_x = view::STATUS_R - view::rw(&item.status);
        assert!(tag_end < status_x, "tag ends at {tag_end}, status starts at {status_x}");
        assert!(status_x >= view::MENU_TEXT_X + view::rw(&item.label));
    }

    #[test]
    fn the_main_page_draws_its_sections() {
        let mut app = app();
        app.screen = Screen::Main;
        let frame = shot("main", &app);
        only_tokens(&frame);
        // The list starts at y=28: a row of section text sits there, in the
        // header's dim tone, and the status bar above it is the strip's own.
        let row = &frame[28 * 256..(28 + 14) * 256];
        assert!(row.iter().any(|pixel| *pixel != 0xff), "no ink in the first row");
    }

    #[test]
    fn the_main_page_scrollbar_shows_only_when_the_list_overflows() {
        let mut app = app();
        app.screen = Screen::Main;
        let frame = shot("main-scroll-top", &app);
        only_tokens(&frame);
        // The bar sits in the theme's column; its thumb is the only place all
        // three columns are solid, so the topmost such row is the thumb's head.
        let head = |frame: &[u8]| (15..130).find(|&y| (252..255).all(|x| frame[y * 256 + x] == 0));
        let top = head(&frame).expect("the thumb at the top of the track");
        assert!(top < 40, "the thumb starts at {top}");
        // The bar ends above the soft strip: below its rule the column is paper.
        assert!(
            (131..144).all(|y| (252..255).all(|x| frame[y * 256 + x] == 0xff)),
            "the scrollbar runs under the soft strip"
        );
        // The whole list down: the thumb travels to the foot of the track.
        app.main_scroll = app.rows.len() - view::VISIBLE_ROWS;
        let frame = shot("main-scroll-bottom", &app);
        let bottom = head(&frame).expect("the thumb at the foot of the track");
        assert!(bottom > top + 40, "the thumb moved from {top} to {bottom}");
        // A list that fits leaves the column empty.
        app.contacts.clear();
        app.channels.clear();
        app.build_rows(None);
        let frame = shot("main-scroll-empty", &app);
        assert!(head(&frame).is_none(), "a fitting list carries no bar");
    }

    #[test]
    fn a_conversation_draws_its_messages_in_bubbles() {
        let mut app = app();
        let target = MsgTarget::Contact(app.contacts[0].key);
        app.open_chat(target.clone());
        for at in 0..6 {
            app.apply(crate::mesh::Ev::Message {
                target: MsgTarget::Prefix(app.contacts[0].prefix),
                text: format!("message number {at} with enough words to wrap"),
                at: 12 * 3_600 + at * 60,
            });
        }
        let frame = shot("chat", &app);
        only_tokens(&frame);
        // The bubbles' frames are ink on paper.
        let body = &frame[30 * 256..113 * 256];
        assert!(body.iter().filter(|pixel| **pixel == 0).count() > 40);
        let view = view::chat_view(&app);
        assert!(
            view.bubbles.iter().any(|bubble| bubble.time == "12:05"),
            "{:?}",
            view.bubbles.iter().map(|bubble| &bubble.time).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_settings_menu_and_about_draw() {
        let mut app = app();
        app.screen = Screen::Settings;
        let frame = shot("settings", &app);
        only_tokens(&frame);
        // The menu's scrollbar is there - the eight rows overflow the window -
        // and it ends above the soft strip: below its rule the column is paper.
        assert!(
            (15..130).any(|y| (252..255).all(|x| frame[y * 256 + x] == 0)),
            "the menu's scrollbar is missing"
        );
        assert!(
            (131..144).all(|y| (252..255).all(|x| frame[y * 256 + x] == 0xff)),
            "the menu's scrollbar runs under the soft strip"
        );
        // The point of the track is its dots: the track is ink above the thumb.
        let track_rows: Vec<usize> = (16..130).filter(|&y| frame[y * 256 + 253] == 0).collect();
        assert!(track_rows.len() > 10, "the track has no dots: {track_rows:?}");

        // Walk the menu to its last row: the window follows, and the whole
        // window still snaps above the strip.
        app.screen = Screen::Settings;
        for _ in 0..view::SETTINGS_ROWS - 1 {
            app.key(Key::Down, true);
        }
        assert_eq!((app.set_row, app.set_scroll), (7, 3));
        let frame = shot("settings-bottom", &app);
        only_tokens(&frame);
        // Under the strip's rule the empty slots are paper: no selector corner
        // or row hangs below it.
        let mut ink = 0;
        for y in 131..144 {
            for x in 60..195 {
                if frame[y * 256 + x] == 0 {
                    ink += 1;
                }
            }
        }
        assert_eq!(ink, 0, "the menu window runs under the soft strip");

        app.screen = Screen::About;
        let frame = shot("about", &app);
        only_tokens(&frame);
    }

    #[test]
    fn a_channel_bubble_is_headered_by_its_author_and_fits_the_clock() {
        use flipctl_app::font;
        let mut app = app();
        let target = MsgTarget::Channel(0);
        app.open_chat(target.clone());
        app.apply(crate::mesh::Ev::Message {
            target,
            text: "V3test:1".to_owned(),
            at: 18 * 3_600 + 45 * 60,
        });
        let view = view::chat_view(&app);
        let bubble = view.bubbles.last().expect("a bubble");
        assert_eq!(bubble.header.as_str(), "V3test");
        assert_eq!(bubble.time.as_str(), "18:45");
        assert_eq!(view.lines.last().expect("a line").text.as_str(), "1");
        // The header's name and clock fit with the gap between them.
        let need = font::tw("V3test") + 10 + font::tw("18:45") + 2 * 4;
        assert!(bubble.w as i32 >= need, "{} < {need}", bubble.w);
    }

    #[test]
    fn three_short_messages_fit_the_window() {
        let mut app = app();
        let target = MsgTarget::Channel(0);
        app.open_chat(target.clone());
        for at in 0..3 {
            app.apply(crate::mesh::Ev::Message {
                target: target.clone(),
                text: format!("V3test:{at}"),
                at: 12 * 3_600 + at * 60,
            });
        }
        let view = view::chat_view(&app);
        assert_eq!(view.bubbles.len(), 3, "{:?}", view.bubbles.len());
        assert!(
            view.scroll_total <= view.scroll_visible,
            "{} > {}",
            view.scroll_total,
            view.scroll_visible
        );
        assert_eq!(view.scroll_offset, 0);
    }

    #[test]
    fn scrolling_up_brings_the_older_messages_into_view() {
        let mut app = app();
        let target = MsgTarget::Channel(0);
        app.open_chat(target.clone());
        for at in 0..10 {
            app.apply(crate::mesh::Ev::Message {
                target: target.clone(),
                text: format!("V3test:message {at}"),
                at: 12 * 3_600 + at * 60,
            });
        }
        let latest = view::chat_view(&app);
        assert!(
            latest.lines.iter().any(|line| line.text.contains("message 9")),
            "the newest message is in view"
        );
        let max = view::chat_scroll_max(&app, &target);
        assert!(max > 0);
        app.chats.get_mut(&target).unwrap().scroll = max;
        let oldest = view::chat_view(&app);
        assert!(
            oldest.lines.iter().any(|line| line.text.contains("message 0")),
            "{:?}",
            oldest.lines.iter().map(|line| &line.text).collect::<Vec<_>>()
        );
        assert!(
            !oldest.lines.iter().any(|line| line.text.contains("message 9")),
            "the newest scrolled out"
        );
    }

    #[test]
    fn a_partly_scrolled_message_is_drawn_clipped() {
        let mut app = app();
        let target = MsgTarget::Channel(0);
        app.open_chat(target.clone());
        for at in 0..10 {
            app.apply(crate::mesh::Ev::Message {
                target: target.clone(),
                text: format!("V3test:message {at}"),
                at: 12 * 3_600 + at * 60,
            });
        }
        // 14px into a 28px row: the top message is cut in half by the window.
        app.chats.get_mut(&target).unwrap().scroll = 14;
        let view = view::chat_view(&app);
        assert!(
            view.bubbles.iter().any(|bubble| bubble.y < 30.0),
            "{:?}",
            view.bubbles.iter().map(|bubble| bubble.y).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_info_page_draws() {
        let mut app = app();
        app.screen = Screen::Info;
        app.info = Some(MsgTarget::Channel(0));
        // A channel link is short, so its symbol gets a chunky module.
        app.info_uri =
            "meshcore://channel/add?name=Public&secret=8b3387e9c5cdea6ac9e5edbaa115cd72".to_owned();
        let frame = shot("info", &app);
        only_tokens(&frame);
        let view = view::info_view(&app);
        assert!(view.qr_cell >= 3, "a channel's QR gets 3x3 or larger: {}", view.qr_cell);
        assert!(on_the_page(&view), "the symbol stays on the page");

        // A contact card is ~100 bytes of hex: the module shrinks to fit.
        app.info_uri = format!("meshcore://{}", "ab".repeat(120));
        let view = view::info_view(&app);
        assert!(view.qr_cell >= 1);
        assert!(on_the_page(&view));
    }

    #[test]
    fn a_channel_qr_carries_the_channels_own_link() {
        let mut app = app();
        app.info = Some(MsgTarget::Channel(2));
        app.info_uri =
            "meshcore://channel/add?name=Public&secret=8b3387e9c5cdea6ac9e5edbaa115cd72".to_owned();
        let view = view::info_view(&app);
        assert_eq!(view.uri, app.info_uri);
        assert!(!view.qr.is_empty());
    }

    /// Every dark module inside the panel's width.
    fn on_the_page(view: &view::InfoView) -> bool {
        let modules = view.qr.iter().map(|cell| cell.x.max(cell.y)).max().unwrap_or(0) + 1;
        view.qr_x + modules * view.qr_cell <= 256
    }

    #[test]
    fn the_bridge_page_draws() {
        let mut app = app();
        app.screen = Screen::Bridge;
        app.last_port = Some("/dev/ttyACM0".to_owned());
        let frame = shot("bridge", &app);
        only_tokens(&frame);
        // The rows sit under the title; nothing draws below them.
        let body = &frame[32 * 256..104 * 256];
        assert!(body.iter().any(|pixel| *pixel != 0xff));
        let foot = &frame[104 * 256..128 * 256];
        assert!(foot.iter().all(|pixel| *pixel == 0xff));
    }

    #[test]
    fn the_device_settings_pages_draw() {
        let mut app = app();
        for (screen, name) in [
            (Screen::Advertise, "advertise"),
            (Screen::Radio, "radio"),
            (Screen::Regions, "regions"),
            (Screen::Other, "other"),
        ] {
            app.screen = screen;
            let frame = shot(name, &app);
            only_tokens(&frame);
        }
        app.screen = Screen::Discover;
        app.scan_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
        let frame = shot("discover", &app);
        only_tokens(&frame);
    }

    /// The keyboard is the framework's own screen: the chat opens it and Done
    /// sends. This is the frame the person types on.
    #[test]
    fn a_sent_message_draws_its_state_in_the_header() {
        let mut app = app();
        let target = MsgTarget::Contact(app.contacts[0].key);
        app.open_chat(target.clone());
        app.send_text("hello");
        let frame = shot("chat-sending", &app);
        only_tokens(&frame);
        let view = view::chat_view(&app);
        assert!(view.bubbles.iter().any(|bubble| bubble.time.ends_with("..")), "no sending mark");
        app.apply(crate::mesh::Ev::Ack {
            target: target.clone(),
            text: "hello".to_owned(),
            delivered: true,
        });
        let frame = shot("chat-delivered", &app);
        only_tokens(&frame);
        let view = view::chat_view(&app);
        assert!(view.bubbles.iter().any(|bubble| bubble.time.ends_with("ok")), "no delivered mark");
    }

    #[test]
    fn the_keyboard_draws_over_the_conversation() {
        let mut app = app();
        let target = MsgTarget::Contact(app.contacts[0].key);
        app.open_chat(target);
        app.key(Key::Ok, true);
        assert!(app.kb.is_some());
        let frame = shot("keyboard", &app);
        only_tokens(&frame);
        // The keyboard's container starts at y=75 and its keys are inked: the
        // bottom third of the page is not blank paper.
        let keys = &frame[80 * 256..128 * 256];
        assert!(keys.iter().filter(|pixel| **pixel == 0).count() > 200);
    }

    #[test]
    fn a_dialog_draws_over_the_page() {
        let mut app = app();
        app.dialog = Some(crate::app::Dialog {
            title: "Cannot connect".into(),
            lines: vec!["/dev/ttyACM0".into(), "the node did not answer".into()],
            retry: true,
            lost: false,
        });
        app.screen = Screen::Main;
        let frame = shot("dialog", &app);
        // The scrim is a composite of the overlay over the tokens, so this is
        // the one page whose pixels are not all tokens.
        assert!(frame.iter().filter(|pixel| **pixel == 0xff).count() > 1000);
    }
}

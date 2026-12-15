//! The state machine, driven as the panel drives it: keys in, state read back.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use flipctl_app::Key;
use meshcore::{ContactType, PublicKey};

use super::{App, Conn, Dialog, Message, RowItem, Screen, SendStatus};
use crate::mesh::{ChannelItem, ContactItem, DiscoveredItem, Ev, MsgTarget};
use crate::settings::Settings;
use crate::view;
use crate::{ble_bridge, ble_bridge::State as BridgeState};

pub(super) fn contact(name: &str, favorite: bool, kind: ContactType) -> ContactItem {
    let mut bytes = [0u8; 32];
    for (at, byte) in name.bytes().enumerate().take(32) {
        bytes[at] = byte;
    }
    ContactItem {
        key: PublicKey::new(bytes),
        prefix: PublicKey::new(bytes).prefix(),
        name: name.to_owned(),
        favorite,
        kind: match kind.code() {
            1 => "chat",
            2 => "rep",
            3 => "room",
            4 => "sens",
            _ => "",
        },
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-app");
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir.join(name)
}

fn app() -> App {
    let path = scratch("settings.json");
    let _ = std::fs::remove_file(&path);
    App::headless(Settings::default(), Some(path))
}

fn with_data() -> App {
    let mut app = app();
    app.conn = Conn::Up;
    app.name = "1D6221AC".to_owned();
    app.model = "Heltec T114".to_owned();
    app.contacts = vec![
        contact("Alice", true, ContactType::Chat),
        contact("Bob", false, ContactType::Chat),
        contact("Hill", false, ContactType::Repeater),
    ];
    app.channels = vec![
        ChannelItem { index: 0, name: "Public".to_owned(), tag: [0; 4] },
        ChannelItem { index: 1, name: "qwe".to_owned(), tag: [1; 4] },
    ];
    app.build_rows(None);
    app
}

#[test]
fn the_main_page_has_the_three_sections_in_order() {
    let app = with_data();
    let titles: Vec<&str> = app
        .rows
        .iter()
        .filter_map(|row| match row {
            RowItem::Header { title, .. } => Some(*title),
            _ => None,
        })
        .collect();
    assert_eq!(titles, vec!["Favorites", "Channels", "Contacts"]);
    // Favorites are pinned above the channels and are also in the contact list.
    assert_eq!(app.rows[1].target(), Some(&MsgTarget::Contact(app.contacts[0].key)));
    let favorites = app
        .rows
        .iter()
        .filter(|row| matches!(row, RowItem::Entry { tag, .. } if tag == "chat"))
        .count();
    assert!(favorites >= 2);
}

#[test]
fn the_selection_skips_headers() {
    let mut app = with_data();
    app.main_sel = 1; // the first favorite
    app.key(Key::Down, true);
    for _ in 0..app.rows.len() {
        assert!(
            matches!(app.rows[app.main_sel], RowItem::Entry { .. }),
            "{:?}",
            app.rows[app.main_sel]
        );
        app.key(Key::Down, true);
    }
}

#[test]
fn left_and_right_jump_between_sections() {
    let mut app = with_data();
    app.main_sel = 1; // favorites
    app.key(Key::Right, true);
    let row = &app.rows[app.main_sel];
    assert_eq!(row.target(), Some(&MsgTarget::Channel(0)), "{row:?}");
    app.key(Key::Right, true);
    assert!(matches!(app.rows[app.main_sel].target(), Some(MsgTarget::Contact(_))));
    app.key(Key::Right, true);
    assert_eq!(app.rows[app.main_sel].target(), Some(&MsgTarget::Contact(app.contacts[0].key)));
    app.key(Key::Left, true);
    assert!(matches!(app.rows[app.main_sel].target(), Some(MsgTarget::Contact(_))));
}

#[test]
fn escape_closes_from_every_page_and_back_steps_up() {
    let mut app = with_data();
    // Every level: Escape closes and does not navigate.
    for screen in [Screen::Devices, Screen::Main, Screen::Chat, Screen::Settings, Screen::About] {
        app.screen = screen;
        assert!(!app.key(Key::Escape, true), "{screen:?}");
        assert_eq!(app.screen, screen);
    }
    // Back steps up one level, in order.
    app.screen = Screen::About;
    app.key(Key::Back, true);
    assert_eq!(app.screen, Screen::Settings);
    app.key(Key::Back, true);
    assert_eq!(app.screen, Screen::Main);
    // From the top page Back sends the app to the background; the page stays.
    app.key(Key::Back, true);
    assert_eq!(app.screen, Screen::Main);
}

#[test]
fn a_repeater_opens_its_info_not_a_chat() {
    let mut app = with_data();
    // Hill is the repeater in the fixture.
    let key = app.contacts[2].key;
    let target = MsgTarget::Contact(key);
    assert_eq!(app.contacts[2].kind, "rep");
    app.main_sel =
        app.rows.iter().position(|row| row.target() == Some(&target)).expect("the repeater row");
    app.key(Key::Ok, true);
    assert_eq!(app.screen, Screen::Info);
    assert!(app.chat.is_none());
}

#[test]
fn a_repeater_s_card_is_the_phone_s_format_and_fits_the_qr_box() {
    let mut app = with_data();
    // Hill is the repeater in the fixture; its key is the name's bytes.
    let key = app.contacts[2].key;
    let target = MsgTarget::Contact(key);
    app.main_sel =
        app.rows.iter().position(|row| row.target() == Some(&target)).expect("the repeater row");
    app.key(Key::Ok, true);
    assert_eq!(app.screen, Screen::Info);
    assert!(
        app.info_uri.starts_with("meshcore://contact/add?name=Hill&public_key="),
        "{}",
        app.info_uri
    );
    assert!(app.info_uri.ends_with("&type=2"), "{}", app.info_uri);
    let view = view::info_view(&app);
    // The card's hex run packs as digits, so 115 chars fit version 5 and the
    // symbol gets a 111px module pitch.
    assert_eq!(view.qr_cell, 3, "the card is {} chars", app.info_uri.len());
    let modules = view.qr.iter().map(|cell| cell.x.max(cell.y)).max().unwrap_or(0) + 1;
    assert!(view.qr_x + modules * view.qr_cell <= 256);
    assert!(view.qr_y + modules * view.qr_cell <= 130, "the soft bar stays clear");
}

#[test]
fn a_direct_message_walks_from_sending_to_delivered() {
    let mut app = with_data();
    let target = MsgTarget::Contact(app.contacts[0].key);
    app.open_chat(target.clone());
    app.send_text("ping");
    let status = |app: &App| app.chats[&target].messages.last().unwrap().status;
    assert_eq!(status(&app), Some(SendStatus::Sending));
    // The radio taking it is not the mesh confirming it.
    app.apply(Ev::Sent { target: target.clone(), text: "ping".to_owned() });
    assert_eq!(status(&app), Some(SendStatus::Sending));
    app.apply(Ev::Ack { target: target.clone(), text: "ping".to_owned(), delivered: true });
    assert_eq!(status(&app), Some(SendStatus::Delivered));
}

#[test]
fn a_message_the_mesh_never_answers_is_marked_failed() {
    let mut app = with_data();
    let target = MsgTarget::Contact(app.contacts[0].key);
    app.open_chat(target.clone());
    app.send_text("lost");
    app.apply(Ev::AckTimeout { target: target.clone(), text: "lost".to_owned() });
    assert_eq!(app.chats[&target].messages.last().unwrap().status, Some(SendStatus::Failed));
    // A refused send is the same mark, with the reason in a dialog.
    app.send_text("refused");
    app.apply(Ev::SendFailed {
        target: target.clone(),
        text: "refused".to_owned(),
        error: "no path".to_owned(),
    });
    assert_eq!(app.chats[&target].messages.last().unwrap().status, Some(SendStatus::Failed));
    assert!(app.dialog.is_some());
}

#[test]
fn a_channel_send_is_delivered_when_the_radio_takes_it() {
    let mut app = with_data();
    let target = MsgTarget::Channel(0);
    app.open_chat(target.clone());
    app.send_text("hello all");
    assert_eq!(app.chats[&target].messages.last().unwrap().status, Some(SendStatus::Sending));
    app.apply(Ev::Sent { target: target.clone(), text: "hello all".to_owned() });
    assert_eq!(app.chats[&target].messages.last().unwrap().status, Some(SendStatus::Delivered));
}

#[test]
fn a_bubble_carries_the_send_state_in_its_clock() {
    let mut app = with_data();
    let target = MsgTarget::Contact(app.contacts[0].key);
    app.open_chat(target.clone());
    app.chats.get_mut(&target).unwrap().messages = vec![
        Message {
            text: "one".to_owned(),
            mine: true,
            at: 3_600,
            status: Some(SendStatus::Sending),
        },
        Message {
            text: "two".to_owned(),
            mine: true,
            at: 3_660,
            status: Some(SendStatus::Delivered),
        },
        Message {
            text: "three".to_owned(),
            mine: true,
            at: 3_720,
            status: Some(SendStatus::Failed),
        },
    ];
    let view = view::chat_view(&app);
    let times: Vec<&str> = view.bubbles.iter().map(|bubble| bubble.time.as_str()).collect();
    assert_eq!(times, ["01:00 ..", "01:01 ok", "01:02 !"]);
}

#[test]
fn a_dropped_link_shows_a_notice_that_the_reconnect_closes() {
    let mut app = with_data();
    app.apply(Ev::Lost("device unplugged".to_owned()));
    assert_eq!(app.conn, Conn::Lost("device unplugged".to_owned()));
    let notice = app.dialog.as_ref().expect("the notice");
    assert!(notice.lost);
    assert_eq!(notice.title, "Connection lost");
    // The notice has no buttons: Ok and the rest do nothing to it.
    for key in [Key::Ok, Key::Run, Key::View, Key::Edit] {
        assert!(app.key(key, true));
        assert!(app.dialog.as_ref().is_some_and(|dialog| dialog.lost), "{key:?} closed it");
    }
    // Back is the way to the device list, where a swapped radio is picked.
    assert!(app.key(Key::Back, true));
    assert_eq!(app.screen, Screen::Devices);
    assert!(app.dialog.is_none(), "Back left the notice behind");
    // The notice closes itself when the radio answers.
    app.apply(Ev::Lost("gone again".to_owned()));
    app.apply(Ev::Reconnected);
    assert_eq!(app.conn, Conn::Up);
    assert!(app.dialog.is_none(), "the notice closed itself");
    // Escape over the notice is the background, not a quit.
    app.apply(Ev::Lost("gone once more".to_owned()));
    assert!(app.key(Key::Escape, true));
    assert!(app.dialog.is_none(), "the background took the notice with it");
    // Any other dialog is the person's to close, not the link's.
    app.dialog =
        Some(Dialog { title: "Not sent".to_owned(), lines: vec![], retry: false, lost: false });
    app.apply(Ev::Reconnected);
    assert!(app.dialog.is_some(), "an error dialog survived the reconnect");
}

#[test]
fn escape_over_the_keyboard_cancels_the_draft() {
    let mut app = with_data();
    let target = MsgTarget::Contact(app.contacts[0].key);
    app.open_chat(target.clone());
    app.key(Key::Ok, true);
    assert!(app.kb.is_some());
    // The keyboard's first soft key says Cancel: Escape answers it and the app
    // stays.
    assert!(app.key(Key::Escape, true));
    assert!(app.kb.is_none());
}

#[test]
fn walking_back_up_a_menu_keeps_the_cursor_inside_the_window() {
    let mut app = app();
    app.screen = Screen::Settings;
    for _ in 0..7 {
        app.key(Key::Down, true);
    }
    assert_eq!((app.set_row, app.set_scroll), (7, 3));
    // Up twice: the cursor moves through the window instead of sticking to
    // its bottom row.
    app.key(Key::Up, true);
    app.key(Key::Up, true);
    assert_eq!((app.set_row, app.set_scroll), (5, 3));
    // At the window's top edge the list starts to follow the cursor again.
    for _ in 0..4 {
        app.key(Key::Up, true);
    }
    assert_eq!((app.set_row, app.set_scroll), (1, 1));
}

#[test]
fn an_unread_message_marks_the_row_until_the_chat_opens() {
    let mut app = with_data();
    let target = MsgTarget::Channel(0);
    app.apply(Ev::Message { target: target.clone(), text: "hi".to_owned(), at: 5 });
    assert!(app.chats[&target].unread);
    let status = app
        .rows
        .iter()
        .find_map(|row| match row {
            RowItem::Entry { target: at, status, .. } if at == &target => Some(status.clone()),
            _ => None,
        })
        .expect("the channel row");
    assert_eq!(status, "*");
    // Opening the conversation clears it, and the row loses its star at once.
    app.open_chat(target.clone());
    assert!(!app.chats[&target].unread);
    let status = app
        .rows
        .iter()
        .find_map(|row| match row {
            RowItem::Entry { target: at, status, .. } if at == &target => Some(status.clone()),
            _ => None,
        })
        .expect("the channel row");
    assert!(status.is_empty(), "{status:?}");

    // Back on the main page, a new message marks the last-opened chat again.
    app.key(Key::Back, true);
    app.apply(Ev::Message { target: target.clone(), text: "again".to_owned(), at: 6 });
    assert!(app.chats[&target].unread);
    let status = app
        .rows
        .iter()
        .find_map(|row| match row {
            RowItem::Entry { target: at, status, .. } if at == &target => Some(status.clone()),
            _ => None,
        })
        .expect("the channel row");
    assert_eq!(status, "*");
}

#[test]
fn the_favorites_section_loses_the_fav_word_but_contacts_keep_it() {
    let app = with_data();
    let alice = MsgTarget::Contact(app.contacts[0].key);
    let statuses: Vec<&str> = app
        .rows
        .iter()
        .filter_map(|row| match row {
            RowItem::Entry { target, status, .. } if target == &alice => Some(status.as_str()),
            _ => None,
        })
        .collect();
    // The favorites row and the contacts row.
    assert_eq!(statuses.len(), 2, "{statuses:?}");
    assert!(!statuses[0].contains("fav"), "{:?}", statuses[0]);
    assert!(statuses[1].contains("fav"), "{:?}", statuses[1]);
}

#[test]
fn a_channel_info_page_has_no_favorite_and_no_index_in_kind() {
    let mut app = with_data();
    app.info = Some(MsgTarget::Channel(1));
    app.info_uri =
        "meshcore://channel/add?name=qwe&secret=8b3387e9c5cdea6ac9e5edbaa115cd72".to_owned();
    let view = view::info_view(&app);
    assert!(!view.favorite);
    assert!(!view.rows.iter().any(|row| row.label == "Favorite"));
    let kind = view.rows.iter().find(|row| row.label == "Kind").expect("the kind row");
    assert_eq!(kind.value.as_str(), "channel");
}

#[test]
fn a_stranger_s_card_has_no_favorite_row_or_button() {
    let mut app = with_data();
    app.info = Some(MsgTarget::Prefix([9; 6]));
    let view = view::info_view(&app);
    assert!(!view.favorite);
    assert!(!view.rows.iter().any(|row| row.label == "Favorite"));
}

#[test]
fn a_stranger_s_card_shows_no_qr() {
    let mut app = with_data();
    app.apply(Ev::Message {
        target: MsgTarget::Prefix([9; 6]),
        text: "anyone there".to_owned(),
        at: 0,
    });
    app.main_sel = app
        .rows
        .iter()
        .position(|row| row.target() == Some(&MsgTarget::Prefix([9; 6])))
        .expect("the stranger's row");
    app.key(Key::Edit, true);
    assert_eq!(app.screen, Screen::Info);
    // No full key means no meshcore:// card, so nothing is rendered.
    assert!(app.info_uri.is_empty());
    assert!(view::info_view(&app).qr.is_empty());
}

#[test]
fn the_info_page_has_the_card_qr_and_the_favorite_state() {
    let mut app = with_data();
    app.info = Some(MsgTarget::Contact(app.contacts[0].key));
    app.info_uri = "meshcore://0123456789abcdef".to_owned();
    let view = view::info_view(&app);
    assert!(!view.qr.is_empty(), "the QR has modules");
    assert!(view.qr_cell > 0);
    assert!(
        view.rows.iter().any(|row| row.label == "Favorite"),
        "{:?}",
        view.rows.iter().map(|row| &row.label).collect::<Vec<_>>()
    );
}

#[test]
fn the_channel_rows_carry_no_slot_number() {
    let app = with_data();
    let statuses: Vec<String> = app
        .rows
        .iter()
        .filter_map(|row| match row {
            RowItem::Entry { target: MsgTarget::Channel(_), status, .. } => Some(status.clone()),
            _ => None,
        })
        .collect();
    assert!(!statuses.is_empty());
    assert!(statuses.iter().all(|status| status.is_empty()), "{statuses:?}");
}

#[test]
fn the_about_page_counts_contacts_and_channels_against_the_device_limits() {
    let mut app = with_data();
    app.max_contacts = 100;
    app.max_channels = 8;
    let rows = view::about_rows(&app);
    let by_label =
        |label: &str| rows.iter().find(|row| row.label == label).map(|row| row.value.to_string());
    assert_eq!(
        by_label("Contacts").as_deref(),
        Some(format!("{}/100", app.contacts.len()).as_str())
    );
    assert_eq!(by_label("Channels").as_deref(), Some(format!("{}/8", app.channels.len()).as_str()));
    assert!(by_label("App").is_none(), "the app version row is gone");
}

#[test]
fn a_dialog_answers_the_escape_label() {
    let mut app = with_data();
    app.dialog = Some(Dialog { title: "Oops".into(), lines: vec![], retry: true, lost: false });
    // The left slot carries no label over a dialog: Escape is the background,
    // not a quit, and the dialog goes with the app.
    assert!(app.key(Key::Escape, true));
    assert!(app.dialog.is_none());
}

#[test]
fn a_message_from_a_known_prefix_lands_in_that_contact_s_conversation() {
    let mut app = with_data();
    let key = app.contacts[0].key;
    app.apply(Ev::Message {
        target: MsgTarget::Prefix(app.contacts[0].prefix),
        text: "hello".into(),
        at: 12,
    });
    let target = MsgTarget::Contact(key);
    assert_eq!(app.chats[&target].messages.len(), 1);
    assert_eq!(app.chats[&target].messages[0].text, "hello");
}

#[test]
fn a_message_from_a_stranger_gets_a_row_of_its_own() {
    let mut app = with_data();
    app.apply(Ev::Message { target: MsgTarget::Prefix([9; 6]), text: "who am i".into(), at: 0 });
    assert!(app
        .rows
        .iter()
        .any(|row| matches!(row, RowItem::Entry { target: MsgTarget::Prefix(_), .. })));
}

#[test]
fn the_chat_scrolls_by_pixels_and_stops_at_both_ends() {
    let mut app = with_data();
    let target = MsgTarget::Contact(app.contacts[0].key);
    app.open_chat(target.clone());
    for at in 0..20 {
        app.apply(Ev::Message {
            target: MsgTarget::Prefix(app.contacts[0].prefix),
            text: format!("line {at}"),
            at,
        });
    }
    let max = view::chat_scroll_max(&app, &target);
    assert!(max > view::CHAT_SCROLL_STEP, "{max}");
    app.key(Key::Up, true);
    assert_eq!(app.chats[&target].scroll, view::CHAT_SCROLL_STEP);
    for _ in 0..100 {
        app.key(Key::Up, true);
    }
    assert_eq!(app.chats[&target].scroll, max);
    app.key(Key::Down, true);
    assert_eq!(app.chats[&target].scroll, (max - view::CHAT_SCROLL_STEP).max(0));
    for _ in 0..100 {
        app.key(Key::Down, true);
    }
    assert_eq!(app.chats[&target].scroll, 0);
}

#[test]
fn typing_on_the_keyboard_and_done_sends_and_clears_the_draft() {
    let mut app = with_data();
    let target = MsgTarget::Contact(app.contacts[0].key);
    app.open_chat(target.clone());
    app.key(Key::Ok, true); // open the keyboard
    assert!(app.kb.is_some());
    // QWERTY: `w` is the top row's second cell; Right then Ok.
    app.key(Key::Right, true);
    app.key(Key::Ok, true);
    app.key(Key::Run, true); // Done
    assert!(app.kb.is_none());
    let chat = &app.chats[&target];
    assert_eq!(chat.messages.last().map(|m| m.text.as_str()), Some("w"));
    assert!(chat.messages.last().unwrap().mine);
    assert!(chat.draft.is_empty());
}

#[test]
fn the_settings_menu_is_the_bridge_and_the_device_settings() {
    let app = app();
    let items = view::setting_items(&app);
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Connect Mobile App",
            "Advertise",
            "Name",
            "Radio",
            "Discover Nodes",
            "Regions",
            "Other",
            "About"
        ]
    );
}

#[test]
fn the_radio_page_cycles_the_modulation_and_the_path_hash() {
    let mut app = app();
    app.screen = Screen::Radio;
    app.set_row = 2;
    app.radio.sf = 9;
    app.key(Key::Right, true);
    assert_eq!(app.radio.sf, 10);
    app.key(Key::Left, true);
    assert_eq!(app.radio.sf, 9);
    app.set_row = 5;
    app.radio.path_hash = 1;
    app.key(Key::Left, true);
    assert_eq!(app.radio.path_hash, 3, "the hash wraps from one byte back to three");
    app.key(Key::Right, true);
    assert_eq!(app.radio.path_hash, 1);
}

#[test]
fn the_other_page_toggles_the_contact_and_location_settings() {
    let mut app = app();
    app.screen = Screen::Other;
    app.other.auto_add = true;
    app.key(Key::Ok, true);
    assert!(!app.other.auto_add);
    app.set_row = 1;
    app.other.multi_acks = 3;
    app.key(Key::Right, true);
    assert_eq!(app.other.multi_acks, 0, "multi-acks wraps at four");
    app.set_row = 2;
    app.other.adv_loc = 0;
    app.key(Key::Ok, true);
    assert_eq!(app.other.adv_loc, 1);
}

#[test]
fn the_region_page_offers_the_default_and_a_way_to_clear_it() {
    let mut app = app();
    app.default_scope = Some("#berlin".to_owned());
    app.screen = Screen::Regions;
    let items = view::region_items(&app);
    assert_eq!(items[0].status.as_str(), "#berlin");
    assert_eq!(items[1].label.as_str(), "Clear default region");
    app.set_row = 1;
    app.key(Key::Ok, true);
    // The detached link takes the command; the page itself is unchanged
    // until the firmware answers.
    assert_eq!(app.default_scope.as_deref(), Some("#berlin"));
}

#[test]
fn back_from_a_settings_page_returns_to_the_row_that_opened_it() {
    let mut app = app();
    app.screen = Screen::Settings;
    app.set_row = 3;
    app.key(Key::Ok, true);
    assert_eq!(app.screen, Screen::Radio);
    app.key(Key::Back, true);
    assert_eq!(app.screen, Screen::Settings);
    assert_eq!(app.set_row, 3);
}

#[test]
fn entering_the_discovery_page_starts_a_scan() {
    let mut app = app();
    app.screen = Screen::Settings;
    app.set_row = 4;
    app.key(Key::Ok, true);
    assert_eq!(app.screen, Screen::Discover);
    assert!(app.scanning());
    assert_eq!(view::discover_items(&app)[0].label.as_str(), "Scanning...");
}

#[test]
fn the_scan_window_runs_from_when_the_device_takes_the_request() {
    let mut app = app();
    app.screen = Screen::Discover;
    app.scan_until = None;
    app.apply(Ev::Action { what: "discover", result: Ok(()) });
    assert!(app.scanning(), "the window starts when the device is free");
}

#[test]
fn a_failed_scan_stops_and_says_so() {
    let mut app = app();
    app.screen = Screen::Discover;
    app.scan_until = Some(Instant::now() + Duration::from_secs(8));
    app.apply(Ev::Action { what: "discover", result: Err("timed out".to_owned()) });
    assert!(!app.scanning());
    let dialog = app.dialog.as_ref().expect("the notice");
    assert_eq!(dialog.title, "Discover");
    assert_eq!(dialog.lines, vec!["timed out".to_owned()]);
}

#[test]
fn a_failed_favorite_names_its_page() {
    let mut app = app();
    app.apply(Ev::Action { what: "favorite", result: Err("not connected".to_owned()) });
    assert_eq!(app.dialog.as_ref().map(|dialog| dialog.title.as_str()), Some("Favorite"));
}

#[test]
fn a_discovered_node_shows_both_snrs() {
    let mut app = app();
    app.screen = Screen::Discover;
    app.scan_until = Some(Instant::now() + Duration::from_secs(8));
    app.apply(Ev::Discovered(DiscoveredItem {
        kind: "rep",
        key: vec![0xA1, 0xB2, 0xC3, 0x01, 0x02],
        snr: 6.3,
        snr_in: -3.5,
    }));
    let items = view::discover_items(&app);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label.as_str(), "Repeater A1B2C3");
    assert_eq!(items[0].tag.as_str(), "SNR");
    assert_eq!(items[0].status.as_str(), "6.3/-3.5 dB");
}

#[test]
fn a_new_device_starts_with_an_empty_page() {
    let mut app = with_data();
    app.connect_port("/dev/ttyACM0".to_owned());
    assert_eq!(app.screen, Screen::Main);
    assert_eq!(app.conn, Conn::Connecting("/dev/ttyACM0".to_owned()));
    assert!(app.contacts.is_empty());
    assert!(app.channels.is_empty());
    assert!(app.chats.is_empty());
    // The three sections stay, with nothing under them: an empty page still
    // says what it would show.
    assert_eq!(app.rows.len(), 3);
    assert!(app.rows.iter().all(|row| matches!(row, RowItem::Header { .. })));
}

#[test]
fn the_page_opens_at_the_top_on_the_first_channel() {
    let mut app = app();
    app.screen = Screen::Main;
    app.conn = Conn::Connecting("/dev/ttyACM0".into());
    // The worker opens with Opened, then the channels, then the contacts, and
    // those orders matter: a contact landing first would scroll the section
    // headers out of view before they were ever seen.
    app.apply(Ev::Opened {
        port: "/dev/ttyACM0".into(),
        name: "1D6221AC".into(),
        key: app.contacts.first().map(|c| c.key).unwrap_or(PublicKey::new([1; 32])),
        model: "Heltec T114".into(),
        firmware: "v1.17.1".into(),
        battery: Some(4000),
        max_contacts: 100,
        max_channels: 8,
    });
    app.apply(Ev::Channels(vec![
        ChannelItem { index: 0, name: "Public".into(), tag: [0; 4] },
        ChannelItem { index: 1, name: "qwe".into(), tag: [1; 4] },
    ]));
    app.apply(Ev::Contacts(vec![
        contact("Alice", false, ContactType::Chat),
        contact("Bob", false, ContactType::Chat),
    ]));
    assert_eq!(
        app.main_sel,
        app.rows.iter().position(|row| row.target() == Some(&MsgTarget::Channel(0))).unwrap()
    );
    assert_eq!(app.main_scroll, 0);
    let headers = view::nav_rows(&app).iter().filter(|row| row.header).count();
    assert_eq!(headers, 3, "all three section headers are on the first page");
}

#[test]
fn going_back_up_to_a_section_s_first_entry_shows_its_header() {
    let mut app = with_data();
    // Favorites (0 header, 1 Alice), Channels (2 header, 3 Public, 4 qwe),
    // Contacts (5 header, 6 Alice, 7 Bob, 8 Hill).
    app.main_sel = 3;
    app.key(Key::Down, true); // qwe
    app.key(Key::Down, true); // the first contact
    assert_eq!(app.main_scroll, 2, "the Contacts header came into view");
    app.key(Key::Up, true); // qwe
    app.key(Key::Up, true); // Public, the Channels section's first entry
    assert_eq!(app.main_scroll, 2, "the Channels header is back");
    let rows = view::nav_rows(&app);
    assert!(rows[0].header);
}

#[test]
fn the_first_settings_row_starts_the_mobile_bridge_and_back_stops_it() {
    let mut app = app();
    app.last_port = Some("/dev/meshcore-test-missing".to_owned());
    app.screen = Screen::Settings;
    app.set_row = 0;
    let first = &view::setting_items(&app)[0];
    assert_eq!(first.label.as_str(), "Connect Mobile App");
    app.key(Key::Ok, true);
    assert_eq!(app.screen, Screen::Bridge);
    assert_eq!(app.bridge_pending.as_deref(), Some("/dev/meshcore-test-missing"));
    assert_eq!(app.bridge_label(), "starting");
    // Leaving the page stops the bridge and hands the port back to the
    // session that was reading the radio.
    app.key(Key::Back, true);
    assert_eq!(app.screen, Screen::Settings);
    assert!(app.bridge_pending.is_none());
    assert!(app.bridge.is_none());
    assert!(app.bridge_status.is_none());
    assert_eq!(app.conn, Conn::Connecting("/dev/meshcore-test-missing".to_owned()));
}

#[test]
fn a_pairing_pin_is_shown_and_takes_the_mtu_row() {
    let mut app = app();
    app.bridge_status = Some(ble_bridge::Status {
        state: BridgeState::Advertising,
        name: "MeshCore-1D6221AC".to_owned(),
        port: "/dev/ttyACM0".to_owned(),
        mtu: Some(517),
        pin: Some(77709),
        from_phone: 0,
        to_phone: 0,
        bytes_up: 0,
        bytes_down: 0,
        error: String::new(),
    });
    let view = view::bridge_view(&app);
    assert_eq!(view.title, "Bluetooth Bridge");
    let texts: Vec<&str> = view.lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts[0], "Name: MeshCore-1D6221AC");
    assert_eq!(texts[1], "PIN: 077709");
    assert!(!texts.iter().any(|text| text.starts_with("MTU:")), "{texts:?}");
    assert!(!texts.iter().any(|text| text.contains("Port:")), "{texts:?}");
    assert!(!texts.iter().any(|text| text.starts_with("Phone:")), "{texts:?}");
    assert!(!texts.iter().any(|text| text.contains("123456")), "{texts:?}");
}

#[test]
fn starting_the_bridge_waits_for_the_usb_session_to_let_go() {
    let mut app = app();
    // A path with no device: the bridge refuses it at once instead of opening
    // a real port in a test.
    app.last_port = Some("/dev/meshcore-test-missing".to_owned());
    app.start_bridge();
    assert_eq!(app.screen, Screen::Bridge);
    assert_eq!(app.bridge_pending.as_deref(), Some("/dev/meshcore-test-missing"));
    assert_eq!(app.bridge_label(), "starting");
    // The worker's ack is what opens the port; it is missing, so the page says
    // why and does not hold a bridge.
    app.apply(Ev::Disconnected);
    assert!(app.bridge_pending.is_none());
    assert!(app.bridge.is_none());
    assert!(app.dialog.is_some());
    assert_eq!(app.screen, Screen::Main);
}

#[test]
fn a_full_page_builds_rows_that_fit_the_viewport() {
    let mut app = app();
    app.contacts =
        (0..30).map(|at| contact(&format!("Node {at}"), at % 3 == 0, ContactType::Chat)).collect();
    app.channels = (0..8)
        .map(|index| ChannelItem { index, name: format!("channel {index}"), tag: [0; 4] })
        .collect();
    app.build_rows(None);
    assert!(app.rows.len() > view::VISIBLE_ROWS);
    // Walk the whole list; the selector stays on entries and the window
    // follows it.
    for _ in 0..app.rows.len() * 2 {
        app.key(Key::Down, true);
        assert!(app.main_scroll <= app.main_sel);
        assert!(app.main_sel < app.main_scroll + view::VISIBLE_ROWS);
        assert!(matches!(app.rows[app.main_sel], RowItem::Entry { .. }));
    }
}

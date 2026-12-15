//! The card switcher: taking a picture of a screen, and going back to one.

use crate::apps::MANAGER_TITLE;
use crate::demo;

/// Go back to a card: an app takes the keys, one of our screens is navigated to.
///
/// Both live in the same stack, so the switcher does not have to know the
/// difference; this is the one place that does.
#[allow(clippy::too_many_arguments)]
pub(crate) fn launch_card(
    screen: &flipper_ui::ui::Root,
    recents: &mut flipper_ui::switcher::Recents,
    stack: &mut Vec<(&'static demo::Menu, i32, i32)>,
    name: &str,
    kind: flipper_ui::switcher::Kind,
    net: &flipper_ui::net::Net,
) {
    use flipper_ui::ui::Screen;
    if kind == flipper_ui::switcher::Kind::App {
        // An app's card is answered where its session is, by the compositor host or
        // by the console. Reaching here means the process is gone: the app was
        // started and is still waiting on a question, so going back to it means
        // going back to where the question is, which is the list.
        recents.open(name, flipper_ui::switcher::Kind::App);
        screen.set_screen(Screen::Apps);
        return;
    }
    if name == MANAGER_TITLE {
        // The list itself is redrawn by the housekeeping pass, which is where every
        // other route back into the manager leaves it too. Settings goes under it,
        // so Close lands where walking in would have.
        recents.open(name, kind);
        stack.truncate(1);
        stack.push((&demo::SETTINGS, 0, 0));
        screen.set_screen(Screen::Manager);
        return;
    }
    let Some(menu) = demo::card_menu(name) else {
        eprintln!("switcher       no screen called {name}");
        recents.close(name);
        return;
    };
    recents.open(name, kind);
    // Back out to the main menu first, so the trail reads the same as it would
    // have if the user had walked here.
    stack.truncate(1);
    stack.push((menu, 0, 0));
    demo::apply_menu(screen, menu, net);
    screen.set_screen(Screen::Menu);
}

/// This decides both what gets photographed and where the switcher's focus starts,
/// and those two have to agree or the stack lies about what you were doing.
/// The card name for one of our own screens, when that is where the user is.
pub(crate) fn open_screen(
    screen: flipper_ui::ui::Screen,
    stack: &[(&'static demo::Menu, i32, i32)],
) -> Option<&'static str> {
    // The manager is a card of its own rather than a menu, so it is named here
    // rather than found in the stack. Its info page counts as being on it: the
    // card leads back to the app you were reading about.
    if matches!(screen, flipper_ui::ui::Screen::Manager | flipper_ui::ui::Screen::ManagerInfo) {
        return Some(MANAGER_TITLE);
    }
    if screen != flipper_ui::ui::Screen::Menu {
        return None;
    }
    stack
        .last()
        .map(|(menu, _, _)| *menu)
        .filter(|menu| demo::is_card_menu(menu))
        .map(|menu| menu.title)
}

/// Which card the panel is showing, if any.
///
/// An app whose question is on screen first, then one of our tracked screens. The
/// apps themselves are hosted, and the one in front is known where the sessions
/// are.
pub(crate) fn front_card(
    pending: Option<&str>,
    screen_card: Option<&'static str>,
) -> Option<String> {
    if let Some(name) = pending {
        return Some(name.to_string());
    }
    screen_card.map(str::to_string)
}

/// Keep the panel as the thumbnail of whatever card is in front.
///
/// Called wherever the front changes, and once a second while it does not: a
/// card's picture is what the user last saw of it, and a card with no picture is a
/// white rectangle with a name on it.
pub(crate) fn stash_front(
    recents: &mut flipper_ui::switcher::Recents,
    front: Option<String>,
    frame: &[flipper_ui::pixel::Gray8],
) {
    if let Some(name) = front {
        recents.snapshot(&name, snapshot_of(frame));
    }
}

/// The panel as it stands, kept as a card's thumbnail.
pub(crate) fn snapshot_of(frame: &[flipper_ui::pixel::Gray8]) -> flipper_ui::switcher::Snapshot {
    std::sync::Arc::new(frame.iter().map(|p| p.0).collect())
}

/// A greyscale frame as an image Slint can draw.
pub(crate) fn grey_image(grey: &[u8], w: u16, h: u16) -> slint::Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(u32::from(w), u32::from(h));
    for (px, v) in buffer.make_mut_slice().iter_mut().zip(grey.iter()) {
        *px = slint::Rgb8Pixel { r: *v, g: *v, b: *v };
    }
    slint::Image::from_rgb8(buffer)
}

/// The question the USB-C port asks, about the port as it was read.
/// One card, with its picture converted once and kept.
///
/// The cache holds the snapshot itself rather than its address. It used to key on
/// `Arc::as_ptr`, which is a bug with a memorable signature: when a snapshot is
/// dropped the allocator hands the same 36KB block to the next one, so a brand new
/// frame matched the entry holding the *previous* picture. A clock's seconds jumped
/// about and a game's card looped through a handful of old frames, for as long as the
/// addresses kept being recycled, which at ten cards a second is always. Holding the
/// `Arc` keeps the address alive, so identity means what it says.
pub(crate) fn card_of(
    p: &flipper_ui::switcher::Placed,
    cache: &mut Vec<(flipper_ui::switcher::Snapshot, slint::Image)>,
) -> flipper_ui::ui::SwitchCard {
    use flipper_ui::theme::{PANEL_H, PANEL_W};

    let image = match p.snapshot.as_ref() {
        Some(grey) => {
            if let Some((_, image)) =
                cache.iter().find(|(held, _)| std::sync::Arc::ptr_eq(held, grey))
            {
                image.clone()
            } else {
                let image = grey_image(grey, PANEL_W, PANEL_H);
                // A couple of cards' worth is all that is ever live; anything
                // older belongs to a snapshot nothing points at any more.
                if cache.len() >= 8 {
                    cache.remove(0);
                }
                cache.push((grey.clone(), image.clone()));
                image
            }
        }
        None => slint::Image::default(),
    };

    flipper_ui::ui::SwitchCard {
        name: p.name.as_str().into(),
        x: p.state.x as f32,
        y: p.state.y as f32,
        w: p.state.w as f32,
        h: p.state.h as f32,
        r_tl: p.state.r_tl as f32,
        r_tr: p.state.r_tr as f32,
        r_bl: p.state.r_bl as f32,
        r_br: p.state.r_br as f32,
        alpha: p.alpha,
        pos_clamped: p.pos_clamped,
        image,
        image_alpha: p.image_alpha,
        img_x: p.img_x as f32,
        img_y: p.img_y as f32,
        deep: p.deep,
        killing: p.killing,
    }
}

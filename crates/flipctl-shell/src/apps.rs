//! The app list and the App Manager: their rows, labels and icons.

use crate::demo;

/// One row of the app list.
///
/// Apps are grouped by the folders they sit in under `apps/`, so the list is a
/// browse rather than one long roll: a folder row is entered, an app row is started.
/// An app row carries its index into the full list, not into the visible rows, so a
/// question asked about it survives walking into another folder.
pub(crate) enum AppRow {
    Folder(String, usize),
    App(usize),
}

/// The rows for one folder: the folders inside it first, then its own apps.
pub(crate) fn app_rows(apps: &[flipper_ui::AppEntry], path: &[String]) -> Vec<AppRow> {
    let mut folders: Vec<(String, usize)> = Vec::new();
    let mut here = Vec::new();
    for (at, app) in apps.iter().enumerate() {
        if !app.group.starts_with(path) {
            continue;
        }
        match app.group.get(path.len()) {
            // Deeper: it belongs to a folder shown here, which is counted rather
            // than listed.
            Some(folder) => match folders.iter_mut().find(|(name, _)| name == folder) {
                Some((_, count)) => *count += 1,
                None => folders.push((folder.clone(), 1)),
            },
            None => here.push(AppRow::App(at)),
        }
    }
    folders.sort_by(|a, b| a.0.cmp(&b.0));
    let mut rows: Vec<AppRow> =
        folders.into_iter().map(|(name, count)| AppRow::Folder(name, count)).collect();
    rows.extend(here);
    rows
}

/// What each row reads as: a folder says how many apps are inside it.
#[derive(Clone)]
pub(crate) struct AppLabel {
    pub(crate) label: String,
    /// The short word drawn right after the label, in the status tone: the runtime a
    /// script is run through. Empty for a bundle, which is run by nothing.
    pub(crate) tag: String,
    pub(crate) status: String,
    /// The app's own icon, a PNG kept beside its manifest or published with its
    /// catalogue entry, or a folder's. None for one without.
    pub(crate) icon: Option<std::path::PathBuf>,
    /// A folder, which without an icon of its own draws the list's folder icon.
    pub(crate) folder: bool,
}

/// A folder's own icon, which is a PNG called `icon.png` inside it.
///
/// The same shape a bundle's icon has, animated strip and all, so a folder says what
/// it is the way an app does rather than by a rule written in here about its name.
pub(crate) fn folder_icon(path: &[String], name: &str) -> Option<std::path::PathBuf> {
    // A folder can be in either root, and so can its icon: the shipped Test Tools
    // carries one, and a folder of the user's own beside it carries its own. Asked
    // in the same order a duplicate app is resolved, so the later root answers first.
    flipper_ui::app::roots().iter().rev().find_map(|root| {
        let mut dir = root.clone();
        for step in path {
            dir.push(step);
        }
        let icon = dir.join(name).join("icon.png");
        icon.is_file().then_some(icon)
    })
}

pub(crate) fn app_labels(
    apps: &[flipper_ui::AppEntry],
    rows: &[AppRow],
    path: &[String],
) -> Vec<AppLabel> {
    rows.iter()
        .map(|row| match row {
            AppRow::Folder(name, count) => AppLabel {
                label: name.clone(),
                tag: String::new(),
                status: count.to_string(),
                icon: folder_icon(path, name),
                folder: true,
            },
            // An app that is run through something says so, in the dim tone the
            // status column already uses: a script is not the same kind of thing as a
            // program, and the row is where that belongs.
            AppRow::App(at) => AppLabel {
                label: apps.get(*at).map_or_else(String::new, |a| a.name.clone()),
                tag: String::new(),
                status: apps.get(*at).map_or_else(String::new, |a| a.tag().to_string()),
                icon: apps.get(*at).and_then(|a| a.icon_path()),
                folder: false,
            },
        })
        .collect()
}

/// The decoded icons, by the file they came from and when it was written.
///
/// A list is applied again on every key, and decoding six PNGs each time is work that
/// answers the same question every time. The mtime is in the key so a redeployed
/// bundle brings its new icon rather than the one already held.
pub(crate) fn icon_cached(path: &std::path::Path) -> Option<(slint::Image, i32)> {
    use std::cell::RefCell;
    use std::collections::HashMap;

    // Thread local rather than static: a Slint image is neither Send nor Sync, and
    // the list is only ever applied from the thread that draws it.
    thread_local! {
        static ICONS: RefCell<HashMap<(std::path::PathBuf, u128), (slint::Image, i32)>> =
            RefCell::new(HashMap::new());
    }
    let stamp = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = (path.to_path_buf(), stamp);
    ICONS.with(|icons| {
        if let Some(found) = icons.borrow().get(&key) {
            return Some(found.clone());
        }
        let decoded = load_icon(path)?;
        icons.borrow_mut().insert(key, decoded.clone());
        Some(decoded)
    })
}

/// A row's icon from an app's PNG, the shape the menu's own icons have: 14px wide,
/// the alpha is the shape, and a strip of 14px frames animates while the row is
/// selected. Decoded here rather than by Slint, whose image decoders this build
/// leaves out; a 14px icon is nothing to decode on every visit to the list.
pub(crate) fn load_icon(path: &std::path::Path) -> Option<(slint::Image, i32)> {
    let file = std::fs::File::open(path).ok()?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let pixels = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::GrayscaleAlpha => {
            pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect()
        }
        _ => return None,
    };
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &rgba,
        info.width,
        info.height,
    );
    let frames = if info.width > 0 { (info.height / info.width).max(1) } else { 1 };
    Some((slint::Image::from_rgba8(buffer), frames as i32))
}

/// Where the Apps list says you are: the folders walked into, and nothing at the top.
///
/// The same rule the menus follow. The main menu draws no trail because arriving
/// somewhere you chose from the only screen above it needs no explaining, and the
/// Apps list is that screen for its folders: empty at the top, a trail inside one.
pub(crate) fn app_trail(path: &[String]) -> String {
    path.iter().map(|folder| format!("> {folder}")).collect::<Vec<_>>().join(" ")
}

/// The manager's own name, which is also the trail over both of its screens.
pub(crate) const MANAGER_TITLE: &str = "App Manager";

/// The trail over the manager's info page, under Settings where the manager lives.
pub(crate) fn manager_info_trail(app: &flipper_ui::AppEntry) -> String {
    format!("> {} > {MANAGER_TITLE} > {}", demo::SETTINGS.title, app.name)
}

/// The manager's list: every installed app, flat, whatever folder it sits in, with
/// the runtime tag beside it as the Apps list shows it so the two read alike.
pub(crate) fn manager_labels(apps: &[flipper_ui::AppEntry]) -> Vec<AppLabel> {
    apps.iter()
        .map(|app| AppLabel {
            label: app.name.clone(),
            tag: String::new(),
            status: app.tag().to_string(),
            icon: None,
            folder: false,
        })
        .collect()
}

/// The Install tab's list: what the catalogue offers, with the size to be fetched
/// beside each, or the word for one that is already here.
///
/// The size is what the entry published rather than anything measured, since nothing
/// has been downloaded yet, and it is the number the confirmation will repeat.
pub(crate) fn offer_labels(
    offers: &[flipper_ui::catalogue::Listing],
    roots: &[std::path::PathBuf],
) -> Vec<AppLabel> {
    offers
        .iter()
        .map(|offer| {
            let what = if offer.present(roots) {
                "installed".to_string()
            } else {
                flipper_ui::app::human_size(offer.size)
            };
            AppLabel {
                label: offer.name.clone(),
                // The runtime sits with the name, which is what it is about, rather
                // than with the size, which it is not. A bundle names none and gets
                // none, so only a script carries one.
                tag: offer.runtime.clone(),
                status: what,
                icon: offer.icon_file.clone(),
                folder: false,
            }
        })
        .collect()
}

/// One unselectable row standing in for a list: the catalogue being fetched, or the
/// reason there is nothing to show. A row rather than a caption because the list body
/// draws rows, and a person looking at the tab needs the sentence where the apps
/// would have been.
pub(crate) fn offer_notice(say: &str) -> Vec<AppLabel> {
    vec![AppLabel {
        label: say.to_string(),
        tag: String::new(),
        status: String::new(),
        icon: None,
        folder: false,
    }]
}

/// Draw the manager's list body: the Install tab with what the catalogue offers, or
/// the View tab with every app. Run is offered only where there is something to run.
pub(crate) fn apply_manager(
    screen: &flipper_ui::ui::Root,
    apps: &[flipper_ui::AppEntry],
    offers: &[AppLabel],
    // Whether the Install rows are apps or a notice standing in for them. A notice
    // occupies a row but is not a choice, and drawing the selection frame around it
    // would say it was one.
    pickable: bool,
    install: bool,
    selected: i32,
    scroll: i32,
) {
    let selected = if install && !pickable { -1 } else { selected };
    let rows = if install { offers.to_vec() } else { manager_labels(apps) };
    // The bar says what this list can do, which is not the same on both tabs.
    //
    // On View the right-hand pair are the two lists, Install being the one you are
    // not on. On Install there is nothing left to switch to, so the word changes
    // job: it moves to the last slot and becomes the action, the same one Ok does
    // on the selected row. Which list you are on is the trail's business, above.
    // A notice in place of the list, offline or still looking, has nothing to install.
    let buttons: Vec<String> = match (install, pickable) {
        (true, true) => ["", "", "", "", "Install"],
        (true, false) => ["", "", "", "", ""],
        (false, _) => ["", "", "", "Install", "View"],
    }
    .iter()
    .map(|s| s.to_string())
    .collect();
    let tab = if install { "Install" } else { "View" };
    apply_app_list(
        screen,
        &rows,
        selected,
        &buttons,
        scroll,
        &[demo::SETTINGS.title.into(), MANAGER_TITLE.into(), tab.into()],
    );
}

/// Where an app is, as the info page says it: the user's folder it sits in, or the
/// fact that the image put it there, which is the fact that decides whether it can go.
pub(crate) fn manager_location(app: &flipper_ui::AppEntry) -> String {
    if app.shipped() {
        return "Part of the image".into();
    }
    let mut at = String::from("Apps");
    for folder in &app.group {
        at.push('/');
        at.push_str(folder);
    }
    at
}

/// The info page: what the app is, where it is, and what it occupies, the total first
/// and the parts under it in the dim tone. Parts that are zero are not rows.
pub(crate) fn manager_info_rows(app: &flipper_ui::AppEntry) -> Vec<flipper_ui::ui::DetailRow> {
    use flipper_ui::app::human_size;
    let fp = app.footprint();
    let pair = |label: &str, value: String, dim: bool| flipper_ui::ui::DetailRow {
        kind: 0,
        label: label.into(),
        value: value.as_str().into(),
        percent: 0,
        dim,
    };
    let kind = if app.runtime.is_empty() {
        "AppImage".to_string()
    } else {
        format!("{} script", app.runtime)
    };
    let mut rows = vec![
        pair("Type", kind, false),
        pair("Location", manager_location(app), false),
        flipper_ui::ui::DetailRow {
            kind: 1,
            label: "".into(),
            value: "".into(),
            percent: 0,
            dim: false,
        },
        pair("Size", human_size(fp.total()), false),
        pair("App", human_size(fp.file), true),
    ];
    if fp.data > 0 {
        rows.push(pair("Data", human_size(fp.data), true));
    }
    if fp.cache > 0 {
        rows.push(pair("Cache", human_size(fp.cache), true));
    }
    rows
}

/// Show the list of apps on the shared list body.
pub(crate) fn apply_app_list(
    screen: &flipper_ui::ui::Root,
    rows: &[AppLabel],
    selected: i32,
    buttons: &[String],
    // First visible row: the list owns every row, so it scrolls here.
    scroll: i32,
    // The folders walked into, for the trail above the list.
    path: &[String],
) {
    let scrolls = rows.len() > flipper_ui::theme::count::LIST_VISIBLE_ROWS as usize;
    let items: Vec<flipper_ui::ui::ListItem> = rows
        .iter()
        .map(|row| {
            let (picture, frames) =
                row.icon.as_deref().and_then(icon_cached).unwrap_or((Default::default(), 1));
            let icon = row.folder || picture.size().width > 0;
            let label =
                flipper_ui::layout::menu_label(&row.label, &row.tag, &row.status, icon, scrolls);
            flipper_ui::ui::ListItem {
                label: label.as_str().into(),
                tag: row.tag.as_str().into(),
                status: row.status.as_str().into(),
                // The list's own folder icon, which an icon.png of the folder's replaces
                icon: if row.folder { 14 } else { 0 },
                picture,
                frames,
                chevrons: 0,
                value: Default::default(),
                at_start: false,
                at_end: false,
                // The runtime is a label about the app, not a value of it.
                dim: true,
                bar: false,
                bar_fill: 0.0,
                bar_text_x: 0.0,
            }
        })
        .collect();
    screen.set_app_breadcrumb(app_trail(path).as_str().into());
    screen.set_app_total(items.len() as i32);
    screen.set_app_bar_total(items.len() as i32);
    screen.set_app_bar_offset(scroll);
    screen.set_app_scroll(scroll);
    screen.set_app_selected(selected);
    screen.set_app_items(slint::ModelRc::new(slint::VecModel::from(items)));
    screen.set_app_buttons(slint::ModelRc::new(slint::VecModel::from(
        buttons.iter().map(|h| slint::SharedString::from(h.as_str())).collect::<Vec<_>>(),
    )));
}

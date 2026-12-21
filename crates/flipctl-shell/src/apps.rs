//! The app list and the App Manager: their rows, labels and icons.

#[cfg(all(feature = "device", feature = "wayland"))]
use crate::dialog::KbFor;
#[cfg(feature = "device")]
use crate::dialog::{dialog_wrap, wrap_log, Dialog, DialogAct};
#[cfg(all(feature = "device", feature = "wayland"))]
use crate::hosted::{start_hosted, take_args};
use crate::menu;
#[cfg(feature = "device")]
use crate::panel::{Key, Opened, Turn, EMPTY_BUTTONS};
#[cfg(feature = "device")]
use crate::switcher::{front_card, open_screen, stash_front};
#[cfg(feature = "device")]
use flipper_ui::theme::timing;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
#[cfg(feature = "device")]
use std::time::Duration;
#[cfg(feature = "device")]
use std::time::Instant;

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
            pixels.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect()
        }
        _ => return None,
    };
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &rgba,
        info.width,
        info.height,
    );
    let frames = info.height.checked_div(info.width).map_or(1, |n| n.max(1));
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
    format!("> {} > {MANAGER_TITLE} > {}", menu::SETTINGS.title, app.name)
}

/// The manager's list: every installed app, flat, whatever folder it sits in, with
/// its icon and the runtime tag beside it as the Apps list shows them so the two
/// read alike.
pub(crate) fn manager_labels(apps: &[flipper_ui::AppEntry]) -> Vec<AppLabel> {
    apps.iter()
        .map(|app| AppLabel {
            label: app.name.clone(),
            tag: String::new(),
            status: app.tag().to_string(),
            icon: app.icon_path(),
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
        &[menu::SETTINGS.title.into(), MANAGER_TITLE.into(), tab.into()],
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

/// What the catalogue offers, and how far along asking is.
///
/// Asked in a thread every time the Install tab is opened, because it is a network
/// round trip and the render loop cannot wait on one. Not asked at startup: most
/// of the time nobody opens the tab, and a device with no network should not spend
/// twenty seconds of every boot finding that out.
///
/// Every time rather than once, because the catalogue is somebody else's file and
/// it changes. An index held for the life of the process goes on naming a download
/// that has been renamed or withdrawn, and what the person sees for that is the
/// server refusing a URL they cannot see and no way to ask again.
pub(crate) enum Shop {
    /// Nobody has opened the tab yet.
    Closed,
    /// A thread is fetching the index.
    Opening(
        std::sync::mpsc::Receiver<
            Result<Vec<flipper_ui::catalogue::Listing>, flipper_ui::catalogue::Unavailable>,
        >,
    ),
    /// What is on offer.
    Open(Vec<flipper_ui::catalogue::Listing>),
    /// Asked, and the answer was no. Why is on the notice row that replaced the
    /// list, so it is not held twice.
    Shut,
}

/// What an install sends back as it runs. One thread takes the whole queue, so a
/// script and the runtime it needs are one operation that either finishes or does
/// not, rather than two a person has to sequence.
pub(crate) enum Step {
    /// Starting on this one, of a queue this long.
    Begin(String, usize, usize),
    /// Bytes so far and bytes expected, for the file in hand.
    Fetching(u64, u64),
    Failed(String),
    /// Every file in the queue arrived and passed its checksum.
    Done,
}

/// An install under way: what it is fetching and how far it has got.
pub(crate) struct Installing {
    /// The name on the dialog, which is the file being fetched right now.
    pub(crate) name: String,
    /// Which of how many, so a two-file install says so.
    pub(crate) at: usize,
    pub(crate) of: usize,
    pub(crate) so_far: u64,
    pub(crate) total: u64,
    pub(crate) rx: std::sync::mpsc::Receiver<Step>,
}

/// Installing an app's dependencies.
///
/// Three stages, each off the render loop because dpkg-query, apt and pip all
/// block for a long time: a check when the app is opened, a dialog asking the
/// user, then the install itself with its output on a log screen.
pub(crate) enum Deps {
    /// A check is running for the app at this index.
    Checking(i32, std::sync::mpsc::Receiver<flipper_ui::app::Missing>),
    /// The dialog is up, waiting for an answer.
    Asking(i32, flipper_ui::app::Missing),
    /// Installing, with output arriving and a result at the end.
    Installing(
        i32,
        std::sync::mpsc::Receiver<String>,
        std::sync::mpsc::Receiver<Result<(), String>>,
    ),
    /// Finished, with the log left on screen.
    Done(i32, Result<(), String>),
}

/// The Apps screen: what is in the folder, and where the list is.
pub(crate) struct AppList {
    /// The bundles in the user's Apps folder. Re-read whenever the Apps screen opens,
    /// so a file copied onto the device shows up without restarting this. Discovery
    /// is a directory listing and a stat per bundle, which is nothing next to opening
    /// a menu: a bundle is opened only the first time it is seen.
    pub(crate) apps: Vec<flipper_ui::AppEntry>,
    pub(crate) selected: i32,
    /// The folder the app list is showing, empty at the top. Apps live in folders
    /// under apps/ and the list browses them, so this is where Back goes to.
    pub(crate) path: Vec<String>,
    /// First visible row of the app list. More apps than the viewport holds means
    /// the list scrolls and shows a bar, exactly as the menu does.
    pub(crate) scroll: i32,
    /// Draw the list again the next turn it is on screen, as the manager's `dirty`
    /// does, and true to start with because that body holds nothing until somebody
    /// walks into it.
    ///
    /// Its rows are only built on the way in, which was fine while the only way to
    /// reach it was to walk there. An app started from the browser has no list
    /// behind it, so closing one handed the screen back to an Apps list that had
    /// never been drawn, and it came back empty.
    pub(crate) dirty: bool,
}

/// The app manager: which tab, which row, and which app the info page is about.
/// `dirty` asks for its list to be drawn again on the next turn it is on screen,
/// which is how it comes back right after an app started from it has run: the list
/// body is shared with the Apps screen, and whatever was drawn into it in between is
/// not the manager's.
pub(crate) struct Manager {
    pub(crate) install: bool,
    pub(crate) selected: i32,
    pub(crate) scroll: i32,
    pub(crate) info: Option<usize>,
    pub(crate) dirty: bool,
    pub(crate) shop: Shop,
    /// The Install tab's rows, rebuilt when the catalogue arrives or an install
    /// finishes rather than on every draw: building them stats every file, and
    /// whether they can be chosen at all.
    pub(crate) offers: Vec<AppLabel>,
    pub(crate) pickable: bool,
    pub(crate) installing: Option<Installing>,
}

/// The dependency flow of the app being opened, and the log of its install.
pub(crate) struct DepsView {
    pub(crate) stage: Option<Deps>,
    pub(crate) log: Vec<String>,
    pub(crate) offset: i32,
    /// Stick to the tail while output arrives, until the user scrolls back. Same
    /// behaviour as an app's own log: watch it live, or read what went past.
    pub(crate) follow: bool,
    /// Whether the user has walked away from the install's log. apt keeps running and
    /// its lines keep arriving; this only says the panel is showing something else, which
    /// is what makes a long install survivable. The app's card in the deck brings it back,
    /// and so does its row.
    pub(crate) detached: bool,
    /// What the install was asked to do, kept so it can be asked again. An install that
    /// failed is the case: the answer has not changed, and making the user walk back out
    /// to the list and in again to say the same thing is a worse answer than a key on the
    /// screen they are already looking at.
    pub(crate) missing: Option<flipper_ui::app::Missing>,
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// Start the install for one app, from the answer already given. Both the dialog's
    /// Install and the log's Retry come through here, so a retry cannot drift from a
    /// first attempt.
    pub(crate) fn start_install(&mut self, idx: i32, m: flipper_ui::app::Missing) {
        if !self.effects.allow(format!("install what app {idx} needs")) {
            return;
        }
        let (log_tx, log_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let mine = m.clone();
        std::thread::Builder::new()
            .name("dep-install".into())
            .spawn(move || {
                let r = flipper_ui::app::install(&m, |line| {
                    let _ = log_tx.send(line);
                });
                let _ = done_tx.send(r);
            })
            .ok();
        self.deps_view.log.clear();
        self.deps_view.offset = 0;
        self.deps_view.follow = true;
        self.deps_view.detached = false;
        self.deps_view.missing = Some(mine);
        self.deps_view.stage = Some(Deps::Installing(idx, log_rx, done_rx));
    }

    /// The pending install, but only while its log is what the panel is showing. An
    /// install whose log has been put aside is not in front of anything, and treating it
    /// as the front card is how its tile ended up holding a picture of the menu: the
    /// frame is stashed under the front card's name, here and once a second after.
    pub(crate) fn pending_front(&self) -> Option<&str> {
        if self.deps_view.detached {
            None
        } else {
            self.pending_app()
        }
    }

    /// The app a pending question belongs to, by name. Its card is what the user is
    /// looking at while the question is up.
    pub(crate) fn pending_app(&self) -> Option<&str> {
        match self.deps_view.stage.as_ref() {
            Some(
                Deps::Checking(i, _)
                | Deps::Asking(i, _)
                | Deps::Installing(i, ..)
                | Deps::Done(i, _),
            ) => self.app_list.apps.get(*i as usize).map(|a| a.name.as_str()),
            None => None,
        }
    }

    /// Set the app at this index going: check what it needs, on a thread, and put its
    /// card in the deck. Ok on its row and a desktop handing its bundle over both come
    /// through here, so the two cannot drift.
    pub(crate) fn begin_app(&mut self, at: i32) -> bool {
        // The runtime an app is run through has to be there before anything else
        // happens: checked here rather than at the launch, so the answer is a
        // question on the panel and not a key that does nothing. Said the way the
        // unported rows say it, since it is the same kind of answer.
        let refused = self.app_list.apps.get(at as usize).and_then(|entry| {
            flipper_ui::app::launcher_for(&self.app_list.apps, entry)
                .err()
                .map(|why| (entry.name.clone(), why))
        });
        if let Some((name, why)) = refused {
            eprintln!("app            {name} {why}");
            let mut lines = vec![name];
            lines.extend(dialog_wrap(&why.split(' ').map(str::to_string).collect::<Vec<_>>()));
            self.modal.dialog =
                Some(Dialog { lines, left: "Back", right: "", act: DialogAct::None });
        } else if let Some(entry) = self.app_list.apps.get(at as usize).cloned() {
            let (tx, rx) = std::sync::mpsc::channel();
            let for_check = entry.clone();
            std::thread::Builder::new()
                .name("dep-check".into())
                .spawn(move || {
                    let _ = tx.send(flipper_ui::app::missing(&for_check));
                })
                .ok();
            let front = front_card(
                self.pending_front(),
                open_screen(self.screen.get_screen(), &self.nav.stack),
            );
            stash_front(&mut self.deck.recents, front, &self.frame);
            // In the stack from the moment it is started, not from the moment it
            // succeeds: an app waiting on an install is something the user set
            // going, and its card is how they get back to the question.
            self.deck.recents.open(&entry.name, flipper_ui::switcher::Kind::App);
            // Where Back from the app, or from its install, comes back to: the
            // step it was started from, which in the manager is the info page.
            self.deck.launched_from = match self.screen.get_screen() {
                from @ (Screen::Manager | Screen::ManagerInfo) => from,
                _ => Screen::Apps,
            };
            self.deps_view.stage = Some(Deps::Checking(at, rx));
            self.deps_view.log.clear();
            self.deps_view.offset = 0;
        }
        self.deps_view.stage.is_some()
    }

    /// An app asked for from outside the list, by a desktop handing its bundle over or
    /// by a network that wants signing in: to the front if it is already on the panel,
    /// left alone if its install is under way, and otherwise started from the list open
    /// on its own folder with it selected, so an install question lands where a press
    /// on its row would have put it.
    pub(crate) fn open_app(&mut self, at: usize, why: &str) -> crate::panel::Opened {
        let name = self.app_list.apps[at].name.clone();
        #[cfg(feature = "wayland")]
        if self.hosting.wl_apps.iter().any(|a| a.name == name) {
            self.deck.switcher = None;
            self.hosting.wl_front = Some(name.clone());
            self.hosting.wl_since = Instant::now();
            self.hosting.wl_drawn = false;
            self.hosting.wl_fresh = true;
            self.screen.set_screen(Screen::Apps);
            self.deck.launched_from = Screen::Apps;
            self.deck.recents.open(&name, flipper_ui::switcher::Kind::App);
            eprintln!("app            front is {name} (opened {})", why);
            return crate::panel::Opened::Front;
        }
        if self.deps_view.stage.is_some() && self.pending_app() == Some(name.as_str()) {
            self.deps_view.detached = false;
            return crate::panel::Opened::Queued;
        }
        self.deck.switcher = None;
        self.app_list.path = self.app_list.apps[at].group.clone();
        let rows = app_rows(&self.app_list.apps, &self.app_list.path);
        self.app_list.selected =
            rows.iter().position(|r| matches!(r, AppRow::App(i) if *i == at)).unwrap_or(0) as i32;
        self.app_list.scroll = 0;
        apply_app_list(
            &self.screen,
            &app_labels(&self.app_list.apps, &rows, &self.app_list.path),
            self.app_list.selected,
            &EMPTY_BUTTONS,
            self.app_list.scroll,
            &self.app_list.path,
        );
        self.screen.set_screen(Screen::Apps);
        eprintln!("app            {name} opened {}", why);
        if self.begin_app(at as i32) {
            crate::panel::Opened::Starting
        } else {
            crate::panel::Opened::Refused
        }
    }

    /// The app manager: two tabs on the soft keys, a list to walk, and the
    /// D-pad's Back to leave.
    pub(crate) fn manager_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        // A notice is a row but not a choice, so the Install tab counts only
        // what is actually on offer.
        let count = if self.mgr.install {
            if self.mgr.pickable {
                self.mgr.offers.len() as i32
            } else {
                0
            }
        } else {
            self.app_list.apps.len() as i32
        };
        match event.key {
            FlipperKey::Down if count > 0 => {
                self.mgr.selected = (self.mgr.selected + 1).rem_euclid(count);
            }
            FlipperKey::Up if count > 0 => {
                self.mgr.selected = (self.mgr.selected - 1).rem_euclid(count);
            }
            // A tab acts at once and flashes its own key: nothing is being
            // opened, so there is no flash to wait out. Only from View:
            // the Install tab has no button on this slot.
            FlipperKey::Edit if !self.mgr.install => {
                self.mgr.install = true;
                self.mgr.selected = 0;
                self.mgr.scroll = 0;
                // Opening the tab is what asks the server, and opening it
                // again asks again: the catalogue is a file on a server and a
                // copy of it held from an earlier visit can name a download
                // that has since moved. A thread already running is left alone
                // rather than joined by a second one.
                if !matches!(self.mgr.shop, Shop::Opening(_)) {
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(flipper_ui::catalogue::fetch_index());
                    });
                    self.mgr.shop = Shop::Opening(rx);
                    self.mgr.offers = offer_notice("Looking for apps");
                    self.mgr.pickable = false;
                }
                self.press.only(3, Instant::now() + self.flash);
            }
            // The last slot acts on the selected row, and the bar names what
            // that is: Install asks about fetching it, View opens what is
            // known about it. Either way it is what Ok does, reached by the
            // key the button sits over.
            FlipperKey::Run if count > 0 => {
                self.press.soft(FlipperKey::Run, 4, Instant::now() + self.flash);
            }
            FlipperKey::Ok if count > 0 => {
                self.press.row(FlipperKey::Ok, Instant::now() + self.flash);
            }
            // Back out of Install to the list it was reached from, and out
            // of View to the menu. Without the first step the Install tab
            // would be somewhere you can only leave by leaving the manager.
            FlipperKey::Back if self.mgr.install => {
                self.mgr.install = false;
                self.mgr.selected = 0;
                self.mgr.scroll = 0;
                self.press.only(0, Instant::now() + self.flash);
            }
            FlipperKey::Back => {
                self.menu_again();
                eprintln!("screen         menu");
            }
            _ => {}
        }
        if self.screen.get_screen() == Screen::Manager {
            // Recounted: a tab key has just changed which list this is.
            let count = match (self.mgr.install, self.mgr.pickable) {
                (true, true) => self.mgr.offers.len() as i32,
                (true, false) => 0,
                (false, _) => self.app_list.apps.len() as i32,
            };
            let visible = flipper_ui::theme::count::LIST_VISIBLE_ROWS;
            self.mgr.selected = self.mgr.selected.min((count - 1).max(0));
            self.mgr.scroll = self.mgr.scroll.clamp(
                (self.mgr.selected - visible + 1).max(0),
                self.mgr.selected.min((count - visible).max(0)),
            );
            apply_manager(
                &self.screen,
                &self.app_list.apps,
                &self.mgr.offers,
                self.mgr.pickable,
                self.mgr.install,
                self.mgr.selected,
                self.mgr.scroll,
            );
        }
        Key::Taken
    }

    /// The manager's info page: Back leaves it, and the run key asks to remove
    /// the app, where the image did not put it there.
    pub(crate) fn manager_info_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let removable =
            self.mgr.info.and_then(|i| self.app_list.apps.get(i)).is_some_and(|a| !a.shipped());
        match event.key {
            FlipperKey::Back | FlipperKey::Escape => {
                self.press.soft(FlipperKey::Escape, 0, Instant::now() + self.flash);
            }
            // Starting the app is the info page's business now: the list
            // screen's slots are spoken for by the two tabs.
            FlipperKey::Edit => {
                self.press.soft(FlipperKey::Edit, 3, Instant::now() + self.flash);
            }
            FlipperKey::Run if removable => {
                self.press.soft(FlipperKey::Run, 4, Instant::now() + self.flash);
            }
            _ => {}
        }
        Key::Taken
    }

    /// The app list, which is a browse: folders are entered and apps are
    /// started.
    pub(crate) fn app_list_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let rows = app_rows(&self.app_list.apps, &self.app_list.path);
        let count = rows.len() as i32;
        match event.key {
            FlipperKey::Down if count > 0 => {
                self.app_list.selected = (self.app_list.selected + 1).rem_euclid(count);
            }
            FlipperKey::Up if count > 0 => {
                self.app_list.selected = (self.app_list.selected - 1).rem_euclid(count);
            }
            // Flash the row first and act when the flash ends, which is
            // what a menu row does. Without it the only feedback was the
            // screen changing, so an app that opens a dialog instead
            // looked like it had ignored the key.
            FlipperKey::Ok | FlipperKey::Run if count > 0 => {
                self.press.row(FlipperKey::Ok, Instant::now() + self.flash);
            }
            // Out of a folder first, and out of the list only from the top:
            // Back is one step up whatever it is standing in.
            FlipperKey::Back | FlipperKey::Escape => {
                if self.app_list.path.pop().is_some() {
                    self.app_list.selected = 0;
                    self.app_list.scroll = 0;
                } else {
                    self.screen.set_screen(Screen::Menu);
                }
            }
            _ => {}
        }
        let rows = app_rows(&self.app_list.apps, &self.app_list.path);
        let visible = flipper_ui::theme::count::LIST_VISIBLE_ROWS;
        self.app_list.selected = self.app_list.selected.min((rows.len() as i32 - 1).max(0));
        self.app_list.scroll = self.app_list.scroll.clamp(
            (self.app_list.selected - visible + 1).max(0),
            self.app_list.selected.min((rows.len() as i32 - visible).max(0)),
        );
        apply_app_list(
            &self.screen,
            &app_labels(&self.app_list.apps, &rows, &self.app_list.path),
            self.app_list.selected,
            &EMPTY_BUTTONS,
            self.app_list.scroll,
            &self.app_list.path,
        );
        Key::Taken
    }

    /// The dependency flow owns the keys while it is on screen. Its dialog
    /// goes through the normal dialog path below; the log does not, because
    /// it scrolls.
    pub(crate) fn deps_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let Some(stage) = self.deps_view.stage.as_ref().filter(|_| !self.deps_view.detached) else {
            return Key::Passed;
        };
        match stage {
            Deps::Checking(..) => return Key::Taken,
            Deps::Installing(..) => {
                // Scroll, or leave. What must not happen is cancelling: an apt run
                // stopped halfway leaves packages half configured. Leaving is not
                // cancelling -- the install has its own thread and keeps sending
                // lines into deps_log -- and a slow install cannot hold the panel
                // for its whole length. Back is labelled on this screen, so it has
                // to do something.
                match event.key {
                    FlipperKey::Down => self.deps_view.offset += 1,
                    FlipperKey::Up => {
                        self.deps_view.offset = (self.deps_view.offset - 1).max(0);
                        self.deps_view.follow = false;
                    }
                    FlipperKey::Escape | FlipperKey::Back => {
                        // The card is what leads back here, so it gets the log as
                        // it looked when it was put aside. Without this the tile
                        // carries whatever it was last given -- nothing at all for
                        // an install started from the row, since the app has no
                        // output to draw one from yet.
                        let front = self.pending_app().map(str::to_string);
                        stash_front(&mut self.deck.recents, front, &self.frame);
                        self.deps_view.detached = true;
                        self.screen.set_screen(self.deck.launched_from);
                        eprintln!("app            left the install log; it keeps going");
                    }
                    _ => {}
                }
                return Key::Taken;
            }
            Deps::Done(idx, result) => {
                let idx = *idx;
                let ok = result.is_ok();
                match event.key {
                    FlipperKey::Down => self.deps_view.offset += 1,
                    FlipperKey::Up => self.deps_view.offset = (self.deps_view.offset - 1).max(0),
                    // A failed install, started again from here under the same
                    // word the dialog used. Without it the way back is out to the
                    // list and in again, answering a question already answered.
                    FlipperKey::Run if !ok => {
                        match (
                            self.app_list.apps.get(idx as usize).cloned(),
                            self.deps_view.missing.clone(),
                        ) {
                            (Some(entry), Some(m)) => {
                                eprintln!("app            installing for {} again", entry.name);
                                self.start_install(idx, m);
                            }
                            // Nothing kept to repeat, so ask from the top rather
                            // than guess at what was needed.
                            _ => {
                                self.deps_view.stage = None;
                                self.screen.set_screen(self.deck.launched_from);
                            }
                        }
                    }
                    FlipperKey::Escape | FlipperKey::Back => {
                        self.deps_view.stage = None;
                        // Leaving without starting it: the card goes with
                        // the question. A card is something the user has
                        // running or a question they still owe an answer
                        // to, and this is neither.
                        if !ok {
                            if let Some(entry) = self.app_list.apps.get(idx as usize) {
                                self.deck.recents.close(&entry.name);
                            }
                        }
                        self.screen.set_screen(self.deck.launched_from);
                    }
                    // A successful install runs the app it was for.
                    FlipperKey::Ok | FlipperKey::Run if ok => {
                        self.deps_view.stage = None;
                        if let Some(entry) = self.app_list.apps.get(idx as usize) {
                            {
                                let _ = entry;
                                // Back comes back to where begin_app! said it
                                // was started, not to this log.
                                if matches!(
                                    self.deck.launched_from,
                                    Screen::Manager | Screen::ManagerInfo
                                ) {
                                    self.mgr.dirty = true;
                                }
                                #[cfg(feature = "wayland")]
                                {
                                    let args =
                                        take_args(&mut self.hosting.launch_args, &entry.name);
                                    self.hosting.wl_front =
                                        if self.effects.allow(format!("start {}", entry.name)) {
                                            start_hosted(
                                                entry,
                                                &self.app_list.apps,
                                                &mut self.hosting.host,
                                                &mut self.hosting.wl_apps,
                                                &args,
                                            )
                                        } else {
                                            None
                                        };
                                    self.hosting.wl_since = Instant::now();
                                    self.hosting.wl_drawn = false;
                                    self.hosting.wl_fresh = true;
                                    // Anything pressed before the app existed
                                    // was not aimed at it. Back and AppSwitch
                                    // put the front app away, so a press left
                                    // in the queue sent the app that had just
                                    // started straight to the background,
                                    // which read as "it shows nothing until I
                                    // switch to it and back".
                                    self.drop_pending = true;
                                    if self.hosting.wl_front.is_some() {
                                        self.deck
                                            .recents
                                            .open(&entry.name, flipper_ui::switcher::Kind::App);
                                    }
                                }
                                return Key::Taken;
                            }
                        }
                    }
                    _ => {}
                }
                return Key::Taken;
            }
            Deps::Asking(..) => {}
        }
        Key::Passed
    }

    /// Ok on the Apps list, once it has flashed: into a folder, or start the app.
    pub(crate) fn apps_act(&mut self) -> Turn {
        let rows = app_rows(&self.app_list.apps, &self.app_list.path);
        // A folder is walked into rather than started.
        if let Some(AppRow::Folder(name, _)) = rows.get(self.app_list.selected as usize) {
            self.app_list.path.push(name.clone());
            self.app_list.selected = 0;
            self.app_list.scroll = 0;
            let rows = app_rows(&self.app_list.apps, &self.app_list.path);
            apply_app_list(
                &self.screen,
                &app_labels(&self.app_list.apps, &rows, &self.app_list.path),
                self.app_list.selected,
                &EMPTY_BUTTONS,
                self.app_list.scroll,
                &self.app_list.path,
            );
            return Turn::Next;
        }
        // Check what it needs before starting it. An app whose
        // packages are missing would otherwise die on import with its
        // traceback in the journal and nothing on screen.
        let at = match rows.get(self.app_list.selected as usize) {
            Some(AppRow::App(at)) => *at as i32,
            _ => -1,
        };
        // Its install is already running and its log was put aside: this row
        // is how the user asks for it back. Checking again would start a
        // second check for work already in flight and throw away the log of
        // the first, which is what left a hidden build with no way back to it.
        if self.deps_view.stage.is_some()
            && self.deps_view.detached
            && self.app_list.apps.get(at as usize).map(|a| a.name.as_str()) == self.pending_app()
        {
            self.deps_view.detached = false;
            eprintln!("app            back to the install log");
            return Turn::Next;
        }
        let _ = self.begin_app(at);
        Turn::Carry
    }

    /// Ok or Run on the Install tab, once it has flashed: what installing would take.
    pub(crate) fn shop_act(&mut self) {
        // The Install tab: what it costs and what it drags along, asked
        // before a byte is fetched rather than reported afterwards.
        use flipper_ui::app::human_size;
        use flipper_ui::catalogue::{needs, Needs};
        let offers = match &self.mgr.shop {
            Shop::Open(offers) => offers.as_slice(),
            _ => &[],
        };
        if let Some(offer) = offers.get(self.mgr.selected as usize) {
            self.modal.dialog = Some(if offer.present(&self.app_roots) {
                // Nothing to ask, so it goes by itself like the others.
                let lines = vec![offer.name.clone(), "is already installed".into()];
                self.modal.notice = Some((
                    lines.clone(),
                    Instant::now() + Duration::from_millis(timing::NOTICE_MS as u64),
                ));
                Dialog { lines, left: "Back", right: "", act: DialogAct::None }
            } else {
                match needs(offer, &self.app_list.apps, offers) {
                    Needs::Nothing => Dialog {
                        lines: vec![offer.name.clone(), human_size(offer.size)],
                        left: "Back",
                        right: "Install",
                        act: DialogAct::Install(self.mgr.selected as usize),
                    },
                    Needs::Runtime(runtime) => Dialog {
                        lines: vec![
                            offer.name.clone(),
                            format!("needs {}", runtime.name),
                            human_size(offer.size + runtime.size),
                        ],
                        left: "Back",
                        right: "Install",
                        act: DialogAct::Install(self.mgr.selected as usize),
                    },
                    Needs::Unavailable(runtime) => Dialog {
                        lines: vec![
                            offer.name.clone(),
                            format!("needs the {runtime} runtime"),
                            "which is not on offer".into(),
                        ],
                        left: "Back",
                        right: "",
                        act: DialogAct::None,
                    },
                }
            });
        }
    }

    /// Ok or Run on an installed app, once it has flashed: its info page.
    pub(crate) fn manager_act(&mut self) {
        if let Some(app) = self.app_list.apps.get(self.mgr.selected as usize) {
            self.mgr.info = Some(self.mgr.selected as usize);
            let rows = manager_info_rows(app);
            self.screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
            self.screen.set_detail_offset(0);
            self.screen.set_detail_at_start(false);
            self.screen.set_detail_at_end(false);
            let remove = if app.shipped() { "" } else { "Uninstall" };
            self.screen.set_detail_buttons(menu::labels(&["", "", "", "Run", remove]));
            self.screen.set_breadcrumb(manager_info_trail(app).as_str().into());
            self.screen.set_screen(Screen::ManagerInfo);
            eprintln!("screen         app manager: {}", app.name);
        }
    }

    /// A press on an app's info page, once it has flashed.
    pub(crate) fn manager_info_act(&mut self, key: FlipperKey) {
        match key {
            FlipperKey::Edit => {
                if let Some(at) = self.mgr.info {
                    let _ = self.begin_app(at as i32);
                }
            }
            FlipperKey::Escape => {
                self.mgr.info = None;
                apply_manager(
                    &self.screen,
                    &self.app_list.apps,
                    &self.mgr.offers,
                    self.mgr.pickable,
                    self.mgr.install,
                    self.mgr.selected,
                    self.mgr.scroll,
                );
                self.screen.set_screen(Screen::Manager);
            }
            FlipperKey::Run => {
                if let Some((at, app)) = self
                    .mgr
                    .info
                    .and_then(|i| self.app_list.apps.get(i).map(|a| (i, a)))
                    .filter(|(_, a)| !a.shipped())
                {
                    self.modal.dialog = Some(Dialog {
                        lines: vec![app.name.clone(), "will be removed".into()],
                        left: "Back",
                        right: "Uninstall",
                        act: DialogAct::Uninstall(at),
                    });
                }
            }
            _ => {}
        }
    }

    /// The dependency check and the install it led to: start the app when nothing
    /// is missing, ask when something is, and follow the install's log.
    pub(crate) fn deps_tick(&mut self) -> Turn {
        match self.deps_view.stage.take() {
            Some(Deps::Checking(idx, rx)) => match rx.try_recv() {
                Ok(m) if m.is_empty() => {
                    // Nothing missing: start it, no questions.
                    if let Some(entry) = self.app_list.apps.get(idx as usize) {
                        {
                            let _ = entry;
                            // Back comes back to where begin_app! said it was started.
                            if matches!(
                                self.deck.launched_from,
                                Screen::Manager | Screen::ManagerInfo
                            ) {
                                self.mgr.dirty = true;
                            }
                            #[cfg(feature = "wayland")]
                            {
                                let args = take_args(&mut self.hosting.launch_args, &entry.name);
                                self.hosting.wl_front =
                                    if self.effects.allow(format!("start {}", entry.name)) {
                                        start_hosted(
                                            entry,
                                            &self.app_list.apps,
                                            &mut self.hosting.host,
                                            &mut self.hosting.wl_apps,
                                            &args,
                                        )
                                    } else {
                                        None
                                    };
                                self.hosting.wl_since = Instant::now();
                                self.hosting.wl_drawn = false;
                                self.hosting.wl_fresh = true;
                                // As above: a press that predates the app is not a
                                // request to leave it.
                                self.drop_pending = true;
                                if self.hosting.wl_front.is_some() {
                                    self.deck
                                        .recents
                                        .open(&entry.name, flipper_ui::switcher::Kind::App);
                                    return Turn::Next;
                                }
                            }
                            return Turn::Next;
                        }
                    }
                }
                Ok(m) => {
                    eprintln!(
                        "app            {} needs {}",
                        self.app_list.apps.get(idx as usize).map_or("?", |a| a.name.as_str()),
                        m.summary()
                    );
                    // Name what is being agreed to: consenting to an install
                    // without being told what is not consent.
                    let count = m.apt.len();
                    let mut lines = vec![format!(
                        "Install {count} package{}?",
                        if count == 1 { "" } else { "s" }
                    )];
                    lines.extend(dialog_wrap(&m.apt));
                    self.modal.dialog = Some(Dialog {
                        lines,
                        left: "Cancel",
                        right: "Install",
                        act: DialogAct::InstallDeps,
                    });
                    self.deps_view.stage = Some(Deps::Asking(idx, m));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.deps_view.stage = Some(Deps::Checking(idx, rx));
                }
                Err(_) => {}
            },
            Some(Deps::Installing(idx, log_rx, done_rx)) => {
                while let Ok(line) = log_rx.try_recv() {
                    self.deps_view.log.extend(wrap_log(&line));
                }
                match done_rx.try_recv() {
                    Ok(result) => {
                        if let Err(e) = &result {
                            eprintln!("app            install failed: {e}");
                            // Only when it is not already there: stderr is
                            // streamed into the log, so the reason for a failed
                            // apt run has usually been shown once already and the
                            // title says it failed.
                            if !self.deps_view.log.iter().any(|l| e.contains(l.trim())) {
                                self.deps_view.log.extend(wrap_log(e));
                            }
                        }
                        if self.deps_view.detached {
                            // Done, so the log is worth seeing again: this is where Ready or
                            // Failed is said, and where the Run key sits. Not over a hosted
                            // app, though -- taking the panel from something the user is
                            // using, to announce a build, is worse than letting them come
                            // back to it through the card.
                            #[cfg(feature = "wayland")]
                            let busy = self.hosting.wl_front.is_some();
                            #[cfg(not(feature = "wayland"))]
                            let busy = false;
                            eprintln!(
                                "app            {} finished while its log was hidden: {}{}",
                                self.app_list
                                    .apps
                                    .get(idx as usize)
                                    .map_or("?", |a| a.name.as_str()),
                                if result.is_ok() { "ok" } else { "failed" },
                                if busy { ", staying hidden" } else { ", showing it" }
                            );
                            self.deps_view.detached = busy;
                        }
                        self.deps_view.stage = Some(Deps::Done(idx, result));
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        self.deps_view.stage = Some(Deps::Installing(idx, log_rx, done_rx));
                    }
                    Err(_) => {
                        self.deps_view.stage =
                            Some(Deps::Done(idx, Err("install thread died".into())))
                    }
                }
            }
            other => self.deps_view.stage = other,
        }
        Turn::Carry
    }

    /// The catalogue, once the thread that asked for it has an answer.
    pub(crate) fn shop_tick(&mut self) {
        if let Shop::Opening(rx) = &self.mgr.shop {
            use std::sync::mpsc::TryRecvError;
            match rx.try_recv() {
                Ok(Ok(offers)) => {
                    eprintln!("apps           catalogue: {} on offer", offers.len());
                    self.mgr.offers = offer_labels(&offers, &self.app_roots);
                    self.mgr.pickable = true;
                    self.mgr.shop = Shop::Open(offers);
                    self.mgr.dirty = true;
                }
                Ok(Err(e)) => {
                    eprintln!("apps           catalogue: {e:?}");
                    self.mgr.offers = offer_notice(&e.short());
                    self.mgr.pickable = false;
                    self.mgr.shop = Shop::Shut;
                    self.mgr.dirty = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.mgr.offers = offer_notice("the app catalogue did not answer");
                    self.mgr.pickable = false;
                    self.mgr.shop = Shop::Shut;
                    self.mgr.dirty = true;
                }
            }
        }
    }

    /// An install under way, shown in the dialog it was confirmed in.
    pub(crate) fn install_tick(&mut self) {
        if let Some(inst) = &mut self.mgr.installing {
            use flipper_ui::app::human_size;
            use std::sync::mpsc::TryRecvError;
            let mut ended = None;
            loop {
                match inst.rx.try_recv() {
                    Ok(Step::Begin(name, at, of)) => {
                        inst.name = name;
                        inst.at = at;
                        inst.of = of;
                        inst.so_far = 0;
                    }
                    Ok(Step::Fetching(so_far, total)) => {
                        inst.so_far = so_far;
                        inst.total = total;
                    }
                    Ok(Step::Failed(e)) => {
                        ended = Some(Err(e));
                        break;
                    }
                    Ok(Step::Done) => {
                        ended = Some(Ok(()));
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        ended = Some(Err("the install stopped".into()));
                        break;
                    }
                }
            }
            match ended {
                None => {
                    let which = if inst.of > 1 {
                        format!("{} ({} of {})", inst.name, inst.at + 1, inst.of)
                    } else {
                        inst.name.clone()
                    };
                    self.modal.dialog = Some(Dialog {
                        lines: vec![
                            which,
                            format!(
                                "{} of {}",
                                human_size(inst.so_far),
                                human_size(inst.total.max(inst.so_far))
                            ),
                        ],
                        left: "",
                        right: "",
                        act: DialogAct::None,
                    });
                }
                Some(outcome) => {
                    let name = inst.name.clone();
                    self.mgr.installing = None;
                    // Whatever happened, something may now be on disk that was not
                    // before: a queue can fail on its second file with its first one
                    // installed, so the lists are rebuilt either way.
                    self.app_list.apps = flipper_ui::bundle::discover_all(&self.app_roots);
                    self.app_list.dirty = true;
                    if let Shop::Open(offers) = &self.mgr.shop {
                        self.mgr.offers = offer_labels(offers, &self.app_roots);
                    }
                    self.mgr.dirty = true;
                    self.modal.dialog = match outcome {
                        Ok(()) => {
                            eprintln!("apps           {name} installed");
                            // Said rather than implied. The row behind this changes
                            // to "installed" either way, but a download that ends in
                            // the dialog simply vanishing reads as one that gave up.
                            // It closes by itself once read, since nothing is asked.
                            let lines = vec![name, "installed".into()];
                            self.modal.notice = Some((
                                lines.clone(),
                                Instant::now() + Duration::from_millis(timing::NOTICE_MS as u64),
                            ));
                            Some(Dialog { lines, left: "Back", right: "", act: DialogAct::None })
                        }
                        Err(e) => {
                            eprintln!("apps           {name} not installed: {e}");
                            let words: Vec<String> =
                                e.split(' ').map(str::to_string).collect::<Vec<_>>();
                            let mut lines = vec![name];
                            lines.extend(dialog_wrap(&words));
                            Some(Dialog { lines, left: "Back", right: "", act: DialogAct::None })
                        }
                    };
                }
            }
        }
    }

    /// A desktop handing a bundle over, and the app in front asking for text, to
    /// leave or to record. What comes back is whether it asked to leave, and for
    /// home rather than back.
    pub(crate) fn ipc_tick(&mut self, ipc: &mut Option<flipper_ui::ipc::Listener>) -> Option<bool> {
        #[cfg_attr(not(feature = "wayland"), allow(unused_mut))]
        let mut asked_leave: Option<bool> = None;
        while let Some(req) = ipc.as_mut().and_then(|l| l.poll()) {
            let path = match req.request.clone() {
                flipper_ui::ipc::Request::Ping => {
                    req.ok("flipctl");
                    continue;
                }
                flipper_ui::ipc::Request::Open(path) => path,
                flipper_ui::ipc::Request::Keyboard { title, text, pid } => {
                    // Over the app that asked, and only while it is the one in front:
                    // the keys are going to it, so it is the only one that can expect
                    // them to come back as text.
                    #[cfg(feature = "wayland")]
                    {
                        let asker = self
                            .hosting
                            .wl_front
                            .as_deref()
                            .filter(|_| {
                                self.hosting.wl_drawn
                                    && self.keyboard.input.is_none()
                                    && self.usb.question.is_none()
                            })
                            .and_then(|name| self.hosting.wl_apps.iter().find(|a| a.name == name))
                            .filter(|a| a.owns(pid));
                        if let Some(app) = asker {
                            eprintln!("app            {} asks for text", app.name);
                            self.keyboard.input =
                                Some(flipper_ui::keyboard::TextInput::new(&title, &text));
                            self.keyboard.purpose = KbFor::App {
                                name: app.name.clone(),
                                asked: req,
                                over: self.screen.get_screen(),
                            };
                            self.keyboard.dirty = true;
                            self.press.cancel();
                            self.screen.set_screen(Screen::TextInput);
                            self.window.request_redraw();
                        } else {
                            req.refused("only the app in front can ask, one at a time");
                        }
                    }
                    #[cfg(not(feature = "wayland"))]
                    {
                        let _ = (title, text, pid);
                        req.refused("no app is in front");
                    }
                    continue;
                }
                flipper_ui::ipc::Request::Leave { pid, home } => {
                    // Only from the app in front, the one the Back it answers went to.
                    #[cfg(feature = "wayland")]
                    {
                        let asker = self
                            .hosting
                            .wl_front
                            .as_deref()
                            .and_then(|name| self.hosting.wl_apps.iter().find(|a| a.name == name))
                            .filter(|a| a.owns(pid));
                        if asker.is_some() {
                            asked_leave = Some(home);
                            req.done();
                        } else {
                            req.refused("only the app in front can leave");
                        }
                    }
                    #[cfg(not(feature = "wayland"))]
                    {
                        let _ = (pid, home);
                        req.refused("no app is in front");
                    }
                    continue;
                }
                flipper_ui::ipc::Request::ScreenRecord { pid } => {
                    // From the app in front, which goes to the background as it is
                    // answered so that what it records is the screen underneath.
                    #[cfg(feature = "wayland")]
                    {
                        let asker = self
                            .hosting
                            .wl_front
                            .as_deref()
                            .filter(|_| self.hosting.rec_tap.is_none())
                            .and_then(|name| self.hosting.wl_apps.iter().find(|a| a.name == name))
                            .filter(|a| a.owns(pid))
                            .map(|a| a.name.clone());
                        match asker {
                            Some(name) => match req
                                .stream()
                                .and_then(|s| flipper_ui::screen_rec::Tap::new(s, name.clone()))
                            {
                                Ok(tap) => {
                                    eprintln!("app            {name} records the panel");
                                    self.hosting.rec_tap = Some(tap);
                                    asked_leave = Some(false);
                                    self.screen.set_recording(true);
                                    self.hosting.strip_for = None;
                                }
                                Err(e) => eprintln!("app            {name} cannot record: {e}"),
                            },
                            None => req.refused("only the app in front can record, one at a time"),
                        }
                    }
                    #[cfg(not(feature = "wayland"))]
                    {
                        let _ = pid;
                        req.refused("no app is in front");
                    }
                    continue;
                }
            };
            if !menu::can_host_apps() {
                req.err("cannot host apps");
                continue;
            }
            // A file copied a second ago is listed too.
            self.app_list.apps = flipper_ui::bundle::discover_all(&self.app_roots);
            self.app_list.dirty = true;
            let at = match self.app_list.apps.iter().position(|a| a.bundle == path) {
                Some(at) => at,
                None => match flipper_ui::bundle::read(&path, &[]) {
                    Ok(entry) => {
                        self.app_list.apps.push(entry);
                        self.app_list.apps.len() - 1
                    }
                    Err(flipper_ui::app::Skip::NotOurs) => {
                        req.err("not a flipctl app");
                        continue;
                    }
                    Err(flipper_ui::app::Skip::NotAppImage) => {
                        req.err("not an AppImage");
                        continue;
                    }
                    Err(flipper_ui::app::Skip::Unreadable(_)) => {
                        req.err("not found");
                        continue;
                    }
                },
            };
            let name = self.app_list.apps[at].name.clone();
            match self.open_app(at, "from a desktop") {
                #[cfg(feature = "wayland")]
                Opened::Front => req.ok(&format!("front {name}")),
                Opened::Queued => req.ok(&format!("queued {name}")),
                Opened::Starting => req.ok(&format!("starting {name}")),
                Opened::Refused => req.err(&format!("{name} cannot start; the panel says why")),
            }
        }
        asked_leave
    }

    /// The Apps list, drawn again once it is the screen and something changed.
    pub(crate) fn app_list_tick(&mut self) {
        if self.app_list.dirty && self.screen.get_screen() == Screen::Apps {
            self.app_list.dirty = false;
            let rows = app_rows(&self.app_list.apps, &self.app_list.path);
            self.app_list.selected = self.app_list.selected.min((rows.len() as i32 - 1).max(0));
            self.app_list.scroll = self.app_list.scroll.min(self.app_list.selected);
            apply_app_list(
                &self.screen,
                &app_labels(&self.app_list.apps, &rows, &self.app_list.path),
                self.app_list.selected,
                &EMPTY_BUTTONS,
                self.app_list.scroll,
                &self.app_list.path,
            );
        }
    }

    /// The manager's list, drawn again once it is the screen and something changed.
    pub(crate) fn manager_tick(&mut self) {
        if self.mgr.dirty && self.screen.get_screen() == Screen::Manager {
            self.mgr.dirty = false;
            apply_manager(
                &self.screen,
                &self.app_list.apps,
                &self.mgr.offers,
                self.mgr.pickable,
                self.mgr.install,
                self.mgr.selected,
                self.mgr.scroll,
            );
        }
    }

    /// The install log, while there is one to show and nothing covers it.
    pub(crate) fn log_tick(&mut self) {
        if self.deck.switcher.is_none()
            && !self.deps_view.detached
            && matches!(self.deps_view.stage, Some(Deps::Installing(..)) | Some(Deps::Done(..)))
        {
            let visible = flipper_ui::theme::count::LOG_VISIBLE_LINES;
            let total = self.deps_view.log.len() as i32;
            let bottom = (total - visible).max(0);
            // Following stops when the user scrolls back and resumes when they
            // return to the bottom, so a long apt run can be read as it goes.
            if self.deps_view.offset >= bottom {
                self.deps_view.follow = true;
            }
            // Follow in both stages, not just while installing: the last lines
            // arrive in the same iteration as the result, so a check for
            // Installing here leaves them off the bottom of the screen for good.
            if self.deps_view.follow {
                self.deps_view.offset = bottom;
            }
            self.deps_view.offset = self.deps_view.offset.clamp(0, bottom);
            let window: Vec<slint::SharedString> = self
                .deps_view
                .log
                .iter()
                .skip(self.deps_view.offset as usize)
                .take(visible as usize)
                .map(|l| slint::SharedString::from(l.as_str()))
                .collect();
            let done = matches!(self.deps_view.stage, Some(Deps::Done(_, Ok(()))));
            self.screen.set_app_title(
                match &self.deps_view.stage {
                    Some(Deps::Done(_, Ok(()))) => "Ready",
                    Some(Deps::Done(_, Err(_))) => "Failed",
                    _ => "Working",
                }
                .into(),
            );
            self.screen.set_app_lines(slint::ModelRc::new(slint::VecModel::from(window)));
            self.screen.set_app_log_total(total);
            self.screen.set_app_log_offset(self.deps_view.offset);
            // A failed install offers the same key it was started with, and the same
            // word: Install again, not something called Retry.
            let again = matches!(&self.deps_view.stage, Some(Deps::Done(_, Err(_))))
                && self.deps_view.missing.is_some();
            self.screen.set_app_buttons(menu::labels(&if done {
                ["", "", "", "", "Run"]
            } else if again {
                ["", "", "", "", "Install"]
            } else {
                ["", "", "", "", ""]
            }));
            self.screen.set_screen(Screen::AppLog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_ui::AppEntry;
    use std::path::PathBuf;

    fn app(name: &str, group: &[&str]) -> AppEntry {
        AppEntry {
            name: name.into(),
            key: format!("flipctl-shell-test-{name}"),
            bundle: PathBuf::from(format!("/nonexistent/Apps/{name}.AppImage")),
            group: group.iter().map(|g| g.to_string()).collect(),
            ..Default::default()
        }
    }

    fn shape(rows: &[AppRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                AppRow::Folder(name, count) => format!("{name}/{count}"),
                AppRow::App(at) => at.to_string(),
            })
            .collect()
    }

    #[test]
    fn folders_come_first_sorted_and_count_what_is_under_them() {
        let apps = [
            app("Hello", &[]),
            app("Doom", &["Games"]),
            app("Scan", &["Network"]),
            app("Deep", &["Network", "Tools"]),
            app("Chess", &["Games"]),
            app("World", &[]),
        ];
        assert_eq!(shape(&app_rows(&apps, &[])), ["Games/2", "Network/2", "0", "5"]);
        assert_eq!(shape(&app_rows(&apps, &["Network".into()])), ["Tools/1", "2"]);
        assert!(app_rows(&apps, &["Nothing".into()]).is_empty());
    }

    #[test]
    fn trails_name_the_folders() {
        assert_eq!(app_trail(&[]), "");
        assert_eq!(app_trail(&["Games".into(), "Old".into()]), "> Games > Old");
        assert_eq!(manager_info_trail(&app("Doom", &[])), "> Settings > App Manager > Doom");
    }

    #[test]
    fn the_manager_lists_icons_and_runtimes() {
        let mut script = app("Hello", &[]);
        script.runtime = "py".into();
        script.dir = PathBuf::from("/cache/hello");
        script.icon = "icon.png".into();
        let labels = manager_labels(&[script, app("Doom", &[])]);
        assert_eq!(labels[0].status, "py");
        assert_eq!(labels[0].icon, Some(PathBuf::from("/cache/hello/icon.png")));
        assert_eq!((labels[1].status.as_str(), labels[1].icon.as_ref()), ("", None));
        assert!(labels.iter().all(|l| !l.folder));
    }

    #[test]
    fn the_info_page_says_where_and_what() {
        let mut doom = app("Doom", &["Games", "Old"]);
        assert_eq!(manager_location(&doom), "Apps/Games/Old");
        let rows = manager_info_rows(&doom);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Type", "Location", "", "Size", "App"]);
        assert_eq!(rows[0].value, "AppImage");
        doom.runtime = "py".into();
        assert_eq!(manager_info_rows(&doom)[0].value, "py script");
        doom.bundle = PathBuf::from(flipper_ui::app::SYSTEM).join("Doom.AppImage");
        assert_eq!(manager_location(&doom), "Part of the image");
    }
}

//! The app list and the App Manager's view models: their rows, where each is,
//! and what a key on them asks for. Starting an app and installing one are the
//! shell's.

use crate::screen::{Fetch, Outcome};
use flipper_data::catalogue::{Have, Listing, Unavailable};
use flipper_gfx::key::{FlipperKey, KeyEvent};
use flipper_gfx::theme::count::LIST_VISIBLE_ROWS;

/// One row of the app list.
///
/// Apps are grouped by the folders they sit in under `apps/`, so the list is a
/// browse rather than one long roll: a folder row is entered, an app row is started.
/// An app row carries its index into the full list, not into the visible rows, so a
/// question asked about it survives walking into another folder.
pub enum AppRow {
    Folder(String, usize),
    App(usize),
}

/// The rows for one folder: the folders inside it first, then its own apps.
pub fn app_rows(apps: &[flipper_data::app::AppEntry], path: &[String]) -> Vec<AppRow> {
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
pub struct AppLabel {
    pub label: String,
    /// The short word drawn right after the label, in the status tone: the runtime a
    /// script is run through. Empty for a bundle, which is run by nothing.
    pub tag: String,
    pub status: String,
    /// The app's own icon, a PNG kept beside its manifest or published with its
    /// catalogue entry, or a folder's. None for one without.
    pub icon: Option<std::path::PathBuf>,
    /// A folder, which without an icon of its own draws the list's folder icon.
    pub folder: bool,
}

pub fn app_labels(apps: &[flipper_data::app::AppEntry], rows: &[AppRow]) -> Vec<AppLabel> {
    rows.iter()
        .map(|row| match row {
            AppRow::Folder(name, count) => AppLabel {
                label: name.clone(),
                tag: String::new(),
                status: count.to_string(),
                // A folder's icon is a file in it, which whoever draws the row
                // looks for.
                icon: None,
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

/// Where the Apps list says you are: the folders walked into, and nothing at the top.
///
/// The same rule the menus follow. The main menu draws no trail because arriving
/// somewhere you chose from the only screen above it needs no explaining, and the
/// Apps list is that screen for its folders: empty at the top, a trail inside one.
pub fn app_trail(path: &[String]) -> String {
    path.iter().map(|folder| format!("> {folder}")).collect::<Vec<_>>().join(" ")
}

/// The manager's own name, which is also the trail over both of its screens.
pub const MANAGER_TITLE: &str = "App Manager";

/// The trail over the manager's info page, under Settings where the manager lives.
pub fn manager_info_trail(app: &flipper_data::app::AppEntry) -> String {
    format!("> {} > {MANAGER_TITLE} > {}", crate::menu::SETTINGS.title, app.name)
}

/// The manager's list: every installed app, flat, whatever folder it sits in, with
/// its icon and the runtime tag beside it as the Apps list shows them so the two
/// read alike.
pub fn manager_labels(apps: &[flipper_data::app::AppEntry]) -> Vec<AppLabel> {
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
/// `have` says, offer by offer, what the shell found on disk.
pub fn offer_labels(offers: &[Listing], have: &[Have]) -> Vec<AppLabel> {
    offers
        .iter()
        .enumerate()
        .map(|(at, offer)| {
            let what = match have.get(at) {
                Some(Have::Installed) => "installed".to_string(),
                Some(Have::Update(_)) => "update".to_string(),
                _ => human_size(offer.size),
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
pub fn offer_notice(say: &str) -> Vec<AppLabel> {
    vec![AppLabel {
        label: say.to_string(),
        tag: String::new(),
        status: String::new(),
        icon: None,
        folder: false,
    }]
}

/// Where an app is, as the info page says it: the user's folder it sits in, or the
/// fact that the image put it there, which is the fact that decides whether it can go.
pub fn manager_location(app: &flipper_data::app::AppEntry) -> String {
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
/// and the parts under it in the dim tone. Parts that are zero are not rows. `fp` is
/// what the shell measured on disk.
pub fn manager_info_rows(
    app: &flipper_data::app::AppEntry,
    fp: flipper_data::app::Footprint,
) -> Vec<crate::detail::DetailRow> {
    let pair = |label: &str, value: String, dim: bool| crate::detail::DetailRow {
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
    let mut rows = vec![pair("Type", kind, false)];
    if !app.version.is_empty() {
        rows.push(pair("Version", app.version.clone(), false));
    }
    rows.extend([
        pair("Location", manager_location(app), false),
        crate::detail::DetailRow {
            kind: 1,
            label: "".into(),
            value: "".into(),
            percent: 0,
            dim: false,
        },
        pair("Size", human_size(fp.total()), false),
        pair("App", human_size(fp.file), true),
    ]);
    if fp.data > 0 {
        rows.push(pair("Data", human_size(fp.data), true));
    }
    if fp.cache > 0 {
        rows.push(pair("Cache", human_size(fp.cache), true));
    }
    rows
}

/// A byte count in the few characters a row's right edge allows: whole units, one
/// decimal only below ten so "1.5 MB" survives and "40 MB" does not become "40.3".
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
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
#[derive(Default)]
pub enum Shop {
    /// Nobody has opened the tab yet.
    #[default]
    Closed,
    /// The index has been asked for.
    Opening,
    /// What is on offer.
    Open(Vec<flipper_data::catalogue::Listing>),
    /// Asked, and the answer was no. Why is on the notice row that replaced the
    /// list, so it is not held twice.
    Shut,
}

/// The Apps screen: what is in the folder, and where the list is.
#[derive(Default)]
pub struct AppList {
    /// The bundles in the user's Apps folder. Re-read whenever the Apps screen opens,
    /// so a file copied onto the device shows up without restarting this. Discovery
    /// is a directory listing and a stat per bundle, which is nothing next to opening
    /// a menu: a bundle is opened only the first time it is seen.
    pub apps: Vec<flipper_data::app::AppEntry>,
    pub selected: i32,
    /// The folder the app list is showing, empty at the top. Apps live in folders
    /// under apps/ and the list browses them, so this is where Back goes to.
    pub path: Vec<String>,
    /// First visible row of the app list. More apps than the viewport holds means
    /// the list scrolls and shows a bar, exactly as the menu does.
    pub scroll: i32,
    /// Draw the list again the next turn it is on screen, as the manager's `dirty`
    /// does, and true to start with because that body holds nothing until somebody
    /// walks into it.
    ///
    /// Its rows are only built on the way in, which was fine while the only way to
    /// reach it was to walk there. An app started from the browser has no list
    /// behind it, so closing one handed the screen back to an Apps list that had
    /// never been drawn, and it came back empty.
    pub dirty: bool,
}

/// The app manager: which tab, which row, and which app the info page is about.
/// `dirty` asks for its list to be drawn again on the next turn it is on screen,
/// which is how it comes back right after an app started from it has run: the list
/// body is shared with the Apps screen, and whatever was drawn into it in between is
/// not the manager's.
#[derive(Default)]
pub struct Manager {
    pub install: bool,
    pub selected: i32,
    pub scroll: i32,
    pub info: Option<usize>,
    pub dirty: bool,
    pub shop: Shop,
    /// The Install tab's rows, rebuilt when the catalogue arrives or an install
    /// finishes rather than on every draw: building them stats every file, and
    /// whether they can be chosen at all.
    pub offers: Vec<AppLabel>,
    pub pickable: bool,
}

impl Manager {
    /// The catalogue the Install tab asked for, or None when nobody answered. Its
    /// rows say nothing is installed until `relabel` is told what is.
    pub fn catalogue(&mut self, answer: Option<Result<Vec<Listing>, Unavailable>>) {
        match answer {
            Some(Ok(offers)) => {
                eprintln!("apps           catalogue: {} on offer", offers.len());
                self.offers = offer_labels(&offers, &[]);
                self.pickable = true;
                self.shop = Shop::Open(offers);
            }
            Some(Err(e)) => {
                eprintln!("apps           catalogue: {e:?}");
                self.offers = offer_notice(&e.short());
                self.pickable = false;
                self.shop = Shop::Shut;
            }
            None => {
                self.offers = offer_notice("the app catalogue did not answer");
                self.pickable = false;
                self.shop = Shop::Shut;
            }
        }
        self.dirty = true;
    }

    /// The Install tab's rows again, `have` being the shell's answer for each
    /// offer. Nothing to do while there is no catalogue.
    pub fn relabel(&mut self, have: &[Have]) {
        if let Shop::Open(offers) = &self.shop {
            self.offers = offer_labels(offers, have);
        }
    }
}

/// Keep `selected` inside a list of `count` rows and on screen.
fn clamp(selected: &mut i32, scroll: &mut i32, count: i32) {
    *selected = (*selected).min((count - 1).max(0));
    *scroll = (*scroll).clamp(
        (*selected - LIST_VISIBLE_ROWS + 1).max(0),
        (*selected).min((count - LIST_VISIBLE_ROWS).max(0)),
    );
}

/// What a row of the Apps list turned out to be.
#[derive(Debug, PartialEq, Eq)]
pub enum Picked {
    Folder,
    App(usize),
    Nothing,
}

/// What the Apps list shows.
pub struct AppListView {
    pub labels: Vec<AppLabel>,
    pub selected: i32,
    pub scroll: i32,
    pub path: Vec<String>,
}

impl AppList {
    /// The app list is a browse: folders are entered and apps are started.
    pub fn key(&mut self, event: KeyEvent) -> Vec<Outcome> {
        let count = app_rows(&self.apps, &self.path).len() as i32;
        let mut out = Vec::new();
        match event.key {
            FlipperKey::Down if count > 0 => {
                self.selected = (self.selected + 1).rem_euclid(count);
            }
            FlipperKey::Up if count > 0 => {
                self.selected = (self.selected - 1).rem_euclid(count);
            }
            // Flash the row first and act when the flash ends, which is what a
            // menu row does. Without it the only feedback was the screen
            // changing, so an app that opens a dialog instead looked like it had
            // ignored the key.
            FlipperKey::Ok | FlipperKey::Run if count > 0 => {
                out.push(Outcome::Flash(FlipperKey::Ok))
            }
            // Out of a folder first, and out of the list only from the top: Back
            // is one step up whatever it is standing in.
            FlipperKey::Back | FlipperKey::Escape => {
                if self.path.pop().is_some() {
                    self.selected = 0;
                    self.scroll = 0;
                } else {
                    out.push(Outcome::Back);
                }
            }
            _ => {}
        }
        self.dirty = true;
        out
    }

    /// The row under the cursor has flashed: a folder is walked into, and an app
    /// is the shell's to start, by its index in the full list.
    pub fn act(&mut self) -> Picked {
        match app_rows(&self.apps, &self.path).get(self.selected as usize) {
            Some(AppRow::Folder(name, _)) => {
                self.path.push(name.clone());
                self.selected = 0;
                self.scroll = 0;
                self.dirty = true;
                Picked::Folder
            }
            Some(AppRow::App(at)) => Picked::App(*at),
            None => Picked::Nothing,
        }
    }

    /// Opened from the menu: at the top, whatever folder was last looked in. The
    /// list is entered from the menu, and arriving deep inside it with no sign of
    /// where would read as a bug.
    pub fn open(&mut self, apps: Vec<flipper_data::app::AppEntry>) {
        self.apps = apps;
        self.path.clear();
        self.selected = 0;
        self.scroll = 0;
        self.dirty = true;
    }

    /// What the list shows, with the cursor kept on it.
    pub fn view(&mut self) -> AppListView {
        let rows = app_rows(&self.apps, &self.path);
        clamp(&mut self.selected, &mut self.scroll, rows.len() as i32);
        AppListView {
            labels: app_labels(&self.apps, &rows),
            selected: self.selected,
            scroll: self.scroll,
            path: self.path.clone(),
        }
    }
}

/// What the manager's list shows.
pub struct ManagerView {
    pub rows: Vec<AppLabel>,
    /// -1 on a notice, which is a row but not a choice.
    pub selected: i32,
    pub scroll: i32,
    pub buttons: [&'static str; 5],
    /// The trail over the list: Settings, the manager and the tab.
    pub path: Vec<String>,
}

impl Manager {
    /// How many rows can be chosen: a notice is a row but not a choice, so the
    /// Install tab counts only what is actually on offer.
    fn count(&self, apps: usize) -> i32 {
        match (self.install, self.pickable) {
            (true, true) => self.offers.len() as i32,
            (true, false) => 0,
            (false, _) => apps as i32,
        }
    }

    /// Opened from the menu, on the View tab at its top.
    pub fn open(&mut self) {
        self.install = false;
        self.selected = 0;
        self.scroll = 0;
        self.info = None;
        self.dirty = true;
    }

    /// Two tabs on the soft keys, a list to walk, and the D-pad's Back to leave.
    /// `apps` is how many are installed.
    pub fn key(&mut self, event: KeyEvent, apps: usize) -> Vec<Outcome> {
        let count = self.count(apps);
        let mut out = Vec::new();
        match event.key {
            FlipperKey::Down if count > 0 => self.selected = (self.selected + 1).rem_euclid(count),
            FlipperKey::Up if count > 0 => self.selected = (self.selected - 1).rem_euclid(count),
            // A tab acts at once and flashes its own key: nothing is being opened,
            // so there is no flash to wait out. Only from View: the Install tab has
            // no button on this slot.
            FlipperKey::Edit if !self.install => {
                self.install = true;
                self.selected = 0;
                self.scroll = 0;
                // Opening the tab is what asks the server, and opening it again
                // asks again: the catalogue is a file on a server and a copy of it
                // held from an earlier visit can name a download that has since
                // moved. A read already out is left alone rather than joined by
                // a second one.
                if !matches!(self.shop, Shop::Opening) {
                    self.shop = Shop::Opening;
                    self.offers = offer_notice("Looking for apps");
                    self.pickable = false;
                    out.push(Outcome::Fetch(Fetch::Catalogue));
                }
                out.push(Outcome::FlashTab(3));
            }
            // The last slot acts on the selected row, and the bar names what that
            // is: Install asks about fetching it, View opens what is known about
            // it. Either way it is what Ok does, reached by the key the button
            // sits over.
            FlipperKey::Run if count > 0 => out.push(Outcome::FlashSoft(FlipperKey::Run, 4)),
            FlipperKey::Ok if count > 0 => out.push(Outcome::Flash(FlipperKey::Ok)),
            // Back out of Install to the list it was reached from, and out of View
            // to the menu. Without the first step the Install tab would be
            // somewhere you can only leave by leaving the manager.
            FlipperKey::Back if self.install => {
                self.install = false;
                self.selected = 0;
                self.scroll = 0;
                out.push(Outcome::FlashTab(0));
            }
            FlipperKey::Back => out.push(Outcome::Back),
            _ => {}
        }
        self.dirty = true;
        out
    }

    /// The info page: Back leaves it, Edit starts the app and the run key asks to
    /// remove it, where the image did not put it there.
    pub fn info_key(&self, event: KeyEvent, removable: bool) -> Vec<Outcome> {
        match event.key {
            FlipperKey::Back | FlipperKey::Escape => {
                vec![Outcome::FlashSoft(FlipperKey::Escape, 0)]
            }
            // Starting the app is the info page's business now: the list screen's
            // slots are spoken for by the two tabs.
            FlipperKey::Edit => vec![Outcome::FlashSoft(FlipperKey::Edit, 3)],
            FlipperKey::Run if removable => vec![Outcome::FlashSoft(FlipperKey::Run, 4)],
            _ => Vec::new(),
        }
    }

    /// What the list shows, with the cursor kept on it.
    pub fn view(&mut self, apps: &[flipper_data::app::AppEntry]) -> ManagerView {
        let count = self.count(apps.len());
        clamp(&mut self.selected, &mut self.scroll, count);
        manager_view(apps, &self.offers, self.pickable, self.install, self.selected, self.scroll)
    }
}

/// The manager's list body: the Install tab with what the catalogue offers, or the
/// View tab with every app. `pickable` says whether the Install rows are apps or a
/// notice standing in for them: a notice occupies a row but is not a choice, and
/// drawing the selection frame around it would say it was one.
pub fn manager_view(
    apps: &[flipper_data::app::AppEntry],
    offers: &[AppLabel],
    pickable: bool,
    install: bool,
    selected: i32,
    scroll: i32,
) -> ManagerView {
    // The bar says what this list can do, which is not the same on both tabs.
    //
    // On View the right-hand pair are the two lists, Install being the one you are
    // not on. On Install there is nothing left to switch to, so the word changes
    // job: it moves to the last slot and becomes the action, the same one Ok does
    // on the selected row. Which list you are on is the trail's business, above. A
    // notice in place of the list, offline or still looking, has nothing to
    // install.
    let buttons = match (install, pickable) {
        (true, true) => ["", "", "", "", "Install"],
        (true, false) => ["", "", "", "", ""],
        (false, _) => ["", "", "", "Install", "View"],
    };
    let tab = if install { "Install" } else { "View" };
    ManagerView {
        rows: if install { offers.to_vec() } else { manager_labels(apps) },
        selected: if install && !pickable { -1 } else { selected },
        scroll,
        buttons,
        path: vec![crate::menu::SETTINGS.title.into(), MANAGER_TITLE.into(), tab.into()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_data::app::AppEntry;
    use std::path::PathBuf;

    fn app(name: &str, group: &[&str]) -> AppEntry {
        AppEntry {
            name: name.into(),
            key: format!("flipper-ui-test-{name}"),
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
    fn sizes_read_in_whole_units() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(900), "900 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(41_716_736), "40 MB");
        assert_eq!(human_size(1_400_000), "1.3 MB");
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
        let fp = flipper_data::app::Footprint { file: 300, data: 0, cache: 0 };
        let rows = manager_info_rows(&doom, fp);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Type", "Location", "", "Size", "App"]);
        assert_eq!(rows[0].value, "AppImage");
        doom.runtime = "py".into();
        assert_eq!(manager_info_rows(&doom, fp)[0].value, "py script");
        doom.version = "1.0.0".into();
        let rows = manager_info_rows(&doom, fp);
        assert_eq!((rows[1].label.as_str(), rows[1].value.as_str()), ("Version", "1.0.0"));
        doom.bundle = PathBuf::from(flipper_data::app::SYSTEM).join("Doom.AppImage");
        assert_eq!(manager_location(&doom), "Part of the image");
    }

    fn press(key: FlipperKey) -> KeyEvent {
        KeyEvent { key, down: true }
    }

    fn list() -> AppList {
        let mut list = AppList::default();
        list.open(vec![app("Hello", &[]), app("Doom", &["Games"]), app("Chess", &["Games"])]);
        list
    }

    #[test]
    fn a_folder_is_walked_into_and_back_out_of() {
        let mut list = list();
        assert_eq!(list.key(press(FlipperKey::Ok)), vec![Outcome::Flash(FlipperKey::Ok)]);
        assert_eq!(list.act(), Picked::Folder);
        assert_eq!(list.view().path, ["Games"]);
        list.key(press(FlipperKey::Down));
        assert_eq!(list.act(), Picked::App(2));
        assert!(list.key(press(FlipperKey::Back)).is_empty());
        assert!(list.view().path.is_empty());
        assert_eq!(list.key(press(FlipperKey::Back)), vec![Outcome::Back]);
    }

    #[test]
    fn the_install_tab_flashes_its_key_and_back_returns_to_view() {
        let mut mgr = Manager::default();
        mgr.open();
        assert_eq!(
            mgr.key(press(FlipperKey::Edit), 3),
            vec![Outcome::Fetch(Fetch::Catalogue), Outcome::FlashTab(3)]
        );
        assert!(mgr.install && matches!(mgr.shop, Shop::Opening));
        let apps = [app("Hello", &[])];
        let view = mgr.view(&apps);
        assert_eq!((view.selected, view.buttons[4]), (-1, ""));
        assert_eq!(view.rows[0].label, "Looking for apps");
        assert!(mgr.key(press(FlipperKey::Ok), 3).is_empty());
        assert_eq!(mgr.key(press(FlipperKey::Back), 3), vec![Outcome::FlashTab(0)]);
        assert_eq!(mgr.view(&apps).buttons[3..], ["Install", "View"]);
        assert_eq!(mgr.key(press(FlipperKey::Back), 3), vec![Outcome::Back]);
    }

    #[test]
    fn the_catalogue_is_asked_for_once_and_its_answer_fills_the_tab() {
        let mut mgr = Manager::default();
        mgr.open();
        mgr.key(press(FlipperKey::Edit), 3);
        mgr.key(press(FlipperKey::Back), 3);
        // Back on the tab while the read is out: no second one.
        assert_eq!(mgr.key(press(FlipperKey::Edit), 3), vec![Outcome::FlashTab(3)]);
        let offer = Listing { name: "Doom".into(), ..Listing::default() };
        mgr.catalogue(Some(Ok(vec![offer])));
        assert!(matches!(&mgr.shop, Shop::Open(o) if o.len() == 1) && mgr.pickable);
        assert_eq!(mgr.offers[0].label, "Doom");
        assert_ne!(mgr.offers[0].status, "installed");
        mgr.relabel(&[Have::Installed]);
        assert_eq!(mgr.offers[0].status, "installed");
        mgr.relabel(&[Have::Update("1.0.0".into())]);
        assert_eq!(mgr.offers[0].status, "update");
        mgr.catalogue(None);
        assert!(matches!(mgr.shop, Shop::Shut) && !mgr.pickable);
    }

    #[test]
    fn only_an_app_the_image_did_not_ship_is_removable() {
        let mgr = Manager::default();
        assert!(mgr.info_key(press(FlipperKey::Run), false).is_empty());
        assert_eq!(
            mgr.info_key(press(FlipperKey::Run), true),
            vec![Outcome::FlashSoft(FlipperKey::Run, 4)]
        );
    }
}

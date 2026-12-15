//! The app list and the App Manager on the panel: their lists bound to the
//! window with their icons, and starting and installing apps. What the lists
//! hold and do with a key is `flipper_vmodel::apps`.

#[cfg(all(feature = "device", feature = "wayland"))]
use crate::dialog::KbFor;
#[cfg(feature = "device")]
use crate::dialog::{dialog_wrap, wrap_log, Dialog, DialogAct};
#[cfg(all(feature = "device", feature = "wayland"))]
use crate::hosted::{start_hosted, take_args};
#[cfg(feature = "device")]
use crate::menu;
#[cfg(feature = "device")]
use crate::panel::{Key, Opened, Turn, EMPTY_BUTTONS};
#[cfg(feature = "device")]
use crate::switcher::{front_card, open_screen, stash_front};
#[cfg(feature = "device")]
use flipper_sys::job::Job;
#[cfg(feature = "device")]
use flipper_sys::job::Poll;
#[cfg(feature = "device")]
use flipper_ui::theme::timing;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
pub use flipper_vmodel::apps::*;
#[cfg(feature = "device")]
use std::time::Duration;
#[cfg(feature = "device")]
use std::time::Instant;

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

/// The manager's list body, as `manager_view` lays it out, for a frame with no
/// loop behind it.
pub(crate) fn apply_manager(
    screen: &flipper_ui::ui::Root,
    apps: &[flipper_host::AppEntry],
    offers: &[AppLabel],
    pickable: bool,
    install: bool,
    selected: i32,
    scroll: i32,
) {
    show_manager(screen, &manager_view(apps, offers, pickable, install, selected, scroll));
}

/// Put the manager's list on the shared list body.
pub(crate) fn show_manager(screen: &flipper_ui::ui::Root, view: &ManagerView) {
    let buttons: Vec<String> = view.buttons.iter().map(|s| s.to_string()).collect();
    apply_app_list(screen, &view.rows, view.selected, &buttons, view.scroll, &view.path);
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
            // A folder's icon is a file in the folder, found where it is drawn.
            let folder = row.folder.then(|| flipper_host::app::folder_icon(path, &row.label));
            let (picture, frames) = folder
                .flatten()
                .as_deref()
                .or(row.icon.as_deref())
                .and_then(icon_cached)
                .unwrap_or((Default::default(), 1));
            let icon = row.folder || picture.size().width > 0;
            let label = flipper_vmodel::layout::menu_label(
                &row.label,
                &row.tag,
                &row.status,
                icon,
                scrolls,
            );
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

/// What an install sends back as it runs. One thread takes the whole queue, so a
/// script and the runtime it needs are one operation that either finishes or does
/// not, rather than two a person has to sequence.
#[cfg(feature = "device")]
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
#[cfg(feature = "device")]
pub(crate) struct Installing {
    /// The name on the dialog, which is the file being fetched right now.
    pub(crate) name: String,
    /// Which of how many, so a two-file install says so.
    pub(crate) at: usize,
    pub(crate) of: usize,
    pub(crate) so_far: u64,
    pub(crate) total: u64,
    pub(crate) job: Job<Step>,
}

/// The App Manager's read of the catalogue.
#[cfg(feature = "device")]
pub(crate) type CatalogueJob =
    Job<Result<Vec<flipper_host::catalogue::Listing>, flipper_host::catalogue::Unavailable>>;

/// Installing an app's dependencies.
///
/// Three stages, each off the render loop because dpkg-query, apt and pip all
/// block for a long time: a check when the app is opened, a dialog asking the
/// user, then the install itself with its output on a log screen.
#[cfg(feature = "device")]
pub(crate) enum Deps {
    /// A check is running for the app at this index.
    Checking(i32, Job<flipper_host::app::Missing>),
    /// The dialog is up, waiting for an answer.
    Asking(i32, flipper_host::app::Missing),
    /// Installing, with output arriving and a result at the end.
    Installing(i32, Job<DepStep>),
    /// Finished, with the log left on screen.
    Done(i32, Result<(), String>),
}

/// What a dependency install sends back: its output a line at a time, then how
/// it ended.
#[cfg(feature = "device")]
pub(crate) enum DepStep {
    Line(String),
    Done(Result<(), String>),
}

/// The dependency flow of the app being opened, and the log of its install.
#[cfg(feature = "device")]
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
    pub(crate) missing: Option<flipper_host::app::Missing>,
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// Start the install for one app, from the answer already given. Both the dialog's
    /// Install and the log's Retry come through here, so a retry cannot drift from a
    /// first attempt.
    pub(crate) fn start_install(&mut self, idx: i32, m: flipper_host::app::Missing) {
        if !self.effects.allow(format!("install what app {idx} needs")) {
            return;
        }
        let mine = m.clone();
        let job = Job::stream("dep-install", move |tell| {
            let r = flipper_host::app::install(&m, |line| {
                tell.send(DepStep::Line(line));
            });
            tell.send(DepStep::Done(r));
        });
        self.deps_view.log.clear();
        self.deps_view.offset = 0;
        self.deps_view.follow = true;
        self.deps_view.detached = false;
        self.deps_view.missing = Some(mine);
        self.deps_view.stage = Some(Deps::Installing(idx, job));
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
            flipper_host::app::launcher_for(&self.app_list.apps, entry)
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
            let for_check = entry.clone();
            let job = Job::once("dep-check", move || flipper_host::app::missing(&for_check));
            let front =
                front_card(self.pending_front(), open_screen(self.router.at(), &self.menu.stack));
            stash_front(&mut self.deck.recents, front, &self.frame);
            // In the stack from the moment it is started, not from the moment it
            // succeeds: an app waiting on an install is something the user set
            // going, and its card is how they get back to the question.
            self.deck.recents.open(&entry.name, flipper_vmodel::switcher::Kind::App);
            // Where Back from the app, or from its install, comes back to: the
            // step it was started from, which in the manager is the info page.
            self.router.launching_from(match self.router.at() {
                from @ (Screen::Manager | Screen::ManagerInfo) => from,
                _ => Screen::Apps,
            });
            self.deps_view.stage = Some(Deps::Checking(at, job));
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
            self.router.show(&self.screen, Screen::Apps);
            self.router.launching_from(Screen::Apps);
            self.deck.recents.open(&name, flipper_vmodel::switcher::Kind::App);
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
            &app_labels(&self.app_list.apps, &rows),
            self.app_list.selected,
            &EMPTY_BUTTONS,
            self.app_list.scroll,
            &self.app_list.path,
        );
        self.router.show(&self.screen, Screen::Apps);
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
        let out = self.mgr.key(event, self.app_list.apps.len());
        self.run_all(out);
        if self.router.at() == Screen::Manager {
            self.bind_manager();
        }
        Key::Taken
    }

    /// The manager's list on the window.
    pub(crate) fn bind_manager(&mut self) {
        let view = self.mgr.view(&self.app_list.apps);
        show_manager(&self.screen, &view);
    }

    /// The Apps list on the window.
    pub(crate) fn bind_app_list(&mut self) {
        let view = self.app_list.view();
        apply_app_list(
            &self.screen,
            &view.labels,
            view.selected,
            &EMPTY_BUTTONS,
            view.scroll,
            &view.path,
        );
    }

    /// The manager's info page.
    pub(crate) fn manager_info_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let removable =
            self.mgr.info.and_then(|i| self.app_list.apps.get(i)).is_some_and(|a| !a.shipped());
        let out = self.mgr.info_key(event, removable);
        self.run_all(out);
        Key::Taken
    }

    /// The app list, which is a browse: folders are entered and apps are
    /// started.
    pub(crate) fn app_list_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let out = self.app_list.key(event);
        self.run_all(out);
        self.bind_app_list();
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
                        self.router.back_from_app(&self.screen);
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
                                self.router.back_from_app(&self.screen);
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
                        self.router.back_from_app(&self.screen);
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
                                    self.router.app_from(),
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
                                            .open(&entry.name, flipper_vmodel::switcher::Kind::App);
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
        let at = match self.app_list.act() {
            // A folder is walked into rather than started.
            Picked::Folder => {
                self.bind_app_list();
                return Turn::Next;
            }
            Picked::App(at) => at as i32,
            Picked::Nothing => -1,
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
        // Check what it needs before starting it. An app whose packages are
        // missing would otherwise die on import with its traceback in the
        // journal and nothing on screen.
        let _ = self.begin_app(at);
        Turn::Carry
    }

    /// Ok or Run on the Install tab, once it has flashed: what installing would take.
    pub(crate) fn shop_act(&mut self) {
        // The Install tab: what it costs and what it drags along, asked
        // before a byte is fetched rather than reported afterwards.
        use flipper_host::catalogue::{have, needs, Have, Needs};
        use flipper_vmodel::apps::human_size;
        let offers = match &self.mgr.shop {
            Shop::Open(offers) => offers.as_slice(),
            _ => &[],
        };
        if let Some(offer) = offers.get(self.mgr.selected as usize) {
            let here = have(offer, &self.app_roots, &self.app_list.apps);
            self.modal.dialog = Some(if let Have::Update(old) = here {
                let to = if old.is_empty() {
                    offer.version.clone()
                } else {
                    format!("{old} to {}", offer.version)
                };
                Dialog {
                    lines: vec![offer.name.clone(), to, human_size(offer.size)],
                    left: "Back",
                    right: "Update",
                    act: DialogAct::Install(self.mgr.selected as usize),
                }
            } else if here == Have::Installed {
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
            let rows = manager_info_rows(app, flipper_host::app::footprint(app));
            self.screen.set_detail_rows(crate::detail::detail_rows(&rows));
            self.screen.set_detail_offset(0);
            self.screen.set_detail_at_start(false);
            self.screen.set_detail_at_end(false);
            let remove = if app.shipped() { "" } else { "Uninstall" };
            self.screen.set_detail_buttons(menu::labels(&["", "", "", "Run", remove]));
            self.screen.set_breadcrumb(manager_info_trail(app).as_str().into());
            self.router.show(&self.screen, Screen::ManagerInfo);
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
                self.bind_manager();
                self.router.show(&self.screen, Screen::Manager);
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
            Some(Deps::Checking(idx, job)) => match job.poll() {
                Poll::Ready(m) if m.is_empty() => {
                    // Nothing missing: start it, no questions.
                    if let Some(entry) = self.app_list.apps.get(idx as usize) {
                        {
                            let _ = entry;
                            // Back comes back to where begin_app! said it was started.
                            if matches!(
                                self.router.app_from(),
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
                                        .open(&entry.name, flipper_vmodel::switcher::Kind::App);
                                    return Turn::Next;
                                }
                            }
                            return Turn::Next;
                        }
                    }
                }
                Poll::Ready(m) => {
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
                Poll::Pending => {
                    self.deps_view.stage = Some(Deps::Checking(idx, job));
                }
                Poll::Lost => {}
            },
            Some(Deps::Installing(idx, job)) => {
                let ended = loop {
                    match job.poll() {
                        Poll::Ready(DepStep::Line(line)) => {
                            self.deps_view.log.extend(wrap_log(&line))
                        }
                        Poll::Ready(DepStep::Done(result)) => break Some(result),
                        Poll::Pending => break None,
                        Poll::Lost => break Some(Err("install thread died".into())),
                    }
                };
                match ended {
                    Some(result) => {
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
                    None => self.deps_view.stage = Some(Deps::Installing(idx, job)),
                }
            }
            other => self.deps_view.stage = other,
        }
        Turn::Carry
    }

    /// The catalogue, once the thread that asked for it has an answer.
    pub(crate) fn shop_tick(&mut self) {
        let Some(job) = &self.catalogue else { return };
        let answer = match job.poll() {
            Poll::Ready(answer) => Some(answer),
            Poll::Pending => return,
            Poll::Lost => None,
        };
        self.catalogue = None;
        self.mgr.catalogue(answer);
        self.relabel_offers();
    }

    /// The Install tab told again what is on disk, after the catalogue arrives or
    /// anything is installed or removed.
    pub(crate) fn relabel_offers(&mut self) {
        if let Shop::Open(offers) = &self.mgr.shop {
            let have =
                flipper_host::catalogue::have_all(offers, &self.app_roots, &self.app_list.apps);
            self.mgr.relabel(&have);
        }
    }

    /// An install under way, shown in the dialog it was confirmed in.
    pub(crate) fn install_tick(&mut self) {
        if let Some(inst) = &mut self.installing {
            use flipper_vmodel::apps::human_size;
            let mut ended = None;
            loop {
                match inst.job.poll() {
                    Poll::Ready(Step::Begin(name, at, of)) => {
                        inst.name = name;
                        inst.at = at;
                        inst.of = of;
                        inst.so_far = 0;
                    }
                    Poll::Ready(Step::Fetching(so_far, total)) => {
                        inst.so_far = so_far;
                        inst.total = total;
                    }
                    Poll::Ready(Step::Failed(e)) => {
                        ended = Some(Err(e));
                        break;
                    }
                    Poll::Ready(Step::Done) => {
                        ended = Some(Ok(()));
                        break;
                    }
                    Poll::Pending => break,
                    Poll::Lost => {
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
                    self.installing = None;
                    // Whatever happened, something may now be on disk that was not
                    // before: a queue can fail on its second file with its first one
                    // installed, so the lists are rebuilt either way.
                    self.app_list.apps = flipper_host::bundle::discover_all(&self.app_roots);
                    self.app_list.dirty = true;
                    self.relabel_offers();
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
    pub(crate) fn ipc_tick(
        &mut self,
        ipc: &mut Option<flipper_host::ipc::Listener>,
    ) -> Option<bool> {
        #[cfg_attr(not(feature = "wayland"), allow(unused_mut))]
        let mut asked_leave: Option<bool> = None;
        while let Some(req) = ipc.as_mut().and_then(|l| l.poll()) {
            let path = match req.request.clone() {
                flipper_host::ipc::Request::Ping => {
                    req.ok("flipctl");
                    continue;
                }
                flipper_host::ipc::Request::Open(path) => path,
                flipper_host::ipc::Request::Keyboard { title, text, secret, pid } => {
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
                            self.keyboard.input = Some(if secret {
                                flipper_vmodel::keyboard::TextInput::secret(&title, &text)
                            } else {
                                flipper_vmodel::keyboard::TextInput::new(&title, &text)
                            });
                            self.keyboard.purpose =
                                KbFor::App { name: app.name.clone(), asked: req };
                            self.keyboard.dirty = true;
                            self.press.cancel();
                            self.router.open_app_keyboard(&self.screen);
                            self.window.request_redraw();
                        } else {
                            req.refused("only the app in front can ask, one at a time");
                        }
                    }
                    #[cfg(not(feature = "wayland"))]
                    {
                        let _ = (title, text, secret, pid);
                        req.refused("no app is in front");
                    }
                    continue;
                }
                flipper_host::ipc::Request::Leave { pid, home } => {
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
                flipper_host::ipc::Request::ScreenRecord { pid } => {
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
                                .and_then(|s| flipper_host::screen_rec::Tap::new(s, name.clone()))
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
            self.app_list.apps = flipper_host::bundle::discover_all(&self.app_roots);
            self.app_list.dirty = true;
            let at = match self.app_list.apps.iter().position(|a| a.bundle == path) {
                Some(at) => at,
                None => match flipper_host::bundle::read(&path, &[]) {
                    Ok(entry) => {
                        self.app_list.apps.push(entry);
                        self.app_list.apps.len() - 1
                    }
                    Err(flipper_host::app::Skip::NotOurs) => {
                        req.err("not a flipctl app");
                        continue;
                    }
                    Err(flipper_host::app::Skip::NotAppImage) => {
                        req.err("not an AppImage");
                        continue;
                    }
                    Err(flipper_host::app::Skip::Unreadable(_)) => {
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
        if self.app_list.dirty && self.router.at() == Screen::Apps {
            self.app_list.dirty = false;
            self.bind_app_list();
        }
    }

    /// The manager's list, drawn again once it is the screen and something changed.
    pub(crate) fn manager_tick(&mut self) {
        if self.mgr.dirty && self.router.at() == Screen::Manager {
            self.mgr.dirty = false;
            self.bind_manager();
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
            self.router.show(&self.screen, Screen::AppLog);
        }
    }
}

//! The Wi-Fi screen's state machine, and the mapping onto Slint's own structs.
//!
//! The rows and every measurement they need live in `flipper_ui::wifi`, where a
//! test can build them without a window. What is here is what only this binary
//! has: the pollers a page owns while it is open, which modal is over it, the
//! nmcli write that is out, and the four `From` impls that hand the rows over.

#[cfg(feature = "device")]
use crate::dialog::{Dialog, DialogAct, KbFor};
#[cfg(feature = "device")]
use crate::dialog::{DIALOG_MAX_LINES, DIALOG_TEXT_W, KB_WARNING_W};
#[cfg(feature = "device")]
use crate::panel::Key;
#[cfg(feature = "device")]
use crate::screens::apply_wifi;
#[cfg(feature = "device")]
use flipper_ui::theme::timing;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
pub use flipper_ui::wifi::{
    detail_layout, detail_rows, ensure_visible, fit_password, keep_row_visible, next_selectable,
    one_line, page_rows, passphrase_warning, reason, saved_content_h, saved_layout, saved_match,
    saved_names, saved_rows, selectable, visible_layout, visible_rows, whole, Act, DetailAct,
    DetailView, Layout, SAVED_TAB, VISIBLE_TAB,
};
use flipper_ui::wifi::{DetailRow, Details, NetRow, Row, Saved};
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
#[cfg(feature = "device")]
use std::time::{Duration, Instant};

/// The page's pollers, running only while the page is open.
///
/// Dropping this is the prototype's `exit()`: both threads stop, and with them
/// every `nmcli` this screen was costing.
pub struct Live {
    pub scan: flipper_ui::wifi::ScanSource,
    pub saved: flipper_ui::watch::Watch<Option<Vec<Saved>>>,
}

impl Live {
    pub fn open() -> Self {
        Self { scan: flipper_ui::wifi::ScanSource::spawn(), saved: flipper_ui::wifi::saved_watch() }
    }

    /// Whether either poller has something new. Both are asked, so neither
    /// keeps a change back until the other moves.
    pub fn take_dirty(&self) -> bool {
        let scan = self.scan.take_dirty();
        let saved = self.saved.take_dirty();
        scan || saved
    }
}

/// One of the two list modals: where the cursor is and what is scrolled away.
#[derive(Default)]
pub struct List {
    pub selected: i32,
    /// Rows for the visible list, pixels for the saved one. The visible list
    /// sizes its frame to a whole number of rows and so can index by them; the
    /// saved list cannot.
    pub scroll: i32,
}

/// The settings modal for one profile.
pub struct Detail {
    /// The connection's name, which is what every nmcli call takes.
    pub name: String,
    /// The tab's label, which is the SSID where the two differ.
    pub title: String,
    pub selected: i32,
    /// Pixels scrolled off the top.
    pub scroll: i32,
    pub details: Option<Details>,
    /// The read, while it is out.
    pub rx: Option<std::sync::mpsc::Receiver<Details>>,
    /// Whether this profile is the live connection, which is what puts
    /// Disconnect at the top of it.
    pub active: bool,
    /// OK is being held on the passphrase row.
    pub reveal: bool,
}

impl Detail {
    /// Open it, and start the read.
    pub fn open(name: &str, title: &str, active: bool) -> Self {
        Self {
            name: name.to_string(),
            title: title.to_string(),
            selected: 0,
            scroll: 0,
            details: None,
            rx: Some(read_details(name)),
            active,
            reveal: false,
        }
    }

    pub fn loading(&self) -> bool {
        self.details.is_none()
    }

    /// Flip Auto Join, and tell NetworkManager.
    ///
    /// Optimistic, like the radio toggles: the row flips on the frame the key
    /// was pressed on and the command runs detached, because
    /// `nmcli connection modify` takes long enough that waiting for it would
    /// show as a stuck row. wifi.js only flips its own copy and leaves the
    /// write for later, so this is the row doing what it says.
    /// `write` false flips the row and leaves the profile alone, as in a test.
    pub fn set_autoconnect(&mut self, write: bool) {
        let Some(details) = self.details.as_mut() else {
            return;
        };
        details.autoconnect = !details.autoconnect;
        if write {
            flipper_ui::wifi::set_autoconnect(&self.name, details.autoconnect);
        }
    }

    /// The rows as they stand, for both the key handler and the frame.
    pub fn view(&self) -> DetailView {
        detail_rows(self.details.as_ref(), self.loading(), self.active, self.reveal)
    }
}

pub enum Modal {
    None,
    Visible(List),
    Saved(List),
    Details(Detail),
}

/// A write that is out, and what its failure means.
///
/// nmcli takes long enough over all of these that the render loop cannot wait
/// on any of them: a join is ten to twenty-five seconds on a slow AP.
pub enum Op {
    /// Joining a network whose profile already exists. A failure means the
    /// saved passphrase is no longer the right one, so it asks for a new one.
    JoinSaved(String),
    /// Joining an open network. There is no passphrase to ask for, so a
    /// failure is only worth saying.
    JoinOpen,
    /// Joining with a passphrase that was just typed. A failure goes back to
    /// the keyboard with the reason on it.
    JoinKeyed(String),
    /// Leaving or deleting. Either way the modal closes when it lands.
    Profile,
}

/// Read one profile's settings off the render loop.
pub fn read_details(name: &str) -> std::sync::mpsc::Receiver<Details> {
    let (tx, rx) = std::sync::mpsc::channel();
    let name = name.to_string();
    std::thread::Builder::new()
        .name("wifi-details".into())
        .spawn(move || {
            let _ = tx.send(flipper_ui::wifi::details(&name));
        })
        .ok();
    rx
}

/// Run one nmcli write off the render loop.
pub fn spawn_op(
    work: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> std::sync::mpsc::Receiver<Result<(), String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("wifi-op".into())
        .spawn(move || {
            let _ = tx.send(work());
        })
        .ok();
    rx
}

/// The page's rows, as Slint's own struct.
pub fn row_model(rows: &[Row]) -> slint::ModelRc<flipper_ui::ui::WifiRow> {
    slint::ModelRc::new(slint::VecModel::from(
        rows.iter()
            .map(|r| flipper_ui::ui::WifiRow {
                kind: r.kind,
                y: r.y as f32,
                text: r.text.as_str().into(),
                value: r.value.as_str().into(),
                text_x: r.text_x as f32,
                chevron: r.chevron,
            })
            .collect::<Vec<_>>(),
    ))
}

/// A list modal's rows.
pub fn net_model(rows: &[NetRow]) -> slint::ModelRc<flipper_ui::ui::WifiNetRow> {
    slint::ModelRc::new(slint::VecModel::from(
        rows.iter()
            .map(|r| flipper_ui::ui::WifiNetRow {
                text: r.text.as_str().into(),
                security: r.security.as_str().into(),
                quality: r.quality,
                divider: r.divider,
            })
            .collect::<Vec<_>>(),
    ))
}

/// The settings modal's rows.
pub fn detail_model(rows: &[DetailRow]) -> slint::ModelRc<flipper_ui::ui::WifiDetailRow> {
    slint::ModelRc::new(slint::VecModel::from(
        rows.iter()
            .map(|r| flipper_ui::ui::WifiDetailRow {
                kind: r.kind,
                y: r.y as f32,
                h: r.h as f32,
                label: r.label.as_str().into(),
                value: r.value.as_str().into(),
                selectable: r.selectable,
                in_card: r.in_card,
                toggle: r.toggle,
                dim: r.dim,
                nudge: r.nudge,
            })
            .collect::<Vec<_>>(),
    ))
}

/// The Wi-Fi page: where the cursor is, what is polling for it, and whichever
/// modal is over it. The pollers live in `live` so that leaving the page drops
/// them, which is what the prototype's exit() does.
pub(crate) struct Page {
    pub(crate) selected: i32,
    pub(crate) live: Option<Live>,
    pub(crate) modal: Modal,
    pub(crate) dirty: bool,
    /// The nmcli write that is out, and what its failure means.
    pub(crate) op: Option<(Op, std::sync::mpsc::Receiver<Result<(), String>>)>,
    /// A pill at the foot of the open modal, and when it goes.
    pub(crate) toast: Option<(String, std::time::Instant)>,
    pub(crate) spin: i32,
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// The Wi-Fi page owns its keys, and a modal over it owns them first:
    /// the prototype's handleInput hands everything to the modal and returns
    /// before the page sees any of it.
    ///
    /// Opening a modal is immediate rather than flashed. These rows have no
    /// pressed state to show -- the page draws no fill under them -- so there
    /// would be nothing for a deferral to make visible. A modal's own rows do
    /// invert, and those go through the flash.
    pub(crate) fn wifi_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let page = page_rows(&self.net_now);
        let dir = match event.key {
            FlipperKey::Down => 1,
            FlipperKey::Up => -1,
            _ => 0,
        };
        let leaving = matches!(event.key, FlipperKey::Escape | FlipperKey::Back);
        // Assigned after the match rather than inside it: the arms hold a
        // borrow of the modal they would be replacing.
        let mut next: Option<Modal> = None;
        match &mut self.wifi_page.modal {
            Modal::None => {
                let act = page.get(self.wifi_page.selected as usize).map(|r| r.act);
                let radio = act == Some(Act::Radio);
                match event.key {
                    FlipperKey::Down | FlipperKey::Up => {
                        let reachable: Vec<bool> =
                            page.iter().map(|r| r.act != Act::Divider).collect();
                        let at = next_selectable(&reachable, self.wifi_page.selected, dir);
                        if at >= 0 {
                            self.wifi_page.selected = at;
                        }
                        self.wifi_page.dirty = true;
                    }
                    // Left, right and ok all flip the radio: wifi.js wires
                    // onToggle to all three. Only the chevron flashes -
                    // nothing is opening, so the selector must not fill.
                    FlipperKey::Left | FlipperKey::Right if radio => {
                        self.net.set_wifi_enabled(!self.net_now.wifi_enabled);
                        self.nav.arrow = Some((
                            if event.key == FlipperKey::Left { 1 } else { 2 },
                            Instant::now() + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                        ));
                        self.wifi_page.dirty = true;
                    }
                    FlipperKey::Ok | FlipperKey::Run if radio => {
                        self.net.set_wifi_enabled(!self.net_now.wifi_enabled);
                        self.wifi_page.dirty = true;
                    }
                    FlipperKey::Ok | FlipperKey::Run => {
                        next = match act {
                            Some(Act::Connected) => Some(Modal::Details(Detail::open(
                                &self.net_now.ssid,
                                &self.net_now.ssid,
                                true,
                            ))),
                            Some(Act::Visible) => Some(Modal::Visible(List::default())),
                            Some(Act::Saved) => Some(Modal::Saved(List::default())),
                            // wifi.js has no flow behind the hidden-network
                            // row either. Say so, as the menu does for its
                            // unported rows: a row that swallows the key
                            // looks like a bug.
                            Some(Act::Hidden) => {
                                let row = &page[self.wifi_page.selected as usize];
                                self.modal.dialog = Some(Dialog {
                                    lines: vec![row.text.clone().into(), "Not implemented".into()],
                                    left: "",
                                    right: "",
                                    // The Wi-Fi row's icon.
                                    act: DialogAct::Notice(12),
                                });
                                None
                            }
                            _ => None,
                        };
                        self.wifi_page.dirty = true;
                    }
                    _ if leaving => {
                        // Leaving gives up what the page was waiting on as
                        // well as what it was polling. The command itself
                        // carries on -- nmcli is not ours to stop -- but a
                        // result nobody is looking at must not sit here
                        // blocking the next one.
                        self.wifi_page.live = None;
                        self.wifi_page.op = None;
                        self.wifi_page.toast = None;
                        self.menu_again();
                    }
                    _ => {}
                }
            }
            Modal::Visible(list) => {
                let scan = self.wifi_page.live.as_ref().map(|l| l.scan.get()).unwrap_or_default();
                let count = scan.networks.len() as i32;
                let layout = visible_layout(scan.ready, count);
                match event.key {
                    FlipperKey::Down | FlipperKey::Up if count > 0 => {
                        list.selected = (list.selected + dir).rem_euclid(count);
                        list.scroll =
                            keep_row_visible(list.selected, list.scroll, layout.visible, count);
                        self.wifi_page.dirty = true;
                    }
                    // One join at a time: a spinner is already up because
                    // nmcli is busy with the last one.
                    FlipperKey::Ok | FlipperKey::Run
                        if count > 0 && self.wifi_page.op.is_none() =>
                    {
                        self.press.row(FlipperKey::Ok, Instant::now() + self.flash);
                        self.wifi_page.dirty = true;
                    }
                    _ if leaving => {
                        next = Some(Modal::None);
                        self.wifi_page.toast = None;
                        self.wifi_page.dirty = true;
                    }
                    _ => {}
                }
            }
            Modal::Saved(list) => {
                let saved = self.wifi_page.live.as_ref().and_then(|l| l.saved.get());
                let names = saved_names(saved.as_deref().unwrap_or(&[]));
                let count = names.len() as i32;
                let layout = saved_layout(&names);
                match event.key {
                    FlipperKey::Down | FlipperKey::Up if count > 0 => {
                        list.selected = (list.selected + dir).rem_euclid(count);
                        list.scroll = ensure_visible(
                            list.selected * flipper_ui::theme::metric::WIFI_ROW_PITCH,
                            flipper_ui::theme::metric::WIFI_ROW_H,
                            layout.inner_h,
                            saved_content_h(count),
                            list.scroll,
                        );
                        self.wifi_page.dirty = true;
                    }
                    FlipperKey::Ok | FlipperKey::Run if count > 0 => {
                        self.press.row(FlipperKey::Ok, Instant::now() + self.flash);
                        self.wifi_page.dirty = true;
                    }
                    _ if leaving => {
                        next = Some(Modal::None);
                        self.wifi_page.dirty = true;
                    }
                    _ => {}
                }
            }
            Modal::Details(d) => {
                let view = d.view();
                let layout = detail_layout(view.content_h);
                let act =
                    view.rows.get(d.selected as usize).map(|r| r.act).unwrap_or(DetailAct::None);
                match event.key {
                    FlipperKey::Down | FlipperKey::Up => {
                        let reachable = selectable(&view.rows);
                        let at = next_selectable(&reachable, d.selected, dir);
                        if at >= 0 {
                            d.selected = at;
                            let row = &view.rows[at as usize];
                            d.scroll = ensure_visible(
                                row.y as i32,
                                row.h as i32,
                                layout.inner_h,
                                view.content_h,
                                d.scroll,
                            );
                        }
                        self.wifi_page.dirty = true;
                    }
                    FlipperKey::Left | FlipperKey::Right if act == DetailAct::AutoJoin => {
                        d.set_autoconnect(self.effects.allow(format!("wifi autojoin {}", d.name)));
                        self.wifi_page.dirty = true;
                    }
                    FlipperKey::Ok | FlipperKey::Run => match act {
                        // Held, not pressed: the reveal lasts as long as the
                        // key is down, and since there is nothing for a
                        // press to do the row does not flash either.
                        DetailAct::Password => {
                            d.reveal = true;
                            self.wifi_page.dirty = true;
                        }
                        DetailAct::None => {}
                        _ if self.wifi_page.op.is_none() => {
                            self.press.row(FlipperKey::Ok, Instant::now() + self.flash);
                            self.wifi_page.dirty = true;
                        }
                        _ => {}
                    },
                    _ if leaving => {
                        next = Some(Modal::None);
                        self.wifi_page.dirty = true;
                    }
                    _ => {}
                }
            }
        }
        if let Some(modal) = next {
            self.wifi_page.modal = modal;
        }
        Key::Taken
    }

    /// A modal's row has shown its press; now do what it says. Every one
    /// of these hands the work to a thread: nmcli takes ten to
    /// twenty-five seconds over a join on a slow AP.
    pub(crate) fn wifi_act(&mut self) {
        let toast_for = Duration::from_millis(timing::TOAST_MS as u64);
        let mut next: Option<Modal> = None;
        match &mut self.wifi_page.modal {
            Modal::Visible(list) => {
                let scan = self.wifi_page.live.as_ref().map(|l| l.scan.get()).unwrap_or_default();
                let saved =
                    self.wifi_page.live.as_ref().and_then(|l| l.saved.get()).unwrap_or_default();
                if let Some(picked) = scan.networks.get(list.selected as usize) {
                    let ssid = picked.ssid.clone();
                    let known = saved_match(&saved, &ssid);
                    if self.net_now.wifi_connected && self.net_now.ssid == ssid {
                        // Nothing to do, said out loud: without this the
                        // press looks like it was swallowed.
                        self.wifi_page.toast =
                            Some(("Already connected".into(), Instant::now() + toast_for));
                    } else if let Some(profile) = known {
                        // A profile for it already exists, so nmcli has
                        // the passphrase and there is nothing to ask.
                        let name = profile.clone();
                        if self.effects.allow(format!("wifi join {name}")) {
                            self.wifi_page.op = Some((
                                Op::JoinSaved(ssid),
                                spawn_op(move || flipper_ui::wifi::connect(&name, "")),
                            ));
                        }
                    } else if picked.security.is_empty() {
                        // An open network has no passphrase to collect.
                        let name = ssid.clone();
                        if self.effects.allow(format!("wifi join {name}")) {
                            self.wifi_page.op = Some((
                                Op::JoinOpen,
                                spawn_op(move || flipper_ui::wifi::connect(&name, "")),
                            ));
                        }
                    } else {
                        self.keyboard.input = Some(flipper_ui::keyboard::TextInput::new(
                            &format!("Password for {ssid}"),
                            "",
                        ));
                        self.keyboard.purpose = KbFor::Passphrase { ssid, error: String::new() };
                        self.keyboard.dirty = true;
                        self.screen.set_screen(Screen::TextInput);
                    }
                }
                self.wifi_page.dirty = true;
            }
            // A saved profile opens its settings, and the list it was
            // picked from closes rather than staying behind it: back
            // from the settings is back to the page, which is what
            // wifi.js does here.
            Modal::Saved(list) => {
                let saved =
                    self.wifi_page.live.as_ref().and_then(|l| l.saved.get()).unwrap_or_default();
                if let Some(profile) = saved.get(list.selected as usize) {
                    let title = if profile.ssid.is_empty() { &profile.name } else { &profile.ssid };
                    let active = self.net_now.wifi_connected && self.net_now.ssid == profile.name;
                    next = Some(Modal::Details(Detail::open(&profile.name, title, active)));
                }
                self.wifi_page.dirty = true;
            }
            Modal::Details(d) => {
                let view = d.view();
                let name = d.name.clone();
                match view.rows.get(d.selected as usize).map(|r| r.act) {
                    Some(DetailAct::Disconnect) => {
                        if self.effects.allow(format!("wifi disconnect {name}")) {
                            self.wifi_page.op = Some((
                                Op::Profile,
                                spawn_op(move || flipper_ui::wifi::disconnect(&name)),
                            ));
                        }
                    }
                    Some(DetailAct::Forget) => {
                        if self.effects.allow(format!("wifi forget {name}")) {
                            self.wifi_page.op = Some((
                                Op::Profile,
                                spawn_op(move || flipper_ui::wifi::forget(&name)),
                            ));
                        }
                    }
                    // A toggle flips on ok as well as on left and right,
                    // matching the onToggle branch there.
                    Some(DetailAct::AutoJoin) => {
                        d.set_autoconnect(self.effects.allow(format!("wifi autojoin {name}")))
                    }
                    // The address editor behind a card is not written
                    // yet, there or here.
                    Some(DetailAct::Card) => {
                        let ipv6 = view.rows[..d.selected as usize]
                            .iter()
                            .any(|r| r.act == DetailAct::Card);
                        self.modal.dialog = Some(Dialog {
                            lines: vec![
                                if ipv6 { "IPv6" } else { "IPv4" }.into(),
                                "Not implemented".into(),
                            ],
                            left: "",
                            right: "",
                            // The Wi-Fi row's icon.
                            act: DialogAct::Notice(12),
                        });
                    }
                    _ => {}
                }
                self.wifi_page.dirty = true;
            }
            Modal::None => {}
        }
        if let Some(modal) = next {
            self.wifi_page.modal = modal;
        }
    }

    /// The Wi-Fi page, while it is the screen: what landed since the last frame,
    /// and then the frame.
    pub(crate) fn wifi_tick(&mut self, started: Instant) {
        if self.screen.get_screen() == Screen::Wifi {
            // A profile's settings arrived.
            if let Modal::Details(d) = &mut self.wifi_page.modal {
                if let Some(rx) = d.rx.as_ref() {
                    match rx.try_recv() {
                        Ok(details) => {
                            d.details = Some(details);
                            d.rx = None;
                            self.wifi_page.dirty = true;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                        Err(_) => d.rx = None,
                    }
                }
            }

            // A write landed. What its failure means depends on what was asked
            // for, which is why the op is remembered alongside the receiver.
            if let Some((op, rx)) = self.wifi_page.op.take() {
                let toast_for = Duration::from_millis(timing::TOAST_MS as u64);
                match rx.try_recv() {
                    // Joined, left or deleted. Either way the modal was about a
                    // state that has just changed, so it closes and the page behind
                    // it reports the new one; its own poller picks the rest up.
                    Ok(Ok(())) => {
                        self.wifi_page.modal = Modal::None;
                        self.wifi_page.dirty = true;
                    }
                    Ok(Err(e)) => {
                        eprintln!("wifi           {e}");
                        match &op {
                            // The saved passphrase is not the right one any more,
                            // or the one just typed was wrong. Either way the
                            // keyboard comes back with nmcli's own reason on it.
                            Op::JoinSaved(ssid) | Op::JoinKeyed(ssid) => {
                                self.keyboard.input = Some(flipper_ui::keyboard::TextInput::new(
                                    &format!("Password for {ssid}"),
                                    "",
                                ));
                                self.keyboard.purpose =
                                    KbFor::Passphrase { ssid: ssid.clone(), error: reason(&e) };
                                // More than the keyboard's two lines can hold is
                                // read in full first, over it.
                                let whole = whole(&e);
                                if flipper_ui::font::wrap(&whole, KB_WARNING_W, usize::MAX).len()
                                    > 2
                                {
                                    self.modal.dialog = Some(Dialog {
                                        lines: flipper_ui::font::wrap(
                                            &whole,
                                            DIALOG_TEXT_W,
                                            DIALOG_MAX_LINES,
                                        ),
                                        left: "Back",
                                        right: "",
                                        act: DialogAct::None,
                                    });
                                }
                                self.keyboard.dirty = true;
                                self.screen.set_screen(Screen::TextInput);
                            }
                            // An open network has no passphrase to ask for, so
                            // there is nowhere to go but back to the list.
                            Op::JoinOpen => {
                                self.wifi_page.toast =
                                    Some(("Connection failed".into(), Instant::now() + toast_for));
                            }
                            Op::Profile => {
                                self.wifi_page.toast = Some((
                                    one_line(
                                        &e,
                                        flipper_ui::theme::metric::WIFI_MODAL_W
                                            - 2 * flipper_ui::theme::metric::WIFI_TOAST_PAD,
                                    ),
                                    Instant::now() + toast_for,
                                ));
                            }
                        }
                        self.wifi_page.dirty = true;
                    }
                    // Still out: put it back and look again next frame.
                    Err(std::sync::mpsc::TryRecvError::Empty) => self.wifi_page.op = Some((op, rx)),
                    Err(_) => {}
                }
            }

            if self.wifi_page.toast.as_ref().is_some_and(|(_, until)| Instant::now() >= *until) {
                self.wifi_page.toast = None;
                self.wifi_page.dirty = true;
            }

            // The spinner turns while a modal is waiting on something. The loop
            // repaints only when something moved, so the frame index is what says
            // it did.
            let waiting = self.wifi_page.op.is_some()
                || match &self.wifi_page.modal {
                    Modal::Visible(_) => {
                        !self.wifi_page.live.as_ref().is_some_and(|l| l.scan.get().ready)
                    }
                    Modal::Details(d) => d.loading(),
                    _ => false,
                };
            if waiting {
                let frame = (started.elapsed().as_millis() / timing::SPIN_FRAME_MS.max(1) as u128)
                    as i32
                    % flipper_ui::theme::metric::SPIN_FRAMES;
                if frame != self.wifi_page.spin {
                    self.wifi_page.spin = frame;
                    self.wifi_page.dirty = true;
                }
            }

            if self.wifi_page.live.as_ref().is_some_and(|l| l.take_dirty()) || self.wifi_page.dirty
            {
                self.wifi_page.dirty = false;
                // The rows can shrink underneath the cursor: turning the radio off
                // leaves the toggle and nothing else.
                let page = page_rows(&self.net_now);
                self.wifi_page.selected =
                    self.wifi_page.selected.clamp(0, (page.len() as i32 - 1).max(0));
                apply_wifi(
                    &self.screen,
                    &self.net_now,
                    self.wifi_page.selected,
                    &self.wifi_page.modal,
                    self.wifi_page.live.as_ref(),
                    self.wifi_page.spin,
                    self.wifi_page.toast.as_ref().map(|(t, _)| t.as_str()).unwrap_or(""),
                    self.wifi_page.op.is_some(),
                    if self.press.row_pressed() {
                        match &self.wifi_page.modal {
                            Modal::Visible(list) | Modal::Saved(list) => list.selected,
                            Modal::Details(d) => d.selected,
                            Modal::None => -1,
                        }
                    } else {
                        -1
                    },
                );
            }
        }
    }
}

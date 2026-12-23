//! The Wi-Fi page's view model: where the cursor is, what was last read for it,
//! whichever modal is over it and the nmcli write that is out.
//!
//! It reads nothing itself. The shell polls the scan and the saved profiles while
//! the page is open and hands them to `feed`, reads a profile's settings when the
//! page asks with `Fetch::WifiDetails` and hands them to `details`, and runs each
//! write the page asks for and hands its result to `wrote`.
//!
//! The rows and every measurement they need are in `wifi`. What is here is the
//! state machine over them: keys in, `Outcome`s and a `WifiView` out. Nothing here
//! draws or knows what draws it.

use std::time::{Duration, Instant};

use crate::screen::{Effect, Fetch, Outcome};
use crate::wifi::{
    detail_layout, detail_rows, ensure_visible, fit_password, keep_row_visible, next_selectable,
    one_line, page_rows, reason, saved_content_h, saved_layout, saved_names, saved_rows,
    selectable, visible_layout, visible_rows, whole, Act, DetailAct, DetailRow, DetailView,
    Details, Layout, NetRow, Row, Saved, Scan, SAVED_TAB, VISIBLE_TAB,
};
use flipper_data::net::Net;
use flipper_data::wifi::saved_match;
use flipper_gfx::key::{FlipperKey, KeyEvent};
use flipper_gfx::theme::{metric, timing};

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
    /// Whether this profile is the live connection, which is what puts
    /// Disconnect at the top of it.
    pub active: bool,
    /// OK is being held on the passphrase row.
    pub reveal: bool,
}

impl Detail {
    /// Open it, with nothing read yet: whoever opens it asks for the read.
    pub fn open(name: &str, title: &str, active: bool) -> Self {
        Self {
            name: name.to_string(),
            title: title.to_string(),
            selected: 0,
            scroll: 0,
            details: None,
            active,
            reveal: false,
        }
    }

    pub fn loading(&self) -> bool {
        self.details.is_none()
    }

    /// Flip Auto Join: the row flips on the frame the key was pressed on, and the
    /// write is asked for, because `nmcli connection modify` takes long enough
    /// that waiting for it would show as a stuck row. wifi.js only flips its own
    /// copy and leaves the write for later, so this is the row doing what it says.
    fn flip_autoconnect(&mut self) -> Option<Outcome> {
        let details = self.details.as_mut()?;
        details.autoconnect = !details.autoconnect;
        Some(Outcome::Do(Effect::WifiAutojoin { name: self.name.clone(), on: details.autoconnect }))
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
    Details(Box<Detail>),
}

/// A write that is out, and what its failure means.
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// An nmcli write the page waits on: a join is ten to twenty-five seconds on a slow
/// AP, so each runs on a thread and its answer comes back to `tick`.
#[derive(Debug, PartialEq, Eq)]
pub enum Write {
    /// Join `name`, a profile or an SSID, with `password` if it needs one.
    Join {
        name: String,
        password: String,
        op: Op,
    },
    Disconnect(String),
    Forget(String),
}

/// The Wi-Fi page.
pub struct Page {
    pub selected: i32,
    open: bool,
    /// The scan list and the saved profiles as last read; the profiles are None
    /// until their first read lands.
    scan: Scan,
    saved: Option<Vec<Saved>>,
    pub modal: Modal,
    dirty: bool,
    /// What the nmcli write that is out means if it fails.
    op: Option<Op>,
    /// A pill at the foot of the open modal, and when it goes.
    toast: Option<(String, Instant)>,
    spin: i32,
    /// The network the keyboard is collecting a passphrase for, and the AP's last
    /// refusal, which stands under the field until a key is typed.
    asking: Option<(String, String)>,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            selected: 0,
            open: false,
            scan: Scan::default(),
            saved: None,
            modal: Modal::None,
            dirty: false,
            op: None,
            toast: None,
            spin: 0,
            asking: None,
        }
    }
}

const TOAST: Duration = Duration::from_millis(timing::TOAST_MS as u64);

impl Page {
    /// Open the page, with nothing read yet.
    pub fn open(&mut self) {
        self.open = true;
        self.scan = Scan::default();
        self.saved = None;
        self.selected = 0;
        self.modal = Modal::None;
        self.toast = None;
        self.dirty = true;
    }

    /// Leave it. Leaving gives up what the page was waiting on as well as what it
    /// was polling. The command itself carries on -- nmcli is not ours to stop --
    /// but a result nobody is looking at must not sit here blocking the next one.
    pub fn close(&mut self) {
        self.open = false;
        self.op = None;
        self.toast = None;
        self.modal = Modal::None;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The scan list and the saved profiles as last read.
    pub fn feed(&mut self, scan: Scan, saved: Option<Vec<Saved>>) {
        self.scan = scan;
        self.saved = saved;
        self.dirty = true;
    }

    /// One profile's settings arrived, for the settings modal if it is still the
    /// one open.
    pub fn details(&mut self, name: &str, details: Details) {
        if let Modal::Details(d) = &mut self.modal {
            if d.name == name {
                d.details = Some(details);
                self.dirty = true;
            }
        }
    }

    /// Draw it again on the next frame, as when it comes back from the keyboard.
    pub fn redraw(&mut self) {
        self.dirty = true;
    }

    /// Whether anything changed that the frame has not shown.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// The page owns its keys, and a modal over it owns them first: the
    /// prototype's handleInput hands everything to the modal and returns before
    /// the page sees any of it.
    ///
    /// Opening a modal is immediate rather than flashed. These rows have no
    /// pressed state to show -- the page draws no fill under them -- so there
    /// would be nothing for a deferral to make visible. A modal's own rows do
    /// invert, and those go through the flash.
    pub fn key(&mut self, event: KeyEvent, net: &Net) -> Vec<Outcome> {
        let mut out = Vec::new();
        let page = page_rows(net);
        let dir = match event.key {
            FlipperKey::Down => 1,
            FlipperKey::Up => -1,
            _ => 0,
        };
        let leaving = matches!(event.key, FlipperKey::Escape | FlipperKey::Back);
        // Assigned after the match rather than inside it: the arms hold a
        // borrow of the modal they would be replacing.
        let mut next: Option<Modal> = None;
        let busy = self.op.is_some();
        match &mut self.modal {
            Modal::None => {
                let act = page.get(self.selected as usize).map(|r| r.act);
                let radio = act == Some(Act::Radio);
                match event.key {
                    FlipperKey::Down | FlipperKey::Up => {
                        let reachable: Vec<bool> =
                            page.iter().map(|r| r.act != Act::Divider).collect();
                        let at = next_selectable(&reachable, self.selected, dir);
                        if at >= 0 {
                            self.selected = at;
                        }
                        self.dirty = true;
                    }
                    // Left, right and ok all flip the radio: wifi.js wires
                    // onToggle to all three. Only the chevron flashes -
                    // nothing is opening, so the selector must not fill.
                    FlipperKey::Left | FlipperKey::Right if radio => {
                        out.push(Outcome::Do(Effect::WifiRadio(!net.wifi_enabled)));
                        out.push(Outcome::Chevron(if event.key == FlipperKey::Left {
                            1
                        } else {
                            2
                        }));
                        self.dirty = true;
                    }
                    FlipperKey::Ok | FlipperKey::Run if radio => {
                        out.push(Outcome::Do(Effect::WifiRadio(!net.wifi_enabled)));
                        self.dirty = true;
                    }
                    FlipperKey::Ok | FlipperKey::Run => {
                        next = match act {
                            Some(Act::Connected) => {
                                out.push(Outcome::Fetch(Fetch::WifiDetails(net.ssid.clone())));
                                Some(Modal::Details(Box::new(Detail::open(
                                    &net.ssid, &net.ssid, true,
                                ))))
                            }
                            Some(Act::Visible) => Some(Modal::Visible(List::default())),
                            Some(Act::Saved) => Some(Modal::Saved(List::default())),
                            // wifi.js has no flow behind the hidden-network
                            // row either. Say so, as the menu does for its
                            // unported rows: a row that swallows the key
                            // looks like a bug.
                            Some(Act::Hidden) => {
                                let row = &page[self.selected as usize];
                                out.push(Outcome::Notice {
                                    lines: vec![row.text.clone(), "Not implemented".into()],
                                    // The Wi-Fi row's icon.
                                    icon: 12,
                                });
                                None
                            }
                            _ => None,
                        };
                        self.dirty = true;
                    }
                    _ if leaving => {
                        self.close();
                        out.push(Outcome::Back);
                    }
                    _ => {}
                }
            }
            Modal::Visible(list) => {
                let scan = &self.scan;
                let count = scan.networks.len() as i32;
                let layout = visible_layout(scan.ready, count);
                match event.key {
                    FlipperKey::Down | FlipperKey::Up if count > 0 => {
                        list.selected = (list.selected + dir).rem_euclid(count);
                        list.scroll =
                            keep_row_visible(list.selected, list.scroll, layout.visible, count);
                        self.dirty = true;
                    }
                    // One join at a time: a spinner is already up because
                    // nmcli is busy with the last one.
                    FlipperKey::Ok | FlipperKey::Run if count > 0 && !busy => {
                        out.push(Outcome::Flash(FlipperKey::Ok));
                        self.dirty = true;
                    }
                    _ if leaving => {
                        next = Some(Modal::None);
                        self.toast = None;
                        self.dirty = true;
                    }
                    _ => {}
                }
            }
            Modal::Saved(list) => {
                let saved = self.saved.as_deref();
                let names = saved_names(saved.unwrap_or(&[]));
                let count = names.len() as i32;
                let layout = saved_layout(&names);
                match event.key {
                    FlipperKey::Down | FlipperKey::Up if count > 0 => {
                        list.selected = (list.selected + dir).rem_euclid(count);
                        list.scroll = ensure_visible(
                            list.selected * metric::WIFI_ROW_PITCH,
                            metric::WIFI_ROW_H,
                            layout.inner_h,
                            saved_content_h(count),
                            list.scroll,
                        );
                        self.dirty = true;
                    }
                    FlipperKey::Ok | FlipperKey::Run if count > 0 => {
                        out.push(Outcome::Flash(FlipperKey::Ok));
                        self.dirty = true;
                    }
                    _ if leaving => {
                        next = Some(Modal::None);
                        self.dirty = true;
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
                                row.y,
                                row.h,
                                layout.inner_h,
                                view.content_h,
                                d.scroll,
                            );
                        }
                        self.dirty = true;
                    }
                    FlipperKey::Left | FlipperKey::Right if act == DetailAct::AutoJoin => {
                        out.extend(d.flip_autoconnect());
                        self.dirty = true;
                    }
                    FlipperKey::Ok | FlipperKey::Run => match act {
                        // Held, not pressed: the reveal lasts as long as the
                        // key is down, and since there is nothing for a
                        // press to do the row does not flash either.
                        DetailAct::Password => {
                            d.reveal = true;
                            self.dirty = true;
                        }
                        DetailAct::None => {}
                        _ if !busy => {
                            out.push(Outcome::Flash(FlipperKey::Ok));
                            self.dirty = true;
                        }
                        _ => {}
                    },
                    _ if leaving => {
                        next = Some(Modal::None);
                        self.dirty = true;
                    }
                    _ => {}
                }
            }
        }
        if let Some(modal) = next {
            self.modal = modal;
        }
        out
    }

    /// OK came up. The passphrase is shown for as long as OK is down and no
    /// longer: it is on screen in plain text, and a key that had to be pressed
    /// twice to hide it again would be a way to leave it there.
    pub fn ok_released(&mut self) {
        if let Modal::Details(d) = &mut self.modal {
            if d.reveal {
                d.reveal = false;
                self.dirty = true;
            }
        }
    }

    /// A modal's row has shown its press; now do what it says.
    pub fn act(&mut self, net: &Net) -> Vec<Outcome> {
        let mut out = Vec::new();
        let mut next: Option<Modal> = None;
        match &mut self.modal {
            Modal::Visible(list) => {
                let scan = &self.scan;
                let saved = self.saved.clone().unwrap_or_default();
                if let Some(picked) = scan.networks.get(list.selected as usize) {
                    let ssid = picked.ssid.clone();
                    if net.wifi_connected && net.ssid == ssid {
                        // Nothing to do, said out loud: without this the
                        // press looks like it was swallowed.
                        self.toast = Some(("Already connected".into(), Instant::now() + TOAST));
                    } else if let Some(profile) = saved_match(&saved, &ssid) {
                        // A profile for it already exists, so nmcli has
                        // the passphrase and there is nothing to ask.
                        out.push(Outcome::Do(Effect::Wifi(Write::Join {
                            name: profile,
                            password: String::new(),
                            op: Op::JoinSaved(ssid),
                        })));
                    } else if picked.security.is_empty() {
                        // An open network has no passphrase to collect.
                        out.push(Outcome::Do(Effect::Wifi(Write::Join {
                            name: ssid,
                            password: String::new(),
                            op: Op::JoinOpen,
                        })));
                    } else {
                        out.push(self.ask(ssid, None));
                    }
                }
                self.dirty = true;
            }
            // A saved profile opens its settings, and the list it was
            // picked from closes rather than staying behind it: back
            // from the settings is back to the page, which is what
            // wifi.js does here.
            Modal::Saved(list) => {
                let saved = self.saved.clone().unwrap_or_default();
                if let Some(profile) = saved.get(list.selected as usize) {
                    let title = if profile.ssid.is_empty() { &profile.name } else { &profile.ssid };
                    let active = net.wifi_connected && net.ssid == profile.name;
                    out.push(Outcome::Fetch(Fetch::WifiDetails(profile.name.clone())));
                    next =
                        Some(Modal::Details(Box::new(Detail::open(&profile.name, title, active))));
                }
                self.dirty = true;
            }
            Modal::Details(d) => {
                let view = d.view();
                let name = d.name.clone();
                match view.rows.get(d.selected as usize).map(|r| r.act) {
                    Some(DetailAct::Disconnect) => {
                        out.push(Outcome::Do(Effect::Wifi(Write::Disconnect(name))))
                    }
                    Some(DetailAct::Forget) => {
                        out.push(Outcome::Do(Effect::Wifi(Write::Forget(name))))
                    }
                    // A toggle flips on ok as well as on left and right,
                    // matching the onToggle branch there.
                    Some(DetailAct::AutoJoin) => out.extend(d.flip_autoconnect()),
                    // The address editor behind a card is not written
                    // yet, there or here.
                    Some(DetailAct::Card) => {
                        let ipv6 = view.rows[..d.selected as usize]
                            .iter()
                            .any(|r| r.act == DetailAct::Card);
                        out.push(Outcome::Notice {
                            lines: vec![
                                if ipv6 { "IPv6" } else { "IPv4" }.into(),
                                "Not implemented".into(),
                            ],
                            // The Wi-Fi row's icon.
                            icon: 12,
                        });
                    }
                    _ => {}
                }
                self.dirty = true;
            }
            Modal::None => {}
        }
        if let Some(modal) = next {
            self.modal = modal;
        }
        out
    }

    /// Ask the keyboard for a network's passphrase, with nmcli's refusal if this is
    /// a second try.
    fn ask(&mut self, ssid: String, refused: Option<&str>) -> Outcome {
        self.asking = Some((ssid.clone(), refused.map(reason).unwrap_or_default()));
        Outcome::Passphrase { ssid, whole: refused.map(whole).unwrap_or_default() }
    }

    /// The keyboard came back: join with the passphrase, or nothing for a cancel.
    pub fn typed(&mut self, password: Option<String>) -> Option<Outcome> {
        self.dirty = true;
        let (ssid, _) = self.asking.take()?;
        password.map(|password| {
            Outcome::Do(Effect::Wifi(Write::Join {
                name: ssid.clone(),
                password,
                op: Op::JoinKeyed(ssid),
            }))
        })
    }

    /// A write the shell has allowed is out. What its failure would mean is
    /// kept until `wrote` brings the result.
    pub fn run(&mut self, write: &Write) {
        self.op = Some(match write {
            Write::Join { op, .. } => op.clone(),
            Write::Disconnect(_) | Write::Forget(_) => Op::Profile,
        });
        self.dirty = true;
    }

    /// The write that was out is lost without an answer: its thread is gone.
    pub fn write_lost(&mut self) {
        self.op = None;
        self.dirty = true;
    }

    /// The write that was out landed. What its failure means depends on what was
    /// asked for, which is why the op was kept.
    pub fn wrote(&mut self, result: Result<(), String>) -> Vec<Outcome> {
        let mut out = Vec::new();
        let Some(op) = self.op.take() else { return out };
        match result {
            // Joined, left or deleted. Either way the modal was about a state
            // that has just changed, so it closes and the page behind it reports
            // the new one; the next read picks the rest up.
            Ok(()) => self.modal = Modal::None,
            Err(e) => {
                eprintln!("wifi           {e}");
                match &op {
                    // The saved passphrase is not the right one any more, or the
                    // one just typed was wrong. Either way the keyboard comes
                    // back with nmcli's own reason on it.
                    Op::JoinSaved(ssid) | Op::JoinKeyed(ssid) => {
                        out.push(self.ask(ssid.clone(), Some(&e)));
                    }
                    // An open network has no passphrase to ask for, so there is
                    // nowhere to go but back to the list.
                    Op::JoinOpen => {
                        self.toast = Some(("Connection failed".into(), Instant::now() + TOAST));
                    }
                    Op::Profile => {
                        self.toast = Some((
                            one_line(&e, metric::WIFI_MODAL_W - 2 * metric::WIFI_TOAST_PAD),
                            Instant::now() + TOAST,
                        ));
                    }
                }
            }
        }
        self.dirty = true;
        out
    }

    /// The radios moved. The settings modal puts Disconnect at the top only for
    /// the live connection, and which one that is may be what just changed.
    pub fn net_changed(&mut self, net: &Net) {
        if let Modal::Details(d) = &mut self.modal {
            d.active = net.wifi_connected && net.ssid == d.name;
        }
        self.dirty = true;
    }

    /// The toast's time, the spinner at `spin`, and the cursor kept on a row.
    pub fn tick(&mut self, net: &Net, spin: i32) -> Vec<Outcome> {
        let out = Vec::new();
        if self.toast.as_ref().is_some_and(|(_, until)| Instant::now() >= *until) {
            self.toast = None;
            self.dirty = true;
        }

        // The spinner turns while a modal is waiting on something. The loop
        // repaints only when something moved, so the frame index is what says
        // it did.
        let waiting = self.op.is_some()
            || match &self.modal {
                Modal::Visible(_) => !self.scan.ready,
                Modal::Details(d) => d.loading(),
                _ => false,
            };
        if waiting && spin != self.spin {
            self.spin = spin;
            self.dirty = true;
        }

        // The rows can shrink underneath the cursor: turning the radio off
        // leaves the toggle and nothing else.
        let rows = page_rows(net).len() as i32;
        self.selected = self.selected.clamp(0, (rows - 1).max(0));
        out
    }

    /// The page as it stands, with the selected modal row showing its press when
    /// `pressed`.
    pub fn view(&self, net: &Net, pressed: bool) -> WifiView {
        let rows = page_rows(net);
        let mut view = WifiView {
            selected: self.selected.clamp(0, (rows.len() as i32 - 1).max(0)),
            rows,
            spin: self.spin,
            toast: self.toast.as_ref().map_or(String::new(), |(t, _)| t.clone()),
            busy: self.op.is_some(),
            pressed: match &self.modal {
                _ if !pressed => -1,
                Modal::Visible(list) | Modal::Saved(list) => list.selected,
                Modal::Details(d) => d.selected,
                Modal::None => -1,
            },
            modal: None,
        };
        view.modal = match &self.modal {
            Modal::None => None,
            Modal::Visible(list) => {
                let scan = &self.scan;
                let count = scan.networks.len() as i32;
                let layout = visible_layout(scan.ready, count);
                let needs_scroll = count > layout.visible;
                // The last row of the viewport, which is the one that gets no rule
                // under it.
                let last = list.scroll + layout.visible - 1;
                Some(ModalView {
                    rows: ModalRows::Nets(visible_rows(
                        &scan.networks,
                        layout.row_w(needs_scroll),
                        last,
                    )),
                    tab: VISIBLE_TAB.into(),
                    signal: true,
                    chevron: false,
                    // Waiting for the sweep, which is not the same as its having
                    // come back with nothing: the spinner says one and the
                    // placeholder the other.
                    loading: !scan.ready,
                    placeholder: if scan.ready && count == 0 {
                        "No networks".into()
                    } else {
                        String::new()
                    },
                    placeholder_centred: scan.ready && count == 0,
                    selected: list.selected.clamp(0, (count - 1).max(0)),
                    offset: list.scroll * metric::WIFI_ROW_PITCH,
                    // This list is the one that can index by rows, since its frame
                    // is sized to a whole number of them.
                    bar: (count, layout.visible, list.scroll),
                    layout,
                })
            }
            Modal::Saved(list) => {
                let saved = self.saved.as_deref();
                let names = saved_names(saved.unwrap_or_default());
                let count = names.len() as i32;
                let layout = saved_layout(&names);
                let content = saved_content_h(count);
                let needs_scroll = content > layout.inner_h;
                Some(ModalView {
                    rows: ModalRows::Nets(saved_rows(&names, layout.row_w(needs_scroll))),
                    tab: SAVED_TAB.into(),
                    signal: false,
                    chevron: true,
                    loading: false,
                    placeholder: match &saved {
                        // Nobody has looked yet, which reads differently from
                        // having looked and found none.
                        None => "Loading..".into(),
                        Some(_) if count == 0 => "No saved networks".into(),
                        Some(_) => String::new(),
                    },
                    placeholder_centred: false,
                    selected: list.selected.clamp(0, (count - 1).max(0)),
                    offset: list.scroll,
                    bar: (content, layout.inner_h, list.scroll),
                    layout,
                })
            }
            Modal::Details(d) => {
                let mut rows = d.view();
                let layout = detail_layout(rows.content_h);
                let needs_scroll = rows.content_h > layout.inner_h;
                fit_password(&mut rows.rows, layout.row_w(needs_scroll));
                Some(ModalView {
                    rows: ModalRows::Details(rows.rows),
                    tab: d.title.clone(),
                    signal: false,
                    chevron: false,
                    loading: false,
                    placeholder: String::new(),
                    placeholder_centred: false,
                    selected: d.selected,
                    offset: d.scroll,
                    bar: (rows.content_h, layout.inner_h, d.scroll),
                    layout,
                })
            }
        };
        view
    }
}

/// What the page shows.
#[derive(Debug)]
pub struct WifiView {
    pub rows: Vec<Row>,
    pub selected: i32,
    /// The spinner's frame.
    pub spin: i32,
    pub toast: String,
    /// A write is out.
    pub busy: bool,
    /// The modal row showing its press, or -1.
    pub pressed: i32,
    pub modal: Option<ModalView>,
}

/// The modal over the page.
#[derive(Debug)]
pub struct ModalView {
    pub rows: ModalRows,
    pub tab: String,
    /// The visible list's signal column.
    pub signal: bool,
    /// The saved list's chevrons, since only it drills in.
    pub chevron: bool,
    pub loading: bool,
    pub placeholder: String,
    pub placeholder_centred: bool,
    pub selected: i32,
    /// Pixels scrolled off the top.
    pub offset: i32,
    /// The scrollbar: total, visible and offset, in the list's own units.
    pub bar: (i32, i32, i32),
    pub layout: Layout,
}

#[derive(Debug)]
pub enum ModalRows {
    /// A list of networks, visible or saved.
    Nets(Vec<NetRow>),
    /// One profile's settings.
    Details(Vec<DetailRow>),
}

/// A passphrase of a length WPA takes is sent even under the AP's last refusal, which
/// typing clears: only the AP can say it is wrong.
impl crate::keyboard::Asking for Page {
    fn warning(&self, text: &str) -> String {
        match &self.asking {
            Some((_, error)) if !error.is_empty() => error.clone(),
            _ => crate::wifi::passphrase_warning(text).into(),
        }
    }

    fn saveable(&self, text: &str) -> bool {
        crate::wifi::passphrase_warning(text).is_empty()
    }

    fn edited(&mut self) -> bool {
        match self.asking.as_mut() {
            Some((_, error)) if !error.is_empty() => {
                error.clear();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wifi::{Network, Scan};

    fn press(key: FlipperKey) -> KeyEvent {
        KeyEvent { key, down: true }
    }

    fn network(ssid: &str, security: &str) -> Network {
        Network { ssid: ssid.into(), signal: 70, security: security.into() }
    }

    fn saved(name: &str) -> Saved {
        Saved { name: name.into(), ssid: name.into(), ..Default::default() }
    }

    fn open(networks: Vec<Network>, profiles: Vec<Saved>) -> Page {
        let mut page = Page::default();
        page.open();
        page.feed(Scan { ready: true, networks }, Some(profiles));
        page
    }

    fn on() -> Net {
        Net { wifi_enabled: true, ..Default::default() }
    }

    /// Opens the visible list and puts the cursor on its `at`th network.
    fn visible(page: &mut Page, net: &Net, at: i32) {
        page.selected = 2;
        assert!(page.key(press(FlipperKey::Ok), net).is_empty());
        assert!(matches!(page.modal, Modal::Visible(_)));
        for _ in 0..at {
            page.key(press(FlipperKey::Down), net);
        }
    }

    #[test]
    fn opening_draws_once() {
        let mut page = open(vec![], vec![]);
        assert!(page.is_open());
        assert!(page.take_dirty());
        assert!(!page.take_dirty());
    }

    #[test]
    fn back_closes_and_says_so() {
        let mut page = open(vec![], vec![]);
        assert_eq!(page.key(press(FlipperKey::Back), &on()), vec![Outcome::Back]);
        assert!(!page.is_open());
    }

    #[test]
    fn the_radio_row_asks_for_the_radio() {
        let mut page = open(vec![], vec![]);
        let net = on();
        assert_eq!(
            page.key(press(FlipperKey::Ok), &net),
            vec![Outcome::Do(Effect::WifiRadio(false))]
        );
        assert_eq!(
            page.key(press(FlipperKey::Left), &net),
            vec![Outcome::Do(Effect::WifiRadio(false)), Outcome::Chevron(1)]
        );
        let off = Net::default();
        assert_eq!(
            page.key(press(FlipperKey::Right), &off),
            vec![Outcome::Do(Effect::WifiRadio(true)), Outcome::Chevron(2)]
        );
    }

    #[test]
    fn down_steps_over_the_divider() {
        let mut page = open(vec![], vec![]);
        page.key(press(FlipperKey::Down), &on());
        assert_eq!(page.selected, 2);
        assert_eq!(page_rows(&on())[2].act, Act::Visible);
    }

    #[test]
    fn hidden_network_is_a_notice() {
        let mut page = open(vec![], vec![]);
        let net = on();
        page.selected = page_rows(&net).iter().position(|r| r.act == Act::Hidden).unwrap() as i32;
        let out = page.key(press(FlipperKey::Ok), &net);
        assert!(matches!(&out[..], [Outcome::Notice { icon: 12, .. }]), "{out:?}");
    }

    #[test]
    fn a_visible_row_flashes_before_it_acts() {
        let mut page = open(vec![network("Cafe", "")], vec![]);
        let net = on();
        visible(&mut page, &net, 0);
        assert_eq!(page.key(press(FlipperKey::Ok), &net), vec![Outcome::Flash(FlipperKey::Ok)]);
    }

    #[test]
    fn an_open_network_joins_without_asking() {
        let mut page = open(vec![network("Cafe", "")], vec![]);
        let net = on();
        visible(&mut page, &net, 0);
        let out = page.act(&net);
        assert_eq!(
            out,
            vec![Outcome::Do(Effect::Wifi(Write::Join {
                name: "Cafe".into(),
                password: String::new(),
                op: Op::JoinOpen,
            }))]
        );
        let Outcome::Do(effect) = &out[0] else { unreachable!() };
        assert_eq!(effect.what().as_deref(), Some("wifi join Cafe"));
    }

    #[test]
    fn a_secured_network_asks_for_its_passphrase() {
        let mut page = open(vec![network("Cafe", ""), network("Home", "WPA2")], vec![]);
        let net = on();
        visible(&mut page, &net, 1);
        assert_eq!(
            page.act(&net),
            vec![Outcome::Passphrase { ssid: "Home".into(), whole: String::new() }]
        );
        assert_eq!(
            page.typed(Some("secret".into())),
            Some(Outcome::Do(Effect::Wifi(Write::Join {
                name: "Home".into(),
                password: "secret".into(),
                op: Op::JoinKeyed("Home".into()),
            })))
        );
        assert_eq!(page.typed(Some("again".into())), None, "a join nobody asked for");
    }

    /// The AP's refusal stands under the field until a key is typed, and does not
    /// stop a passphrase of a length WPA takes from being sent.
    #[test]
    fn a_refused_passphrase_is_said_until_typing() {
        use crate::keyboard::Asking;
        let mut page = open(vec![network("Home", "WPA2")], vec![]);
        let net = on();
        visible(&mut page, &net, 0);
        page.act(&net);
        assert_eq!(page.warning("short"), "8 to 63 characters");
        page.typed(Some("wrongpass".into()));
        page.run(&Write::Join {
            name: "Home".into(),
            password: "wrongpass".into(),
            op: Op::JoinKeyed("Home".into()),
        });
        page.wrote(Err("Error: Secrets were required, but not provided.".into()));
        let refusal = page.warning("wrongpass");
        assert!(!refusal.is_empty() && refusal != "8 to 63 characters", "{refusal}");
        assert!(page.saveable("wrongpass"));
        assert!(page.edited(), "the refusal did not clear");
        assert!(!page.edited());
        assert_eq!(page.warning("wrongpass"), "");
        assert!(page.typed(None).is_none(), "a cancel joined");
    }

    #[test]
    fn a_saved_network_joins_with_its_profile() {
        let mut page = open(vec![network("Home", "WPA2")], vec![saved("Home")]);
        let net = on();
        visible(&mut page, &net, 0);
        assert_eq!(
            page.act(&net),
            vec![Outcome::Do(Effect::Wifi(Write::Join {
                name: "Home".into(),
                password: String::new(),
                op: Op::JoinSaved("Home".into()),
            }))]
        );
    }

    #[test]
    fn the_connected_network_only_toasts() {
        let mut page = open(vec![network("Home", "WPA2")], vec![]);
        let net = Net { wifi_connected: true, ssid: "Home".into(), ..on() };
        page.selected = page_rows(&net).iter().position(|r| r.act == Act::Visible).unwrap() as i32;
        page.key(press(FlipperKey::Ok), &net);
        assert!(page.act(&net).is_empty());
        assert_eq!(page.view(&net, false).toast, "Already connected");
    }

    #[test]
    fn back_from_a_modal_returns_to_the_page() {
        let mut page = open(vec![network("Cafe", "")], vec![]);
        let net = on();
        visible(&mut page, &net, 0);
        assert!(page.view(&net, false).modal.is_some());
        assert!(page.key(press(FlipperKey::Back), &net).is_empty());
        assert!(page.is_open());
        assert!(page.view(&net, false).modal.is_none());
    }

    #[test]
    fn a_saved_profile_asks_for_its_settings_and_takes_them() {
        let mut page = open(vec![], vec![saved("Home")]);
        let net = on();
        page.selected = 4;
        page.key(press(FlipperKey::Ok), &net);
        assert!(matches!(page.modal, Modal::Saved(_)));
        assert_eq!(page.act(&net), vec![Outcome::Fetch(Fetch::WifiDetails("Home".into()))]);
        let Modal::Details(d) = &page.modal else { panic!("no settings modal") };
        assert!(d.loading());
        // A read for another profile is not this one's.
        page.details("Office", Details { name: "Office".into(), ..Default::default() });
        let Modal::Details(d) = &page.modal else { panic!("no settings modal") };
        assert!(d.loading());
        page.details("Home", Details { name: "Home".into(), ..Default::default() });
        let Modal::Details(d) = &page.modal else { panic!("no settings modal") };
        assert!(!d.loading());
    }

    #[test]
    fn a_failed_saved_join_asks_for_the_passphrase_again() {
        let mut page = open(vec![network("Home", "WPA2")], vec![saved("Home")]);
        let net = on();
        visible(&mut page, &net, 0);
        page.key(press(FlipperKey::Ok), &net);
        let out = page.act(&net);
        let [Outcome::Do(Effect::Wifi(write))] = out.as_slice() else { panic!("{out:?}") };
        page.run(write);
        let again = page.wrote(Err("Error: Secrets were required, but not provided.".into()));
        assert!(
            matches!(again.as_slice(), [Outcome::Passphrase { ssid, .. }] if ssid == "Home"),
            "{again:?}"
        );
        // Answered once: a second result for the same write means nothing.
        assert!(page.wrote(Ok(())).is_empty());
    }
}

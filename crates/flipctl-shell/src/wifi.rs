//! The Wi-Fi page's binding: its view model's outcomes carried out, what it reads
//! read for it, and its view handed to the window as Slint's own structs.
//!
//! The page itself, keys to state to view, is `flipper_vmodel::wifi_page`, where a test
//! can drive it without a window. What is here is what only this binary has.

#[cfg(feature = "device")]
use crate::panel::Key;
#[cfg(feature = "device")]
use flipper_sys::job::{Job, Poll};
#[cfg(feature = "device")]
use flipper_sys::watch::Watch;
#[cfg(feature = "device")]
use flipper_sys::wifi::{Details, Saved, ScanSource};
#[cfg(feature = "device")]
use flipper_ui::theme::timing;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
use flipper_vmodel::wifi::{DetailRow, NetRow, Row};
#[cfg(feature = "device")]
use flipper_vmodel::wifi_page::Write;
#[cfg(feature = "device")]
use flipper_vmodel::wifi_page::{ModalRows, WifiView};
#[cfg(feature = "device")]
use std::time::Instant;

/// What the page reads, held while it is open and dropped when it is left.
///
/// Dropping this is the prototype's `exit()`: both pollers stop, and with them
/// every `nmcli` this screen was costing. A read or a write that is out is let go
/// too; nmcli carries on, but nobody is waiting for its answer.
#[cfg(feature = "device")]
pub(crate) struct Feeds {
    scan: ScanSource,
    saved: Watch<Option<Vec<Saved>>>,
    details: Option<(String, Job<Details>)>,
    write: Option<Job<Result<(), String>>>,
}

#[cfg(feature = "device")]
impl Feeds {
    /// Both pollers, started as the page opens, which is what wifi.js's enter()
    /// does: a scan list and the saved profiles are several nmcli processes a
    /// minute between them, and nothing else on the device wants either.
    pub(crate) fn open() -> Self {
        Self {
            scan: ScanSource::spawn(),
            saved: flipper_sys::wifi::saved_watch(),
            details: None,
            write: None,
        }
    }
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

/// Hand the page's view to the window.
#[cfg(feature = "device")]
pub(crate) fn bind(screen: &flipper_ui::ui::Root, view: &WifiView) {
    screen.set_wifi_rows(row_model(&view.rows));
    screen.set_wifi_selected(view.selected);
    screen.set_wifi_modal_spin_frame(view.spin);
    screen.set_wifi_modal_toast(view.toast.as_str().into());
    screen.set_wifi_modal_busy(view.busy);
    screen.set_wifi_modal_pressed(view.pressed);
    // Only the visible list carries a signal column and only the saved list drills
    // in, so both are off unless the modal that wants them is the one open.
    let modal = view.modal.as_ref();
    screen.set_wifi_modal_signal(modal.is_some_and(|m| m.signal));
    screen.set_wifi_modal_chevron(modal.is_some_and(|m| m.chevron));
    screen.set_wifi_modal_loading(modal.is_some_and(|m| m.loading));
    screen.set_wifi_modal_placeholder(modal.map_or("", |m| m.placeholder.as_str()).into());
    screen.set_wifi_modal_placeholder_centred(modal.is_some_and(|m| m.placeholder_centred));
    let Some(modal) = modal else {
        screen.set_wifi_overlay(0);
        return;
    };
    let overlay = match &modal.rows {
        ModalRows::Nets(rows) => {
            screen.set_wifi_net_rows(net_model(rows));
            1
        }
        ModalRows::Details(rows) => {
            screen.set_wifi_detail_rows(detail_model(rows));
            2
        }
    };
    screen.set_wifi_modal_tab(modal.tab.as_str().into());
    screen.set_wifi_modal_selected(modal.selected);
    screen.set_wifi_modal_offset(modal.offset as f32);
    let (total, visible, offset) = modal.bar;
    screen.set_wifi_modal_bar_total(total);
    screen.set_wifi_modal_bar_visible(visible);
    screen.set_wifi_modal_bar_offset(offset);
    let l = &modal.layout;
    screen.set_wifi_modal_x(l.frame_x as f32);
    screen.set_wifi_modal_w(l.frame_w as f32);
    screen.set_wifi_modal_y(l.frame_y as f32);
    screen.set_wifi_modal_h(l.frame_h as f32);
    screen.set_wifi_modal_inner_top(l.inner_top as f32);
    screen.set_wifi_modal_inner_h(l.inner_h as f32);
    screen.set_wifi_overlay(overlay);
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// The page owns its keys, and a modal over it owns them first.
    pub(crate) fn wifi_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let outcomes = self.wifi_page.key(event, &self.net_now);
        self.run_all(outcomes);
        Key::Taken
    }

    /// A modal's row has shown its press; now do what it says.
    pub(crate) fn wifi_act(&mut self) {
        let outcomes = self.wifi_page.act(&self.net_now);
        self.run_all(outcomes);
    }

    /// The Wi-Fi page, while it is the screen: what landed since the last frame,
    /// and then the frame.
    pub(crate) fn wifi_tick(&mut self, started: Instant) {
        if self.router.at() != Screen::Wifi {
            return;
        }
        self.wifi_reads();
        let spin = (started.elapsed().as_millis() / timing::SPIN_FRAME_MS.max(1) as u128) as i32
            % flipper_ui::theme::metric::SPIN_FRAMES;
        let outcomes = self.wifi_page.tick(&self.net_now, spin);
        self.run_all(outcomes);
        if self.wifi_page.take_dirty() {
            bind(&self.screen, &self.wifi_page.view(&self.net_now, self.press.row_pressed()));
        }
    }

    /// Hand the page what landed: the two pollers' news, a profile's settings,
    /// and the result of a write. Asked both pollers, so neither keeps a change
    /// back until the other moves.
    fn wifi_reads(&mut self) {
        let Some(feeds) = self.wifi_feeds.as_mut() else { return };
        let scan = feeds.scan.take_dirty();
        let saved = feeds.saved.take_dirty();
        if scan || saved {
            self.wifi_page.feed(feeds.scan.get(), feeds.saved.get());
        }
        if let Some((name, job)) = &feeds.details {
            match job.poll() {
                Poll::Ready(details) => {
                    self.wifi_page.details(name, details);
                    feeds.details = None;
                }
                Poll::Pending => {}
                Poll::Lost => feeds.details = None,
            }
        }
        if let Some(job) = &feeds.write {
            let landed = match job.poll() {
                Poll::Ready(result) => Some(result),
                Poll::Pending => return,
                Poll::Lost => None,
            };
            feeds.write = None;
            match landed {
                Some(result) => {
                    let outcomes = self.wifi_page.wrote(result);
                    self.run_all(outcomes);
                }
                None => self.wifi_page.write_lost(),
            }
        }
    }

    /// Read one profile's settings for the page.
    pub(crate) fn wifi_details(&mut self, name: String) {
        if let Some(feeds) = self.wifi_feeds.as_mut() {
            let read = name.clone();
            feeds.details =
                Some((name, Job::once("wifi-details", move || flipper_sys::wifi::details(&read))));
        }
    }

    /// Run a write the page asked for and the shell allowed.
    pub(crate) fn wifi_write(&mut self, write: Write) {
        let Some(feeds) = self.wifi_feeds.as_mut() else { return };
        self.wifi_page.run(&write);
        feeds.write = Some(Job::once("wifi-op", move || match write {
            Write::Join { name, password, .. } => flipper_sys::wifi::connect(&name, &password),
            Write::Disconnect(name) => flipper_sys::wifi::disconnect(&name),
            Write::Forget(name) => flipper_sys::wifi::forget(&name),
        }));
    }
}

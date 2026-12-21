//! Modals and the on-screen keyboard, and wrapping text to fit them.

#[cfg(feature = "device")]
use crate::apps::{apply_manager, offer_labels, Deps, Installing, Shop, Step};
#[cfg(feature = "device")]
use crate::detail;
use crate::menu;
#[cfg(feature = "device")]
use crate::panel::Key;
#[cfg(feature = "device")]
use crate::screens::apply_boot;
#[cfg(all(feature = "device", feature = "wayland"))]
use crate::switcher::grey_image;
#[cfg(feature = "device")]
use crate::wifi;
#[cfg(feature = "device")]
use flipper_ui::theme::timing;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
#[cfg(all(feature = "device", feature = "wayland"))]
use flipper_ui::{PANEL_H, PANEL_W};
#[cfg(feature = "device")]
use std::time::Duration;
#[cfg(feature = "device")]
use std::time::Instant;

/// Break one line of output into lines that fit the log body.
///
/// `[rule] overflow = "wrap"` says long text wraps wherever there is vertical
/// room, and a scrolling log has plenty. Clipping instead loses the end of exactly
/// the lines that matter: apt reports its real problem in one long sentence, and
/// "E: Unable to locate package definitely-not-a-real-packa" is not an error
/// message.
///
/// Breaks at spaces, and splits a single token that cannot fit on its own, because
/// a package name or a path is often longer than the screen and dropping the tail
/// of it would be the same bug again.
pub(crate) fn wrap_log(line: &str) -> Vec<String> {
    use flipper_ui::font::TITLE;
    use flipper_ui::theme::metric::MARGIN_H;

    let budget = flipper_ui::theme::PANEL_W - 2 * MARGIN_H as u16;
    let fits = |s: &str| TITLE.text_width(s) <= budget;

    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in line.split_whitespace() {
        let candidate = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if fits(&candidate) {
            cur = candidate;
            continue;
        }
        if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        // A word too long for a line of its own is cut at the last character that
        // fits, and continues on the next.
        let mut rest = word;
        while !fits(rest) {
            let mut take = rest.len();
            while take > 1 && !fits(&rest[..take]) {
                take -= 1;
                while take > 1 && !rest.is_char_boundary(take) {
                    take -= 1;
                }
            }
            out.push(rest[..take].to_string());
            rest = &rest[take..];
        }
        cur = rest.to_string();
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Put a choice popup's layout on the window.
pub(crate) fn apply_choice(screen: &flipper_ui::ui::Root, choice: &flipper_ui::popup::Choice) {
    let v = flipper_ui::popup::view(choice);
    let lines = |lines: &[flipper_ui::popup::Line]| {
        slint::ModelRc::new(slint::VecModel::from(
            lines
                .iter()
                .map(|l| flipper_ui::ui::ChoiceLine {
                    x: l.x as f32,
                    y: l.y as f32,
                    text: l.text.as_str().into(),
                })
                .collect::<Vec<_>>(),
        ))
    };
    screen.set_choice_view(flipper_ui::ui::ChoiceView {
        x: v.x as f32,
        y: v.y as f32,
        w: v.w as f32,
        h: v.h as f32,
        title: v.title.text.as_str().into(),
        title_x: v.title.x as f32,
        title_y: v.title.y as f32,
        row_x: v.row_x as f32,
        row_w: v.row_w as f32,
        sel_y: v.sel_y as f32,
    });
    screen.set_choice_hints(lines(&v.hints));
    screen.set_choice_rows(slint::ModelRc::new(slint::VecModel::from(
        v.rows
            .iter()
            .map(|r| flipper_ui::ui::ChoiceRow {
                y: r.y as f32,
                text: r.text.as_str().into(),
                note: r.note.as_str().into(),
                note_x: r.note_x as f32,
                rule: r.rule,
            })
            .collect::<Vec<_>>(),
    )));
}

/// The width a keyboard warning wraps at.
pub(crate) const KB_WARNING_W: i32 =
    flipper_ui::PANEL_W as i32 - 2 * flipper_ui::theme::metric::MARGIN_H;

/// The width of a dialog's text, and how many of its lines fit the frame.
pub(crate) const DIALOG_TEXT_W: i32 =
    flipper_ui::theme::metric::MODAL_W - 2 * flipper_ui::theme::metric::PAD_LEFT;
pub(crate) const DIALOG_MAX_LINES: usize =
    (flipper_ui::theme::metric::MODAL_H / flipper_ui::theme::metric::MODAL_LINE_H) as usize;

/// Hand the placed keyboard and the field to Slint.
pub(crate) fn apply_text_input(
    screen: &flipper_ui::ui::Root,
    input: &flipper_ui::keyboard::TextInput,
    warning: &str,
    cursor_on: bool,
) {
    use flipper_ui::keyboard::{self, Focus};
    use flipper_ui::theme::metric::KB_INPUT_PAD;
    let field_w = keyboard::field_w(i32::from(flipper_ui::font::TITLE.text_width(&input.text)));
    let fitted = keyboard::fit_input(&input.text, input.cursor, field_w - 2 * KB_INPUT_PAD);
    let cells: Vec<flipper_ui::ui::KbCell> = input
        .placed()
        .into_iter()
        .map(|c| flipper_ui::ui::KbCell {
            x: c.x as f32,
            y: c.y as f32,
            w: c.w as f32,
            text: c.text.as_str().into(),
            icon: c.icon,
            icon_w: c.icon_w as f32,
            icon_h: c.icon_h as f32,
            selected: c.selected,
            pressed: c.pressed,
            clip_h: c.clip_h as f32,
        })
        .collect();
    let (cx, cy, cw, ch) = input.chrome();

    screen.set_kb_title(input.title.as_str().into());
    screen.set_kb_text(fitted.visible.as_str().into());
    screen.set_kb_field_w(field_w as f32);
    screen.set_kb_cursor_dx(fitted.cursor_dx as f32);
    screen.set_kb_cursor_on(cursor_on);
    screen.set_kb_field_focused(input.focus == Focus::Field);
    let mut warning = flipper_ui::font::wrap(warning, KB_WARNING_W, 2).into_iter();
    screen.set_kb_warning(warning.next().unwrap_or_default().into());
    screen.set_kb_warning2(warning.next().unwrap_or_default().into());
    screen.set_kb_cells(slint::ModelRc::new(slint::VecModel::from(cells)));
    screen.set_kb_chrome_x(cx as f32);
    screen.set_kb_chrome_y(cy as f32);
    screen.set_kb_chrome_w(cw as f32);
    screen.set_kb_chrome_h(ch as f32);
    screen.set_kb_lang_label(input.layout.label().into());
    screen.set_kb_tab_label(input.layout.tab_label().into());
    screen.set_kb_tab_focus(input.tab_focus());
    screen.set_kb_tab_pressed(input.tab_pressed());
    screen.set_kb_buttons(menu::labels(&["Cancel", "", "", "", "Done"]));
    screen.set_kb_discard(input.discard.map_or(-1, |at| at as i32));
}

/// The package names, wrapped to lines that fit the dialog.
///
/// Measured against the frame's inner width with the real advance table, because a
/// character count either overflows or wastes room: HaxrCorp is not fixed pitch.
/// At most three lines, so the dialog cannot grow past its frame; anything beyond
/// that is summarised.
pub(crate) fn dialog_wrap(apt: &[String]) -> Vec<String> {
    use flipper_ui::font::TITLE;

    const MAX_LINES: usize = 3;
    let budget = DIALOG_TEXT_W as u16;
    let names: Vec<String> = apt.to_vec();

    let mut lines: Vec<String> = Vec::new();
    for name in &names {
        match lines.last_mut() {
            Some(last) if TITLE.text_width(&format!("{last} {name}")) <= budget => {
                last.push(' ');
                last.push_str(name);
            }
            _ => {
                if lines.len() == MAX_LINES {
                    let shown: usize = lines.iter().map(|l| l.split(' ').count()).sum();
                    let rest = names.len() - shown;
                    let last = lines.last_mut().expect("MAX_LINES > 0");
                    *last = format!("{} and {rest} more", last);
                    break;
                }
                lines.push(name.clone());
            }
        }
    }
    lines
}

/// The blocking dialog, when one is open. `right` is what the run key does; the
/// left key always just closes.
pub(crate) struct Dialog {
    pub(crate) lines: Vec<String>,
    pub(crate) left: &'static str,
    pub(crate) right: &'static str,
    pub(crate) act: DialogAct,
}

/// What the dialog's right button does. Only one dialog has one so far: the
/// airplane block, whose "Turn Off" clears airplane mode and then proceeds to
/// the row that was blocked.
#[derive(PartialEq)]
pub(crate) enum DialogAct {
    None,
    /// No buttons drawn, Back closes it (the Not implemented stub). The opening row's icon.
    Notice(i32),
    ClearAirplane,
    InstallDeps,
    /// Remove the app at this index of the list, once the person has said so.
    Uninstall(usize),
    /// Fetch the catalogue entry at this index, and whatever it needs with it.
    Install(usize),
    /// Put back the build the last profile update kept.
    Rollback,
    /// Update a modified profile, losing its changes outside /etc.
    ForceUpdate,
    /// Move the M.2 modem to the other SIM card and restart it.
    SimSwitch,
}

/// What the keyboard is collecting. A profile's new name is checked as it is
/// typed, and the line under the field says why it is refused; a passphrase is
/// never refused by us, so that line carries the AP's own last refusal instead.
pub(crate) enum KbFor {
    Profile(String),
    Passphrase {
        ssid: String,
        error: String,
    },
    /// The app in front asked: its name, its request to answer, and the screen of
    /// ours the keyboard went up over.
    #[cfg(feature = "wayland")]
    App {
        name: String,
        asked: flipper_ui::ipc::Pending,
        over: flipper_ui::ui::Screen,
    },
}

/// A dialog as it was handed to the window: its lines and its two buttons.
pub(crate) type Shown = (Vec<String>, &'static str, &'static str);

/// The dialog over the screen, if any, and what was last handed to the window.
pub(crate) struct Modal {
    pub(crate) dialog: Option<Dialog>,
    /// A dialog that only reports, and when it closes by itself: the lines it was
    /// opened with, so a different dialog shown since is never the one closed.
    pub(crate) notice: Option<(Vec<String>, std::time::Instant)>,
    /// What was last pushed to the window, so an unchanged dialog is not pushed
    /// again. See the note at the push site.
    /// The dialog as it was last handed over, plus whether anything is covering
    /// it: the switcher's cards, or an app in front. Both hide the question
    /// without answering it, and uncovering has to bring it back.
    pub(crate) shown: (bool, Option<Shown>),
}

/// The on-screen keyboard, and what it is collecting for.
pub(crate) struct Keyboard {
    /// The text-input screen, open only while something is being named. It carries
    /// the name it will rename, because the list can be re-read while it is up.
    pub(crate) input: Option<flipper_ui::keyboard::TextInput>,
    pub(crate) purpose: KbFor,
    pub(crate) dirty: bool,
    pub(crate) cursor_shown: bool,
}

/// How long the port's events are given to settle before it is read.
#[cfg(feature = "device")]
const USB_SETTLE: Duration = Duration::from_millis(500);
/// Off for now: the question is only asked from the Settings row.
#[cfg(feature = "device")]
const USB_ASK_ON_PLUG: bool = false;

/// The USB-C power question: asked once for each thing plugged in that speaks PD
/// and takes power from the Flipper, and from the Settings row whenever someone
/// wants it. The kernel's events are only a signal. The port is read once they
/// settle, which is after the contract is in place.
pub(crate) struct UsbAsk {
    pub(crate) watch: flipper_ui::usb_pd::Watch,
    /// Steers the source while charging; paused while the popup changes the port.
    pub(crate) charging: flipper_ui::charging::Charging,
    /// Read at startup too: a reboot puts the port back on the 5V set, so whatever
    /// is plugged in at boot is asked about again.
    pub(crate) settle: Option<std::time::Instant>,
    pub(crate) asked: bool,
    pub(crate) question: Option<(flipper_ui::popup::Choice, flipper_ui::usb_pd::Port)>,
    pub(crate) dirty: bool,
    pub(crate) applying: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// The port, whoever owns the panel: read once its events settle, and the
    /// answer being applied, once it lands.
    pub(crate) fn usb_tick(&mut self) {
        if self.usb.watch.take_dirty() {
            self.usb.settle = Some(Instant::now() + USB_SETTLE);
        }
        if self.usb.settle.is_some_and(|at| Instant::now() >= at) {
            self.usb.settle = None;
            if let Some(port) = flipper_ui::usb_pd::Port::read() {
                if port.partner.is_none() {
                    self.usb.asked = false;
                    // Unplugged mid-question: nothing is left to answer it about.
                    if self.usb.question.take().is_some() {
                        self.press.cancel();
                        self.usb.dirty = true;
                        #[cfg(feature = "wayland")]
                        {
                            self.hosting.wl_fresh = true;
                        }
                    }
                } else if USB_ASK_ON_PLUG
                    && port.worth_asking()
                    && !self.usb.asked
                    && self.usb.question.is_none()
                    && self.usb.applying.is_none()
                {
                    self.usb.asked = true;
                    eprintln!("usb power      something to power is plugged in, asking");
                    self.ask_usb_power(port);
                }
                // The Settings row shows the set on offer.
                if self.screen.get_screen() == Screen::Menu {
                    menu::apply_menu(&self.screen, self.nav.stack.last().unwrap().0, &self.net_now);
                }
            }
        }
        if let Some(rx) = self.usb.applying.as_ref() {
            match rx.try_recv() {
                Ok(result) => {
                    self.usb.applying = None;
                    self.usb.settle = Some(Instant::now());
                    if let Err(e) = result {
                        eprintln!("usb power      not changed: {e}");
                        self.modal.dialog = Some(Dialog {
                            lines: vec!["Could not change".into(), "USB-C1 power output".into()],
                            left: "Back",
                            right: "",
                            act: DialogAct::None,
                        });
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.usb.applying = None,
            }
        }
    }

    /// Put the question up, over whatever is on the panel. Over an app, the app's
    /// last frame goes under the wash and the panel is ours until it is answered.
    pub(crate) fn ask_usb_power(&mut self, port: flipper_ui::usb_pd::Port) {
        #[cfg(feature = "wayland")]
        {
            let backdrop = self
                .hosting
                .wl_front
                .as_ref()
                .filter(|_| self.hosting.wl_drawn)
                .and_then(|front| self.hosting.wl_apps.iter_mut().find(|a| &a.name == front))
                .and_then(|a| a.session.latest());
            self.screen.set_choice_has_backdrop(backdrop.is_some());
            if let Some(grey) = backdrop {
                self.screen.set_choice_backdrop(grey_image(&grey, PANEL_W, PANEL_H));
            }
        }
        self.press.cancel();
        self.usb.question = Some((flipper_ui::usb_power::choice(&port), port));
        self.usb.dirty = true;
    }

    #[cfg(feature = "wayland")]
    /// The keyboard an app asked for, put away: the app gets what was typed, or None
    /// for a cancel, and the panel back with its current frame. Our own screen goes
    /// back to the one it was over, unless something else has changed it since.
    pub(crate) fn app_kb_done(&mut self, typed: Option<String>) {
        if let KbFor::App { name, asked, over } =
            std::mem::replace(&mut self.keyboard.purpose, KbFor::Profile(String::new()))
        {
            eprintln!(
                "app            {name} text {}",
                if typed.is_some() { "typed" } else { "cancelled" }
            );
            asked.typed(typed.as_deref());
            self.keyboard.input = None;
            self.press.cancel();
            if self.screen.get_screen() == Screen::TextInput {
                self.screen.set_screen(over);
            }
            self.hosting.wl_fresh = true;
            self.window.request_redraw();
        }
    }

    /// The text-input screen, redrawn when its cells moved.
    pub(crate) fn text_input_tick(&mut self) {
        if self.screen.get_screen() == Screen::TextInput {
            if let Some(input) = self.keyboard.input.as_mut() {
                let cursor_on = input.cursor_visible();
                if input.animating() || cursor_on != self.keyboard.cursor_shown {
                    self.keyboard.dirty = true;
                }
                if self.keyboard.dirty {
                    self.keyboard.dirty = false;
                    self.keyboard.cursor_shown = cursor_on;
                    let warning =
                        kb_warning(&self.keyboard.purpose, &self.boot_screen, &input.text);
                    apply_text_input(&self.screen, input, &warning, cursor_on);
                }
            }
        }
    }

    /// The pad, read even when another screen is up, so a stroke that started
    /// elsewhere does not arrive as one jump the moment the keyboard opens.
    pub(crate) fn pad_tick(&mut self) {
        while let Some(touch) = self.pad.as_mut().and_then(flipper_ui::evdev::TouchpadSource::poll)
        {
            if self.screen.get_screen() != Screen::TextInput {
                continue;
            }
            let Some(input) = self.keyboard.input.as_mut() else { continue };
            if input.touch(touch) {
                // A tick per key the finger crossed, which is the prototype's
                // one use of the motor.
                if let Some(buzz) = self.buzz.as_mut() {
                    // The lightest click the library has, cut short: it fires
                    // once per key a stroke slides over, so it has to read as
                    // texture rather than as an event.
                    buzz.play(3, 10);
                }
            }
            self.keyboard.dirty = true;
        }
    }

    /// The dialog, the notice and the USB-C question, as the panel shows them.
    pub(crate) fn dialog_view_tick(&mut self) {
        if self.modal.notice.as_ref().is_some_and(|(_, until)| Instant::now() >= *until)
            && !self.press.showing()
        {
            if let Some((lines, _)) = self.modal.notice.take() {
                if self.modal.dialog.as_ref().is_some_and(|d| d.lines == lines) {
                    self.modal.dialog = None;
                }
            }
        }
        // Only when the dialog actually changed.
        //
        // Handing Slint a freshly built model is a change even when its contents
        // are identical, so doing this every iteration marked the whole window
        // dirty every iteration and the panel repainted forever. On a static
        // screen that pinned the remote view at its frame cap and kept the SPI
        // bus busy for nothing. Setting a scalar property to the same value is
        // free, because Slint compares it; a model is not.
        // The switcher is part of the key: a dialog does not draw over the cards,
        // and closing the switcher has to put it back, which means the comparison
        // has to notice the switcher opening and closing.
        let covered = self.deck.switcher.is_some();
        let dialog_key = (
            covered,
            self.modal
                .dialog
                .as_ref()
                .filter(|_| !covered)
                .map(|d| (d.lines.clone(), d.left, d.right)),
        );
        if dialog_key != self.modal.shown {
            self.modal.shown = dialog_key;
            let notice = self
                .modal
                .dialog
                .as_ref()
                .filter(|d| !covered && matches!(d.act, DialogAct::Notice(_)));
            self.screen.set_text_page_icon(match notice.map(|d| &d.act) {
                Some(DialogAct::Notice(i)) => *i,
                _ => 0,
            });
            self.screen.set_text_page_title(notice.map_or("", |d| d.lines[0].as_str()).into());
            self.screen.set_text_page_body(
                notice.and_then(|d| d.lines.get(1)).map_or("", |l| l.as_str()).into(),
            );
            self.screen.set_modal_lines(slint::ModelRc::new(slint::VecModel::from(
                self.modal
                    .dialog
                    .as_ref()
                    .filter(|d| !covered && !matches!(d.act, DialogAct::Notice(_)))
                    .map(|d| {
                        d.lines
                            .iter()
                            .map(|l| slint::SharedString::from(l.as_str()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
            )));
            self.screen.set_modal_left(self.modal.dialog.as_ref().map_or("", |d| d.left).into());
            self.screen.set_modal_right(self.modal.dialog.as_ref().map_or("", |d| d.right).into());
        }
        // The USB-C question sits over any dialog, and the flash is its own.
        self.screen.set_modal_pressed_slot(if self.usb.question.is_some() {
            -1
        } else {
            self.press.dialog_slot()
        });
        self.screen.set_choice_pressed_slot(if self.usb.question.is_some() {
            self.press.dialog_slot()
        } else {
            -1
        });
        if self.usb.dirty {
            self.usb.dirty = false;
            match self.usb.question.as_ref() {
                Some((choice, _)) => {
                    apply_choice(&self.screen, choice);
                    self.screen.set_choice_open(true);
                }
                None => {
                    self.screen.set_choice_open(false);
                    self.screen.set_choice_has_backdrop(false);
                }
            }
        }
    }

    pub(crate) fn text_input_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        if let Some(input) = self.keyboard.input.as_mut() {
            // The two labelled keys invert their own button. The action is
            // not deferred: this screen answers every key itself, so there
            // is nothing for the flash to hand back.
            match event.key {
                FlipperKey::Escape => self.press.only(0, Instant::now() + self.flash),
                FlipperKey::Run => self.press.only(4, Instant::now() + self.flash),
                _ => {}
            }
            let warning = kb_warning(&self.keyboard.purpose, &self.boot_screen, &input.text);
            // A passphrase of a length WPA takes is sent even under the
            // AP's last refusal, which typing clears: only the AP can say
            // it is wrong.
            let saveable = match &self.keyboard.purpose {
                KbFor::Passphrase { .. } => wifi::passphrase_warning(&input.text).is_empty(),
                KbFor::Profile(_) => warning.is_empty(),
                // Answered in a block of its own, before this one.
                #[cfg(feature = "wayland")]
                KbFor::App { .. } => true,
            };
            let typed = match input.key(event.key, saveable) {
                Some(flipper_ui::keyboard::Exit::Save(text)) => Some(Some(text)),
                Some(flipper_ui::keyboard::Exit::Cancel) => Some(None),
                None => None,
            };
            if let KbFor::Passphrase { error, .. } = &mut self.keyboard.purpose {
                if !error.is_empty() {
                    error.clear();
                    self.keyboard.dirty = true;
                }
            }
            match (typed, &self.keyboard.purpose) {
                (None, _) => self.keyboard.dirty = true,
                // A profile's rename, committed or abandoned: the menu is
                // told either way, since it is showing the name being
                // edited while this is up.
                (Some(text), KbFor::Profile(name)) => {
                    if let Some(menu) = self.boot_screen.menu.as_mut() {
                        menu.renamed(name, text.as_deref());
                        apply_boot(&self.screen, menu);
                    }
                    self.keyboard.input = None;
                    self.press.cancel();
                    self.screen.set_screen(Screen::Boot);
                }
                // A passphrase. Joining takes as long as it takes, so the
                // page comes back with the spinner over its list rather
                // than the keyboard sitting there under a wash.
                (Some(text), KbFor::Passphrase { ssid, .. }) => {
                    if let Some(password) = text {
                        let ssid = ssid.clone();
                        let joining = ssid.clone();
                        if self.effects.allow(format!("wifi join {joining}")) {
                            self.wifi_page.op = Some((
                                wifi::Op::JoinKeyed(ssid),
                                wifi::spawn_op(move || {
                                    flipper_ui::wifi::connect(&joining, &password)
                                }),
                            ));
                        }
                    }
                    self.keyboard.input = None;
                    self.press.cancel();
                    self.wifi_page.dirty = true;
                    self.screen.set_screen(Screen::Wifi);
                }
                #[cfg(feature = "wayland")]
                (Some(_), KbFor::App { .. }) => {}
            }
        }
        Key::Taken
    }

    /// The USB-C question owns every key while it is up, over anything at all.
    /// The key that answers it has its release swallowed too, so the screen
    /// underneath never sees half a press.
    pub(crate) fn usb_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        if !event.down {
            if self.deck.swallow_release == Some(event.key) {
                self.deck.swallow_release = None;
            }
            return Key::Taken;
        }
        match event.key {
            FlipperKey::Up => self.usb.question.as_mut().unwrap().0.up(),
            FlipperKey::Down => self.usb.question.as_mut().unwrap().0.down(),
            FlipperKey::Escape | FlipperKey::Back => {
                self.deck.swallow_release = Some(event.key);
                self.press.button(FlipperKey::Escape, 0, Instant::now() + self.flash);
            }
            FlipperKey::Ok | FlipperKey::Run => {
                self.deck.swallow_release = Some(event.key);
                self.press.button(FlipperKey::Run, 4, Instant::now() + self.flash);
            }
            _ => {}
        }
        self.usb.dirty = true;
        Key::Taken
    }

    /// The keyboard an app asked for owns every key, as the USB-C question
    /// does: AppSwitch would leave it up with nobody looking, and Back is
    /// the keyboard's own. Done and Cancel answer the app.
    #[cfg(feature = "wayland")]
    pub(crate) fn app_keyboard_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        if !event.down {
            let front = self.hosting.wl_front.as_deref();
            if let Some(app) =
                self.hosting.wl_apps.iter_mut().find(|a| Some(a.name.as_str()) == front)
            {
                let sent = app.rotate.turn_key(event.key);
                if self.hosting.wl_held.contains(&sent) {
                    self.hosting.wl_held.retain(|k| *k != sent);
                    app.session.key(u32::from(sent.to_evdev()), false);
                    return Key::Taken;
                }
            }
        }
        let Some(input) = self.keyboard.input.as_mut() else { return Key::Taken };
        if !event.down {
            if input.release(event.key) {
                self.keyboard.dirty = true;
            }
            return Key::Taken;
        }
        match event.key {
            FlipperKey::Escape => self.press.only(0, Instant::now() + self.flash),
            FlipperKey::Run => self.press.only(4, Instant::now() + self.flash),
            _ => {}
        }
        match input.key(event.key, true) {
            Some(flipper_ui::keyboard::Exit::Save(text)) => self.app_kb_done(Some(text)),
            Some(flipper_ui::keyboard::Exit::Cancel) => self.app_kb_done(None),
            None => self.keyboard.dirty = true,
        }
        Key::Taken
    }

    /// A dialog owns every key while it is open, exactly as the
    /// prototype's modal does: `handleInput` returns before the scene sees
    /// anything. Both buttons flash for 30ms before acting.
    pub(crate) fn dialog_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        match event.key {
            // Not with no button to say so: that is a download showing its
            // progress, and it is still running.
            FlipperKey::Escape | FlipperKey::Back
                if !self.modal.dialog.as_ref().unwrap().left.is_empty()
                    || matches!(self.modal.dialog.as_ref().unwrap().act, DialogAct::Notice(_)) =>
            {
                self.press.button(FlipperKey::Escape, 0, Instant::now() + self.flash);
            }
            FlipperKey::Ok | FlipperKey::Run
                if !self.modal.dialog.as_ref().unwrap().right.is_empty() =>
            {
                self.press.button(FlipperKey::Run, 4, Instant::now() + self.flash);
            }
            // A dialog with one button is telling you something rather than
            // asking, and Ok is the key a person reaches for to say they
            // have read it. It acts on the only button there is.
            //
            // A dialog with no buttons at all is not one of those: a
            // download reports its progress in this frame, and Ok there
            // would dismiss the transfer's own display while it ran.
            FlipperKey::Ok
                if self.modal.dialog.as_ref().unwrap().right.is_empty()
                    && !self.modal.dialog.as_ref().unwrap().left.is_empty() =>
            {
                self.press.button(FlipperKey::Escape, 0, Instant::now() + self.flash);
            }
            _ => {}
        }
        Key::Taken
    }

    /// The answer to the USB-C power question, once its button has flashed.
    pub(crate) fn usb_act(
        &mut self,
        slot: Option<usize>,
        choice: flipper_ui::popup::Choice,
        port: flipper_ui::usb_pd::Port,
    ) {
        self.usb.dirty = true;
        // The app underneath, if any, takes the panel back with its
        // current frame rather than waiting for its next one.
        #[cfg(feature = "wayland")]
        {
            self.hosting.wl_fresh = true;
        }
        if slot == Some(4) {
            if let Some(pick) = flipper_ui::usb_power::pick(&port, choice.selected)
                .filter(|pick| self.effects.allow(format!("usb power {pick:?}")))
            {
                eprintln!("usb power      {pick:?}");
                let (tx, rx) = std::sync::mpsc::channel();
                let charging = self.usb.charging.handle();
                std::thread::spawn(move || {
                    // Past two PD requests, each of which may take 10s.
                    let applied = if charging.pause(Duration::from_secs(25)) {
                        flipper_ui::usb_pd::apply(&port, &pick)
                    } else {
                        Err("the charging policy did not hand the port back".into())
                    };
                    charging.resume();
                    let _ = tx.send(applied);
                });
                self.usb.applying = Some(rx);
            }
        }
    }

    /// A dialog's button, once it has flashed.
    pub(crate) fn dialog_act(&mut self, slot: Option<usize>, d: Dialog) {
        if d.act == DialogAct::InstallDeps {
            match (slot, self.deps_view.stage.take()) {
                // Install: run it, streaming output to the log.
                (Some(4), Some(Deps::Asking(idx, m))) => self.start_install(idx, m),
                // Cancel, or a dialog with nothing behind it. The app
                // never started, so its card goes: a card that leads
                // back to a question nobody is asking any more is a
                // dead end.
                (_, stage) => {
                    if let Some(idx) = stage.as_ref().map(|s| match s {
                        Deps::Checking(i, _)
                        | Deps::Asking(i, _)
                        | Deps::Installing(i, ..)
                        | Deps::Done(i, _) => *i,
                    }) {
                        if let Some(entry) = self.app_list.apps.get(idx as usize) {
                            self.deck.recents.close(&entry.name);
                        }
                    }
                    self.screen.set_screen(self.deck.launched_from);
                }
            }
        } else if d.act == DialogAct::ForceUpdate {
            if let Some(detail::Live::Profile(p)) =
                self.detail_page.live.as_ref().filter(|_| slot == Some(4))
            {
                if self.effects.allow("forced profile update") && p.start_update() {
                    eprintln!("action         forced profile update starting");
                    self.detail_page.dirty = true;
                }
            }
        } else if d.act == DialogAct::SimSwitch {
            // The selector first, then the restart that makes the modem
            // read the card: it does not notice the swap by itself. The
            // main page then says "Restarting modem" until it is back.
            if let Some(detail::Live::Modem(m)) =
                self.detail_page.live.as_mut().filter(|_| slot == Some(4))
            {
                if let Some(card) = m.card() {
                    let switched = if self.effects.allow(format!("sim {}", card.other().name())) {
                        flipper_ui::simsel::set(card.other())
                    } else {
                        Ok(())
                    };
                    m.forget_card();
                    match switched {
                        Ok(()) => {
                            eprintln!("modem          sim {}", card.other().name());
                            m.switched();
                            if let Some(dev) =
                                m.physdev().filter(|_| self.effects.allow("modem reset"))
                            {
                                flipper_ui::modem_manager::reset(&dev);
                            }
                            m.page = flipper_ui::modem::Page::Main;
                            let trail = menu::crumb(&self.nav.stack, menu::Detail::Modem.title());
                            self.screen.set_breadcrumb(trail.as_str().into());
                            self.screen.set_screen(Screen::Modem);
                        }
                        Err(e) => eprintln!("modem          sim switch: {e}"),
                    }
                    self.detail_page.dirty = true;
                }
            }
        } else if d.act == DialogAct::Rollback {
            if let Some(detail::Live::Profile(p)) =
                self.detail_page.live.as_ref().filter(|_| slot == Some(4))
            {
                if self.effects.allow("profile rollback") && p.start_rollback() {
                    eprintln!("action         profile rollback starting");
                    self.detail_page.dirty = true;
                }
            }
        } else if slot == Some(4) && d.act == DialogAct::ClearAirplane {
            self.net.set_airplane(false);
            if self.effects.allow("modem reset all") {
                flipper_ui::modem_manager::reset_all_after(flipper_ui::modem_manager::RADIO_SETTLE);
            }
            // menu.js proceeds to the action the dialog interrupted.
            self.open_detail(menu::Detail::Modem);
            if let Some(detail::Live::Modem(m)) = self.detail_page.live.as_ref() {
                m.switched();
            }
        } else if let DialogAct::Install(idx) = d.act {
            // Confirmed, or backed out of. The queue is the runtime first
            // and the app second, so a script is never on the device
            // ahead of the thing that starts it.
            if let Some(offer) = match &self.mgr.shop {
                Shop::Open(o) => o.get(idx),
                _ => None,
            }
            .filter(|offer| {
                slot == Some(4) && self.effects.allow(format!("install {}", offer.name))
            }) {
                use flipper_ui::catalogue::{needs, Needs};
                let offers = match &self.mgr.shop {
                    Shop::Open(offers) => offers.as_slice(),
                    _ => &[],
                };
                let mut queue = Vec::new();
                if let Needs::Runtime(runtime) = needs(offer, &self.app_list.apps, offers) {
                    queue.push(runtime.clone());
                }
                queue.push(offer.clone());
                let total: u64 = queue.iter().map(|q| q.size).sum();
                let of = queue.len();
                let first = queue[0].name.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                let root = flipper_ui::app::root();
                std::thread::spawn(move || {
                    for (i, item) in queue.iter().enumerate() {
                        let _ = tx.send(Step::Begin(item.name.clone(), i, of));
                        let mut failed = None;
                        flipper_ui::catalogue::install(item, &root, |p| {
                            match p {
                                flipper_ui::fetch::Progress::Fetching(so_far, all) => {
                                    let _ = tx.send(Step::Fetching(so_far, all));
                                }
                                flipper_ui::fetch::Progress::Failed(e) => failed = Some(e),
                                flipper_ui::fetch::Progress::Ready(_) => {}
                            };
                        });
                        if let Some(e) = failed {
                            let _ = tx.send(Step::Failed(e));
                            return;
                        }
                    }
                    let _ = tx.send(Step::Done);
                });
                eprintln!("apps           installing {first}");
                self.mgr.installing =
                    Some(Installing { name: first.clone(), at: 0, of, so_far: 0, total, rx });
                // The same dialog frame carries the progress, so the
                // question becomes the answer in place rather than
                // closing and reopening under the person's hands.
                self.modal.dialog = Some(Dialog {
                    lines: vec![first, "starting".into()],
                    left: "",
                    right: "",
                    act: DialogAct::None,
                });
            }
        } else if let DialogAct::Uninstall(idx) = d.act {
            // Confirmed, or backed out of: Back leaves the info page up.
            if let Some(app) = self.app_list.apps.get(idx).cloned().filter(|_| slot == Some(4)) {
                // A running app holds its files open and its window on the
                // panel; removing it under itself is not what anyone meant.
                #[cfg(feature = "wayland")]
                let running = self.hosting.wl_apps.iter().any(|a| a.name == app.name);
                #[cfg(not(feature = "wayland"))]
                let running = false;
                if running {
                    self.modal.dialog = Some(Dialog {
                        lines: vec![app.name.clone(), "is running: close it first".into()],
                        left: "Back",
                        right: "",
                        act: DialogAct::None,
                    });
                } else {
                    let removed = if self.effects.allow(format!("uninstall {}", app.name)) {
                        app.uninstall()
                    } else {
                        Ok(())
                    };
                    match removed {
                        Ok(()) => {
                            eprintln!("apps           {} uninstalled", app.name);
                            self.deck.recents.close(&app.name);
                            self.app_list.apps = flipper_ui::bundle::discover_all(&self.app_roots);
                            self.app_list.dirty = true;
                            // The Install tab marks what is already here,
                            // so removing something makes its rows wrong:
                            // the app would still read as installed, with
                            // no way offered to get it back.
                            if let Shop::Open(offers) = &self.mgr.shop {
                                self.mgr.offers = offer_labels(offers, &self.app_roots);
                            }
                            self.mgr.info = None;
                            self.mgr.selected =
                                self.mgr.selected.min((self.app_list.apps.len() as i32 - 1).max(0));
                            self.mgr.scroll = 0;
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
                            // The list it returns to is one row shorter,
                            // which is evidence but not an answer: the
                            // dialog says which app went, then goes.
                            let lines = vec![app.name.clone(), "uninstalled".into()];
                            self.modal.notice = Some((
                                lines.clone(),
                                Instant::now() + Duration::from_millis(timing::NOTICE_MS as u64),
                            ));
                            self.modal.dialog = Some(Dialog {
                                lines,
                                left: "Back",
                                right: "",
                                act: DialogAct::None,
                            });
                        }
                        Err(e) => {
                            eprintln!("apps           {} kept: {e}", app.name);
                            let words: Vec<String> =
                                e.to_string().split(' ').map(str::to_string).collect();
                            let mut lines = vec![app.name.clone()];
                            lines.extend(dialog_wrap(&words));
                            self.modal.dialog = Some(Dialog {
                                lines,
                                left: "Back",
                                right: "",
                                act: DialogAct::None,
                            });
                        }
                    }
                }
            }
        }
    }
}

/// The line under the text field, for whatever the keyboard is collecting.
#[cfg(feature = "device")]
pub(crate) fn kb_warning(
    purpose: &KbFor,
    boot_screen: &crate::screens::BootScreen,
    text: &str,
) -> String {
    match purpose {
        KbFor::Profile(name) => {
            let being = flipper_ui::boot::Profile { name: name.clone(), ..Default::default() };
            let existing = boot_screen.menu.as_ref().map(|m| m.profiles()).unwrap_or(&[]);
            flipper_ui::boot::rename_warning(text, &being, existing)
        }
        KbFor::Passphrase { error, .. } if !error.is_empty() => error.clone(),
        KbFor::Passphrase { .. } => crate::wifi::passphrase_warning(text).into(),
        #[cfg(feature = "wayland")]
        KbFor::App { .. } => String::new(),
    }
}

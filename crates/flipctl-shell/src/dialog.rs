//! Modals and the on-screen keyboard, and wrapping text to fit them.

#[cfg(feature = "device")]
use crate::apps::{Deps, Installing, Shop, Step};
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
use flipper_sys::source::Source;
#[cfg(feature = "device")]
use flipper_ui::theme::timing;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
#[cfg(all(feature = "device", feature = "wayland"))]
use flipper_ui::{PANEL_H, PANEL_W};
#[cfg(feature = "device")]
use flipper_vmodel::keyboard::Asking;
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
#[cfg(any(test, feature = "device"))]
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
#[cfg(feature = "device")]
pub(crate) fn apply_choice(screen: &flipper_ui::ui::Root, choice: &flipper_vmodel::popup::Choice) {
    let v = flipper_vmodel::popup::view(choice);
    let lines = |lines: &[flipper_vmodel::popup::Line]| {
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
    input: &flipper_vmodel::keyboard::TextInput,
    warning: &str,
    cursor_on: bool,
) {
    use flipper_ui::theme::metric::KB_INPUT_PAD;
    use flipper_vmodel::keyboard::{self, Focus};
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
#[cfg(any(test, feature = "device"))]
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
                    let mut shown: usize = lines.iter().map(|l| l.split(' ').count()).sum();
                    let last = lines.last_mut().expect("MAX_LINES > 0");
                    // The summary takes room too: names come off the line until it fits.
                    loop {
                        let said = format!("{last} and {} more", names.len() - shown);
                        match last.rsplit_once(' ') {
                            Some((kept, _)) if TITLE.text_width(&said) > budget => {
                                *last = kept.to_string();
                                shown -= 1;
                            }
                            _ => {
                                *last = said;
                                break;
                            }
                        }
                    }
                    break;
                }
                lines.push(name.clone());
            }
        }
    }
    lines
}

#[cfg(feature = "device")]
pub use flipper_vmodel::dialog::{Dialog, DialogAct, Modal};

/// Who the keyboard is collecting for. Our own screens judge what is typed and
/// take the answer themselves (`keyboard::Asking`); an app gets it over its socket.
#[cfg(feature = "device")]
pub(crate) enum KbFor {
    /// The boot menu's rename.
    Boot,
    /// The Wi-Fi page's passphrase.
    Wifi,
    /// The app in front asked: its name, and its request to answer.
    #[cfg(feature = "wayland")]
    App { name: String, asked: flipper_host::ipc::Pending },
}

/// The on-screen keyboard, and what it is collecting for.
#[cfg(feature = "device")]
pub(crate) struct Keyboard {
    /// The text-input screen, open only while something is being named. It carries
    /// the name it will rename, because the list can be re-read while it is up.
    pub(crate) input: Option<flipper_vmodel::keyboard::TextInput>,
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
#[cfg(feature = "device")]
pub(crate) struct UsbAsk {
    pub(crate) watch: flipper_sys::usb_pd::Watch,
    /// Steers the source while charging; paused while the popup changes the port.
    pub(crate) charging: flipper_sys::charging::Charging,
    /// Read at startup too: a reboot puts the port back on the 5V set, so whatever
    /// is plugged in at boot is asked about again.
    pub(crate) settle: Option<std::time::Instant>,
    pub(crate) asked: bool,
    pub(crate) question: Option<(flipper_vmodel::popup::Choice, flipper_sys::usb_pd::Port)>,
    pub(crate) dirty: bool,
    pub(crate) applying: Option<flipper_sys::job::Job<Result<(), String>>>,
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
            if let Some(port) = flipper_sys::usb_pd::read_port() {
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
                if self.router.at() == Screen::Menu {
                    self.menu.redraw();
                    self.bind_menu();
                }
            }
        }
        if let Some(job) = self.usb.applying.as_ref() {
            match job.poll() {
                flipper_sys::job::Poll::Ready(result) => {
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
                flipper_sys::job::Poll::Pending => {}
                flipper_sys::job::Poll::Lost => self.usb.applying = None,
            }
        }
    }

    /// Put the question up, over whatever is on the panel. Over an app, the app's
    /// last frame goes under the wash and the panel is ours until it is answered.
    pub(crate) fn ask_usb_power(&mut self, port: flipper_sys::usb_pd::Port) {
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
        self.usb.question = Some((flipper_vmodel::usb_power::choice(&port), port));
        self.usb.dirty = true;
    }

    #[cfg(feature = "wayland")]
    /// The keyboard an app asked for, put away: the app gets what was typed, or None
    /// for a cancel, and the panel back with its current frame. Our own screen goes
    /// back to the one it was over, unless something else has changed it since.
    pub(crate) fn app_kb_done(&mut self, typed: Option<String>) {
        if let KbFor::App { name, asked } =
            std::mem::replace(&mut self.keyboard.purpose, KbFor::Boot)
        {
            eprintln!(
                "app            {name} text {}",
                if typed.is_some() { "typed" } else { "cancelled" }
            );
            asked.typed(typed.as_deref());
            self.keyboard.input = None;
            self.press.cancel();
            self.router.close_app_keyboard(&self.screen);
            self.hosting.wl_fresh = true;
            self.window.request_redraw();
        }
    }

    /// The text-input screen, redrawn when its cells moved.
    pub(crate) fn text_input_tick(&mut self) {
        if self.router.at() == Screen::TextInput {
            if let Some(input) = self.keyboard.input.as_mut() {
                let cursor_on = input.cursor_visible();
                if input.animating() || cursor_on != self.keyboard.cursor_shown {
                    self.keyboard.dirty = true;
                }
                if self.keyboard.dirty {
                    self.keyboard.dirty = false;
                    self.keyboard.cursor_shown = cursor_on;
                    let (warning, _) = kb_check(
                        &self.keyboard.purpose,
                        &self.boot_screen,
                        &self.wifi_page,
                        &input.text,
                    );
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
            if self.router.at() != Screen::TextInput {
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
        self.modal.expire(Instant::now(), self.press.showing());
        if let Some(view) = self.modal.view(self.deck.switcher.is_some()) {
            let (icon, title, body) = view.notice.unwrap_or_default();
            self.screen.set_text_page_icon(icon);
            self.screen.set_text_page_title(title.as_str().into());
            self.screen.set_text_page_body(body.as_str().into());
            self.screen.set_modal_lines(crate::detail::strings(&view.lines));
            self.screen.set_modal_left(view.left.into());
            self.screen.set_modal_right(view.right.into());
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
            let (_, saveable) =
                kb_check(&self.keyboard.purpose, &self.boot_screen, &self.wifi_page, &input.text);
            let typed = match input.key(event.key, saveable) {
                Some(flipper_vmodel::keyboard::Exit::Save(text)) => Some(Some(text)),
                Some(flipper_vmodel::keyboard::Exit::Cancel) => Some(None),
                None => None,
            };
            let asker: Option<&mut dyn Asking> = match self.keyboard.purpose {
                KbFor::Boot => self.boot_screen.menu.as_mut().map(|m| m as &mut dyn Asking),
                KbFor::Wifi => Some(&mut self.wifi_page),
                #[cfg(feature = "wayland")]
                KbFor::App { .. } => None,
            };
            if asker.is_some_and(|a| a.edited()) {
                self.keyboard.dirty = true;
            }
            match (typed, &self.keyboard.purpose) {
                (None, _) => self.keyboard.dirty = true,
                // A profile's rename, committed or abandoned: the menu is
                // told either way, since it is showing the name being
                // edited while this is up.
                (Some(text), KbFor::Boot) => {
                    if let Some(menu) = self.boot_screen.menu.as_mut() {
                        menu.typed(text.as_deref());
                        apply_boot(&self.screen, menu);
                    }
                    self.keyboard.input = None;
                    self.press.cancel();
                    self.router.show(&self.screen, Screen::Boot);
                }
                // A passphrase. Joining takes as long as it takes, so the
                // page comes back with the spinner over its list rather
                // than the keyboard sitting there under a wash.
                (Some(text), KbFor::Wifi) => {
                    if let Some(join) = self.wifi_page.typed(text) {
                        self.run(join);
                    }
                    self.wifi_page.redraw();
                    self.keyboard.input = None;
                    self.press.cancel();
                    self.router.show(&self.screen, Screen::Wifi);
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
                let sent = flipper_host::app::turn_key(app.rotate, event.key);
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
            Some(flipper_vmodel::keyboard::Exit::Save(text)) => self.app_kb_done(Some(text)),
            Some(flipper_vmodel::keyboard::Exit::Cancel) => self.app_kb_done(None),
            None => self.keyboard.dirty = true,
        }
        Key::Taken
    }

    /// A dialog owns every key while it is open.
    pub(crate) fn dialog_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let out = self.modal.key(event);
        self.run_all(out);
        Key::Taken
    }

    /// The answer to the USB-C power question, once its button has flashed.
    pub(crate) fn usb_act(
        &mut self,
        slot: Option<usize>,
        choice: flipper_vmodel::popup::Choice,
        port: flipper_sys::usb_pd::Port,
    ) {
        self.usb.dirty = true;
        // The app underneath, if any, takes the panel back with its
        // current frame rather than waiting for its next one.
        #[cfg(feature = "wayland")]
        {
            self.hosting.wl_fresh = true;
        }
        if slot == Some(4) {
            if let Some(pick) = flipper_vmodel::usb_power::pick(&port, choice.selected)
                .filter(|pick| self.effects.allow(format!("usb power {pick:?}")))
            {
                eprintln!("usb power      {pick:?}");
                let charging = self.usb.charging.handle();
                self.usb.applying = Some(flipper_sys::job::Job::once("usb-power", move || {
                    // Past two PD requests, each of which may take 10s.
                    let applied = if charging.pause(Duration::from_secs(25)) {
                        flipper_sys::usb_pd::apply(&port, &pick)
                    } else {
                        Err("the charging policy did not hand the port back".into())
                    };
                    charging.resume();
                    applied
                }));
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
                    self.router.back_from_app(&self.screen);
                }
            }
        } else if d.act == DialogAct::ForceUpdate {
            if matches!(self.detail_page.live, Some(detail::Live::Profile(_)))
                && slot == Some(4)
                && self.effects.allow("forced profile update")
            {
                if let Some(run) = self.detail_page.start_profile_update() {
                    eprintln!("action         forced profile update starting");
                    self.detail_feeds.run(run);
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
                        flipper_sys::simsel::set(card.other())
                    } else {
                        Ok(())
                    };
                    self.detail_feeds.reread();
                    match switched {
                        Ok(()) => {
                            eprintln!("modem          sim {}", card.other().name());
                            m.switched();
                            if let Some(dev) =
                                m.physdev().filter(|_| self.effects.allow("modem reset"))
                            {
                                flipper_sys::modem_manager::reset(&dev);
                            }
                            m.page = flipper_vmodel::modem::Page::Main;
                            self.show_detail();
                        }
                        Err(e) => eprintln!("modem          sim switch: {e}"),
                    }
                    self.detail_page.dirty = true;
                }
            }
        } else if d.act == DialogAct::Rollback {
            if matches!(self.detail_page.live, Some(detail::Live::Profile(_)))
                && slot == Some(4)
                && self.effects.allow("profile rollback")
            {
                if let Some(run) = self.detail_page.start_rollback() {
                    eprintln!("action         profile rollback starting");
                    self.detail_feeds.run(run);
                }
            }
        } else if slot == Some(4) && d.act == DialogAct::ClearAirplane {
            self.net.set_airplane(false);
            if self.effects.allow("modem reset all") {
                flipper_sys::modem_manager::reset_all_after(
                    flipper_sys::modem_manager::RADIO_SETTLE,
                );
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
                use flipper_host::catalogue::{needs, Needs};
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
                let root = flipper_host::app::root();
                let job = flipper_sys::job::Job::stream("app-install", move |tell| {
                    for (i, item) in queue.iter().enumerate() {
                        tell.send(Step::Begin(item.name.clone(), i, of));
                        let mut failed = None;
                        flipper_host::catalogue::install(item, &root, |p| {
                            match p {
                                flipper_sys::fetch::Progress::Fetching(so_far, all) => {
                                    tell.send(Step::Fetching(so_far, all));
                                }
                                flipper_sys::fetch::Progress::Failed(e) => failed = Some(e),
                                flipper_sys::fetch::Progress::Ready(_) => {}
                            };
                        });
                        if let Some(e) = failed {
                            tell.send(Step::Failed(e));
                            return;
                        }
                    }
                    tell.send(Step::Done);
                });
                eprintln!("apps           installing {first}");
                self.installing =
                    Some(Installing { name: first.clone(), at: 0, of, so_far: 0, total, job });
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
                        flipper_host::app::uninstall(&app)
                    } else {
                        Ok(())
                    };
                    match removed {
                        Ok(()) => {
                            eprintln!("apps           {} uninstalled", app.name);
                            self.deck.recents.close(&app.name);
                            self.app_list.apps =
                                flipper_host::bundle::discover_all(&self.app_roots);
                            self.app_list.dirty = true;
                            // The Install tab marks what is already here,
                            // so removing something makes its rows wrong:
                            // the app would still read as installed, with
                            // no way offered to get it back.
                            self.relabel_offers();
                            self.mgr.info = None;
                            self.mgr.selected =
                                self.mgr.selected.min((self.app_list.apps.len() as i32 - 1).max(0));
                            self.mgr.scroll = 0;
                            self.bind_manager();
                            self.router.show(&self.screen, Screen::Manager);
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

/// The line under the text field and whether Save is offered, as whoever asked
/// judges `text`. An app judges its own, after it gets it.
#[cfg(feature = "device")]
pub(crate) fn kb_check(
    purpose: &KbFor,
    boot_screen: &crate::screens::BootScreen,
    wifi_page: &flipper_vmodel::wifi_page::Page,
    text: &str,
) -> (String, bool) {
    let asker: Option<&dyn Asking> = match purpose {
        KbFor::Boot => boot_screen.menu.as_ref().map(|m| m as &dyn Asking),
        KbFor::Wifi => Some(wifi_page),
        #[cfg(feature = "wayland")]
        KbFor::App { .. } => None,
    };
    asker.map_or((String::new(), true), |a| (a.warning(text), a.saveable(text)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_ui::font::TITLE;

    #[test]
    fn a_log_line_wraps_to_the_screen_and_loses_nothing() {
        let budget = flipper_ui::theme::PANEL_W - 2 * flipper_ui::theme::metric::MARGIN_H as u16;
        let line =
            format!("Unpacking {} over the old one", "libsomething-very-long-name".repeat(4));
        let out = wrap_log(&line);
        assert!(out.len() > 1);
        assert!(out.iter().all(|l| TITLE.text_width(l) <= budget), "{out:?}");
        let words: String = line.split_whitespace().collect();
        assert_eq!(out.concat().replace(' ', ""), words);
        assert_eq!(wrap_log(""), [""]);
    }

    #[test]
    fn package_names_fit_the_dialog() {
        let names: Vec<String> = (0..40).map(|i| format!("libpackage{i}")).collect();
        let lines = dialog_wrap(&names);
        assert!(lines.len() <= 3);
        for line in &lines {
            assert!(TITLE.text_width(line) <= DIALOG_TEXT_W as u16, "{line:?} overflows");
        }
        let last = lines.last().unwrap();
        let more: usize = last.rsplit(' ').nth(1).unwrap().parse().unwrap();
        let shown: usize = lines.iter().map(|l| l.split(' ').count()).sum::<usize>() - 3;
        assert_eq!(shown + more, names.len(), "{lines:?}");
        let few = dialog_wrap(&["curl".into(), "jq".into()]);
        assert_eq!(few, ["curl jq"]);
    }
}

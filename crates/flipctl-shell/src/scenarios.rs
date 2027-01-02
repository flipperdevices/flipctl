//! The shell driven a turn at a time, as the loop drives it, with keys handed in and
//! nothing reaching the machine: what a press does to the screens, and what it asks
//! the machine for.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use flipper_ui::ui::Screen;
use flipper_ui::{FlipperKey, KeyEvent};

use crate::menu;
use crate::panel::{Shell, PACE};
use crate::turn::{End, Loop};

mod overlap;

/// Debug Mode is held for the whole process, and it changes which rows the menus
/// have, so one scenario runs at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Turns to wait for something before giving up on it.
const PATIENCE: usize = 50;

struct Run {
    shell: Shell,
    lp: Loop,
    _alone: MutexGuard<'static, ()>,
}

impl Run {
    fn new() -> Self {
        Self::with_roots(Vec::new())
    }

    fn with_roots(roots: Vec<std::path::PathBuf>) -> Self {
        let alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        flipper_sys::settings::hold_debug_mode(false);
        let mut run = Self { shell: Shell::for_test(roots), lp: Loop::for_test(), _alone: alone };
        run.turn();
        run
    }

    fn turn(&mut self) {
        let end = self.shell.turn(&mut self.lp).expect("a turn");
        assert_ne!(end, End::Done);
    }

    /// Down and up, then turns until the press has flashed and done what it does.
    fn press(&mut self, key: FlipperKey) {
        self.lp.pending_input.push(KeyEvent { key, down: true });
        self.lp.pending_input.push(KeyEvent { key, down: false });
        self.turn();
        self.settle();
    }

    /// Turns until no press is showing, paced as the loop paces them: a flash that
    /// draws nothing acts at its deadline rather than on a frame.
    fn settle(&mut self) {
        for _ in 0..PATIENCE {
            if !self.shell.press.showing() {
                return;
            }
            std::thread::sleep(PACE);
            self.turn();
        }
        panic!("a press was still flashing after {PATIENCE} turns");
    }

    /// Turns until `done` holds, sleeping a little between them for the threads a
    /// press started.
    fn until(&mut self, what: &str, done: impl Fn(&Shell) -> bool) {
        for _ in 0..PATIENCE {
            if done(&self.shell) {
                return;
            }
            std::thread::sleep(PACE);
            self.turn();
        }
        panic!("{what} never happened");
    }

    fn screen(&self) -> Screen {
        self.shell.router.at()
    }

    fn depth(&self) -> usize {
        self.shell.menu.stack.len()
    }

    /// The label of the selected row in the open menu.
    fn selected(&self) -> &'static str {
        let m = self.shell.machine;
        menu::label(self.shell.menu.row(&m).unwrap(), &m)
    }

    /// Down until the row called `label` is selected.
    fn select(&mut self, label: &str) {
        let count = self.shell.menu.rows(&self.shell.machine).len();
        for _ in 0..count {
            if self.selected() == label {
                return;
            }
            self.press(FlipperKey::Down);
        }
        panic!("no row {label:?} in this menu");
    }

    /// From the home screen, Ok into the menu and down the rows called `path`.
    fn open(&mut self, path: &[&str]) {
        self.press(FlipperKey::Ok);
        assert_eq!(self.screen(), Screen::Menu);
        for label in path {
            self.select(label);
            self.press(FlipperKey::Ok);
        }
    }

    /// Down the app list until the app called `name` is selected.
    #[cfg(feature = "wayland")]
    fn select_app(&mut self, name: &str) {
        for _ in 0..PATIENCE {
            let rows = crate::apps::app_rows(&self.shell.app_list.apps, &self.shell.app_list.path);
            let at = rows.get(self.shell.app_list.selected as usize);
            if matches!(at, Some(crate::apps::AppRow::App(i)) if self.shell.app_list.apps[*i].name == name)
            {
                return;
            }
            self.press(FlipperKey::Down);
        }
        panic!("no app {name:?} in the list");
    }

    fn done(&self) -> &[String] {
        self.shell.effects.done()
    }
}

/// Whether a wait on the turn's descriptors runs its full time.
fn quiet(lp: &Loop) -> bool {
    let wait = Duration::from_millis(50);
    let t = std::time::Instant::now();
    flipper_sys::wake::wait(&lp.keys, Some(wait));
    t.elapsed() >= wait
}

#[test]
fn news_ends_the_wait_until_a_turn_takes_it() {
    let mut run = Run::new();
    assert!(quiet(&run.lp), "nothing to wake for");
    run.shell.net.set_airplane(true);
    assert!(!quiet(&run.lp), "the radios moving ends the wait");
    run.turn();
    assert!(quiet(&run.lp), "and the turn that took it ends that");
    assert!(run.shell.net_now.airplane);
}

/// A still screen sleeps until something is due, and one with a press or the deck on
/// it keeps the pace.
#[test]
fn the_loop_rests_only_while_nothing_moves() {
    let mut run = Run::new();
    let rest = |run: &mut Run| {
        run.lp.stirred = std::time::Instant::now() - Duration::from_secs(1);
        run.shell.usb.settle = None;
        run.shell.rest(&run.lp)
    };
    assert_eq!(rest(&mut run), crate::panel::HOUSEKEEPING, "a still home screen");
    run.lp.stirred = std::time::Instant::now();
    assert_eq!(run.shell.rest(&run.lp), PACE, "just after a press or news");

    run.press(FlipperKey::Ok);
    assert_eq!(run.screen(), Screen::Menu);
    run.turn();
    let icon = Duration::from_millis(flipper_ui::theme::timing::ICON_FRAME_MS as u64);
    let menu = rest(&mut run);
    assert!(menu > PACE && menu <= icon, "a menu waits for its icon, not {menu:?}");

    run.lp.pending_input.push(KeyEvent { key: FlipperKey::Ok, down: true });
    run.turn();
    assert!(run.shell.press.showing());
    assert_eq!(rest(&mut run), PACE, "a press is flashing");
    run.settle();

    run.press(FlipperKey::AppSwitch);
    assert_eq!(rest(&mut run), PACE, "the deck moves");
}

#[test]
fn the_shell_starts_on_the_home_screen_and_ok_opens_the_menu() {
    let mut run = Run::new();
    assert_eq!(run.screen(), Screen::Idle);
    run.press(FlipperKey::Ok);
    assert_eq!(run.screen(), Screen::Menu);
    assert_eq!(run.depth(), 1);
}

#[test]
fn a_press_acts_only_once_its_flash_has_been_drawn() {
    let mut run = Run::new();
    run.open(&[]);
    run.select("Network");
    run.lp.pending_input.push(KeyEvent { key: FlipperKey::Ok, down: true });
    run.turn();
    assert!(run.shell.press.showing(), "the press is flashing");
    assert_eq!(run.depth(), 1, "and has not acted yet");
    run.settle();
    assert_eq!(run.depth(), 2);
    assert_eq!(run.shell.menu.menu().title, "Network");
}

#[test]
fn back_goes_up_one_level() {
    let mut run = Run::new();
    run.open(&["Settings", "System"]);
    assert_eq!(run.depth(), 3);
    run.press(FlipperKey::Back);
    assert_eq!(run.depth(), 2);
    assert_eq!(run.screen(), Screen::Menu);
    run.press(FlipperKey::Back);
    assert_eq!(run.depth(), 1);
}

#[test]
fn esc_goes_home_from_any_depth() {
    let mut run = Run::new();
    run.open(&["Settings", "System"]);
    run.press(FlipperKey::Escape);
    assert_eq!(run.screen(), Screen::Idle);
    assert_eq!(run.depth(), 1);
}

#[test]
fn reboot_appears_in_debug_mode_and_is_asked_for_not_done() {
    let mut run = Run::new();
    run.open(&["Settings", "System"]);
    let m = run.shell.machine;
    assert!(!run.shell.menu.rows(&m).iter().any(|r| menu::label(r, &m) == "Reboot"));
    run.select("Debug Mode");
    run.press(FlipperKey::Ok);
    assert!(flipper_sys::settings::debug_mode(), "the row flipped the mode");
    run.select("Reboot");
    run.press(FlipperKey::Ok);
    assert_eq!(run.done(), ["save debug mode true", "reboot"]);
}

#[test]
fn airplane_mode_flips_in_place_without_a_flash() {
    let mut run = Run::new();
    run.open(&["Network"]);
    run.select("Airplane Mode");
    let before = run.shell.net_now.airplane;
    run.lp.pending_input.push(KeyEvent { key: FlipperKey::Ok, down: true });
    run.turn();
    assert!(!run.shell.press.showing(), "a toggle does not flash");
    assert_ne!(run.shell.net_now.airplane, before);
    assert_eq!(run.depth(), 2, "and stays on its menu");
}

#[test]
fn the_deck_takes_every_press_while_it_is_open() {
    let mut run = Run::new();
    run.open(&["Network"]);
    let selected = run.shell.menu.selected;
    run.press(FlipperKey::AppSwitch);
    assert!(run.shell.deck.switcher.is_some(), "Tab opened the deck");
    run.press(FlipperKey::Down);
    assert_eq!(run.shell.menu.selected, selected, "the menu under it did not move");
    run.press(FlipperKey::Back);
    run.until("the deck closing", |s| s.deck.switcher.is_none());
    assert_eq!(run.screen(), Screen::Menu);
    assert_eq!(run.depth(), 2);
}

#[cfg(feature = "wayland")]
#[test]
fn an_apps_list_with_nothing_in_it_opens_and_closes() {
    let mut run = Run::new();
    run.open(&["Apps"]);
    assert_eq!(run.screen(), Screen::Apps);
    run.press(FlipperKey::Back);
    assert_eq!(run.screen(), Screen::Menu);
    assert!(run.done().is_empty());
}

/// A folder of apps for one scenario, gone when it is dropped.
#[cfg(feature = "wayland")]
struct Apps(std::path::PathBuf);

#[cfg(feature = "wayland")]
impl Apps {
    /// `files` as `(name, text)`.
    fn new(scenario: &str, files: &[(&str, &str)]) -> Self {
        let dir =
            std::env::temp_dir().join(format!("flipctl-shell-{scenario}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("an app folder");
        for (name, text) in files {
            std::fs::write(dir.join(name), text).expect("an app");
        }
        Self(dir)
    }
}

#[cfg(feature = "wayland")]
impl Drop for Apps {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(feature = "wayland")]
const CLOCK: (&str, &str) =
    ("clock.fap.sh", "#!/bin/sh\n# /// flipctl\n# name = \"Clock\"\n# ///\nsleep 1\n");

#[cfg(feature = "wayland")]
#[test]
fn an_app_whose_runtime_is_missing_says_so_and_starts_nothing() {
    let apps = Apps::new("refused", &[CLOCK]);
    let mut run = Run::with_roots(vec![apps.0.clone()]);
    run.open(&["Apps"]);
    assert_eq!(run.shell.app_list.apps.len(), 1, "the clock was found");
    run.press(FlipperKey::Ok);
    let said = run.shell.modal.dialog.as_ref().expect("a dialog").lines.join(" ");
    assert!(said.contains("needs the sh runtime"), "{said}");
    assert!(run.done().is_empty());
}

/// The runtime the clock is run through.
#[cfg(feature = "wayland")]
const SHELL: (&str, &str) =
    ("shell.fap.sh", "#!/bin/sh\n# /// flipctl\n# name = \"Shell\"\n# provides = \"sh\"\n# ///\n");

#[cfg(feature = "wayland")]
#[test]
fn an_app_is_started_from_its_row() {
    let apps = Apps::new("started", &[CLOCK, SHELL]);
    let mut run = Run::with_roots(vec![apps.0.clone()]);
    run.open(&["Apps"]);
    let names: Vec<_> = run.shell.app_list.apps.iter().map(|a| a.name.as_str()).collect();
    assert!(names.contains(&"Clock"), "{names:?}");
    run.select_app("Clock");
    run.press(FlipperKey::Ok);
    run.until("the start", |s| !s.effects.done().is_empty());
    assert_eq!(run.done(), ["start Clock"]);
}

/// The deck open over the Apps list with one app in the background, at rest.
#[cfg(feature = "wayland")]
fn deck_over_a_background_app(run: &mut Run) {
    run.open(&["Apps"]);
    run.shell.deck.recents.open("Hello World", flipper_vmodel::switcher::Kind::App);
    run.press(FlipperKey::AppSwitch);
    run.until("the deck at rest", |s| s.deck.switcher.as_ref().is_some_and(|sw| !sw.animating()));
    assert_eq!(run.screen(), Screen::Switcher);
}

/// An app started from outside the deck while it is open, as the browser page and a
/// desktop start one, puts the deck away: left open, it took the next Esc as Kill
/// for the card it still had.
#[cfg(feature = "wayland")]
#[test]
fn an_app_started_from_outside_closes_the_deck() {
    let apps = Apps::new("outside", &[CLOCK, SHELL]);
    let mut run = Run::with_roots(vec![apps.0.clone()]);
    deck_over_a_background_app(&mut run);
    let at = run.shell.app_list.apps.iter().position(|a| a.name == "Clock").expect("the clock");
    assert!(run.shell.begin_app(at as i32));
    assert_eq!(run.done(), ["start Clock"]);
    assert!(run.shell.deck.switcher.is_none(), "the deck was left open");
    assert_eq!(run.screen(), Screen::Apps);
    run.press(FlipperKey::Escape);
    assert!(run.shell.deck.recents.kind("Hello World").is_some(), "the Esc killed a card");
}

/// A deck that something else has covered takes no keys.
#[cfg(feature = "wayland")]
#[test]
fn a_deck_not_on_screen_takes_no_keys() {
    let mut run = Run::new();
    deck_over_a_background_app(&mut run);
    run.shell.router.show(&run.shell.screen, Screen::Apps);
    run.press(FlipperKey::Escape);
    assert!(run.shell.deck.switcher.is_none());
    assert!(run.shell.deck.recents.kind("Hello World").is_some(), "the Esc killed a card");
}

/// Each overlay goes back to what it covered: the deck to the screen under it, or to
/// the list while a question waits; a card chosen there makes that screen where the
/// app's Back goes; and an app's keyboard to the screen it went up over.
#[cfg(feature = "wayland")]
#[test]
fn every_overlay_goes_back_to_what_it_covered() {
    let mut run = Run::new();
    let s = &mut run.shell;
    s.router.show(&s.screen, Screen::Manager);
    s.router.launching_from(Screen::Manager);

    s.router.open_deck(&s.screen);
    assert_eq!(s.router.at(), Screen::Switcher);
    s.router.close_deck(&s.screen, false);
    assert_eq!(s.router.at(), Screen::Manager);

    s.router.open_deck(&s.screen);
    s.router.close_deck(&s.screen, true);
    assert_eq!(s.router.at(), Screen::Apps, "a waiting question did not come back");

    s.router.show(&s.screen, Screen::Detail);
    s.router.open_deck(&s.screen);
    s.router.front_from_deck(&s.screen);
    assert_eq!(s.router.at(), Screen::Detail);
    assert_eq!(s.router.app_from(), Screen::Detail);
    s.router.back_from_app(&s.screen);
    assert_eq!(s.router.at(), Screen::Detail);

    s.router.show(&s.screen, Screen::Wifi);
    s.router.open_app_keyboard(&s.screen);
    assert_eq!(s.router.at(), Screen::TextInput);
    s.router.close_app_keyboard(&s.screen);
    assert_eq!(s.router.at(), Screen::Wifi);
    // Something else moved the screen meanwhile: closing leaves it there.
    s.router.open_app_keyboard(&s.screen);
    s.router.show(&s.screen, Screen::Menu);
    s.router.close_app_keyboard(&s.screen);
    assert_eq!(s.router.at(), Screen::Menu);
}

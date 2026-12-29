//! UI Catalog: a menu of the guide's components, each opened on the real screen.
//! Copied from ui/tools/catalog/template/ by ui/tools/catalog. Edit it there.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use flipctl_app::theme::{count, timing};
use flipctl_app::Key;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

slint::include_modules!();
include!("components_catalog.rs");

const ROWS: usize = count::LIST_VISIBLE_ROWS as usize;

#[derive(Default)]
struct State {
    /// The row under the cursor and the first row shown, in the categories and in a category.
    cursor: [(usize, usize); 2],
    category: Option<usize>,
    component: Option<i32>,
}

impl State {
    fn rows(&self) -> Vec<&'static str> {
        match self.category {
            None => MENU.iter().map(|(name, _)| *name).collect(),
            Some(c) => MENU[c].1.iter().map(|(name, ..)| *name).collect(),
        }
    }

    /// "> Buttons > SoftKeyButton > Demo"
    fn path(&self) -> String {
        let Some(c) = self.category else { return String::new() };
        let (category, components) = MENU[c];
        match components.iter().find(|(_, number, _)| Some(*number) == self.component) {
            None => format!("> {category}"),
            Some((name, _, demo)) => {
                format!("> {category} > {name} > {}", if *demo { "Demo" } else { "Example" })
            }
        }
    }

    fn level(&self) -> usize {
        usize::from(self.category.is_some())
    }

    /// Whether the key was used. Back on the first menu is not, so it leaves the app.
    fn key(&mut self, key: Key) -> bool {
        let (rows, level) = (self.rows().len(), self.level());
        let (row, top) = &mut self.cursor[level];
        match key {
            Key::Back if self.component.is_some() => self.component = None,
            Key::Back if self.category.is_some() => self.category = None,
            // Every other key is for the component
            _ if self.component.is_some() => return true,
            Key::Up => *row = (*row + rows - 1) % rows,
            Key::Down => *row = (*row + 1) % rows,
            Key::Ok => match self.category {
                None => {
                    self.category = Some(*row);
                    self.cursor[1] = (0, 0);
                    return true;
                }
                Some(c) => self.component = Some(MENU[c].1[*row].1),
            },
            _ => return false,
        }
        *top = (*top).clamp((*row + 1).saturating_sub(ROWS), *row);
        true
    }

    fn show(&self, ui: &Catalog) {
        let items: Vec<_> = self
            .rows()
            .iter()
            .map(|name| ListItem { label: (*name).into(), frames: 1, ..Default::default() })
            .collect();
        let (row, top) = self.cursor[self.level()];
        ui.set_items(ModelRc::new(VecModel::from(items)));
        ui.set_selected(row as i32);
        ui.set_scroll(top as i32);
        ui.set_path(self.path().into());
        ui.set_shown(self.component.unwrap_or(-1));
        // No soft keys: the catalog has no dialog to cancel, Back leaves it
        let buttons = ["", "", "", "", ""].map(SharedString::from);
        ui.set_buttons(ModelRc::new(VecModel::from(buttons.to_vec())));
    }
}

/// A quick tap is still shown as held for this long, so that the press is seen.
const MIN_HOLD: Duration = Duration::from_millis(80);

/// The name a component knows a key by.
fn name(key: Key) -> &'static str {
    match key {
        Key::Up => "up",
        Key::Down => "down",
        Key::Left => "left",
        Key::Right => "right",
        Key::Ok => "ok",
        Key::Escape => "esc",
        Key::View => "view",
        Key::Power => "power",
        Key::Edit => "edit",
        Key::Run => "run",
        Key::Ptt => "ptt",
        Key::Back => "",
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = Catalog::new()?;
    let state = Rc::new(RefCell::new(State::default()));
    state.borrow().show(&ui);

    let (weak, flashing) = (ui.as_weak(), Rc::new(Cell::new(false)));
    // The key the component is shown as held, and since when
    let held = Rc::new(Cell::new(None::<(Key, Instant)>));
    let (release_weak, release_held) = (ui.as_weak(), held.clone());
    let pressed = move |key| {
        let Some(ui) = weak.upgrade() else { return false };
        if flashing.get() {
            return true;
        }
        // The row is shown pressed before it opens
        if key == Key::Ok && state.borrow().component.is_none() {
            flashing.set(true);
            ui.set_pressed(true);
            let (weak, state, flashing) = (weak.clone(), state.clone(), flashing.clone());
            let flash = Duration::from_millis(timing::PRESS_FLASH_MS as u64);
            slint::Timer::single_shot(flash, move || {
                flashing.set(false);
                let Some(ui) = weak.upgrade() else { return };
                ui.set_pressed(false);
                state.borrow_mut().key(Key::Ok);
                state.borrow().show(&ui);
            });
            return true;
        }
        let in_component = state.borrow().component.is_some();
        let used = state.borrow_mut().key(key);
        if !in_component {
            state.borrow().show(&ui);
        } else if key == Key::Back {
            held.set(None);
            ui.set_held_key("".into());
            state.borrow().show(&ui);
        } else if held.get().map(|(k, _)| k) != Some(key) {
            held.set(Some((key, Instant::now())));
            ui.set_held_key(name(key).into());
        }
        used
    };
    let released = move |key| {
        let Some((down, since)) = release_held.get().filter(|(k, _)| *k == key) else { return };
        let (weak, held) = (release_weak.clone(), release_held.clone());
        slint::Timer::single_shot(MIN_HOLD.saturating_sub(since.elapsed()), move || {
            if held.get() == Some((down, since)) {
                held.set(None);
                if let Some(ui) = weak.upgrade() {
                    ui.set_held_key("".into());
                }
            }
        });
    };
    let _keys = flipctl_app::attach!(&ui, PanelStatus, AppKeys, pressed, released);
    ui.run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipctl_app::render;

    /// Walks the whole menu with the keys. The screens are left in target/screens/.
    #[test]
    fn every_component_opens() {
        let window = render::panel();
        let ui = Catalog::new().unwrap();
        ui.show().unwrap();
        let mut state = State::default();
        let frame = || {
            ui.window().request_redraw();
            render::frame(&window)
        };
        let shot = |state: &State, name: &str| {
            state.show(&ui);
            let frame = frame();
            render::save(format!("target/screens/{name}.png").as_ref(), &frame);
            frame
        };

        let blank = {
            state.component = Some(i32::MAX);
            let frame = shot(&state, "blank");
            state.component = None;
            frame
        };
        shot(&state, "menu");
        for (category, components) in MENU {
            assert!(state.key(Key::Ok));
            shot(&state, category);
            for (name, ..) in *components {
                assert!(state.key(Key::Ok));
                assert_ne!(shot(&state, name), blank, "{name} draws nothing");
                for key in ["up", "down", "left", "right", "ok", "esc", "view", "power", "edit", "run", "ptt"] {
                    let before = frame();
                    ui.set_held_key(key.into());
                    let held = frame();
                    ui.set_held_key("".into());
                    let after = frame();
                    for (frame, when) in [(&held, "held"), (&after, "after")] {
                        if *frame != before {
                            render::save(format!("target/screens/{name}_{key}_{when}.png").as_ref(), frame);
                        }
                    }
                }
                assert!(state.key(Key::Back));
                assert!(state.key(Key::Down));
            }
            assert!(state.key(Key::Back));
            assert!(state.key(Key::Down));
        }
        assert!(!state.key(Key::Back), "Back on the first menu leaves the app");
    }
}

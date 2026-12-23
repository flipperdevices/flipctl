//! The dialog over a screen: what it says, its two buttons, and what a key on it
//! asks for. What its answer does is the shell's.

use std::time::Instant;

use crate::screen::Outcome;
use flipper_gfx::key::{FlipperKey, KeyEvent};

/// The blocking dialog, when one is open. `right` is what the run key does; the
/// left key always just closes.
#[derive(Debug)]
pub struct Dialog {
    pub lines: Vec<String>,
    pub left: &'static str,
    pub right: &'static str,
    pub act: DialogAct,
}

/// What the dialog's right button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogAct {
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

/// A dialog as it was handed to the window: its lines and its two buttons.
pub type Shown = (Vec<String>, &'static str, &'static str);

/// What the window shows of the dialog, when that changed.
#[derive(Debug, PartialEq, Eq)]
pub struct DialogView {
    /// A notice draws as a page of its own: its icon, title and body.
    pub notice: Option<(i32, String, String)>,
    /// Any other dialog's lines, over the screen.
    pub lines: Vec<String>,
    pub left: &'static str,
    pub right: &'static str,
}

/// The dialog over the screen, if any, and what was last handed to the window.
#[derive(Default)]
pub struct Modal {
    pub dialog: Option<Dialog>,
    /// A dialog that only reports, and when it closes by itself: the lines it was
    /// opened with, so a different dialog shown since is never the one closed.
    pub notice: Option<(Vec<String>, Instant)>,
    /// The dialog as it was last handed over, plus whether anything is covering
    /// it: the switcher's cards, or an app in front. Both hide the question
    /// without answering it, and uncovering has to bring it back.
    shown: (bool, Option<Shown>),
}

impl Modal {
    /// A dialog owns every key while it is open, exactly as the prototype's
    /// modal does: `handleInput` returns before the scene sees anything. Both
    /// buttons flash before acting.
    pub fn key(&self, event: KeyEvent) -> Vec<Outcome> {
        let Some(d) = self.dialog.as_ref() else { return Vec::new() };
        let close = Outcome::FlashButton(FlipperKey::Escape, 0);
        match event.key {
            // Not with no button to say so: that is a download showing its
            // progress, and it is still running.
            FlipperKey::Escape | FlipperKey::Back
                if !d.left.is_empty() || matches!(d.act, DialogAct::Notice(_)) =>
            {
                vec![close]
            }
            FlipperKey::Ok | FlipperKey::Run if !d.right.is_empty() => {
                vec![Outcome::FlashButton(FlipperKey::Run, 4)]
            }
            // A dialog with one button is telling you something rather than
            // asking, and Ok is the key a person reaches for to say they have
            // read it. It acts on the only button there is.
            //
            // A dialog with no buttons at all is not one of those: a download
            // reports its progress in this frame, and Ok there would dismiss the
            // transfer's own display while it ran.
            FlipperKey::Ok if !d.left.is_empty() => vec![close],
            _ => Vec::new(),
        }
    }

    /// A notice whose time is up closes, though not while one of its buttons is
    /// `flashing`: that press would then land on the screen underneath once the
    /// dialog had gone.
    pub fn expire(&mut self, now: Instant, flashing: bool) {
        if flashing || !self.notice.as_ref().is_some_and(|(_, until)| now >= *until) {
            return;
        }
        if let Some((lines, _)) = self.notice.take() {
            if self.dialog.as_ref().is_some_and(|d| d.lines == lines) {
                self.dialog = None;
            }
        }
    }

    /// What the window should show, when it differs from what it was last
    /// given. `covered` while the switcher's cards are over it: a dialog does not
    /// draw over the cards, and closing the switcher has to put it back.
    ///
    /// Only on a change: handing Slint a freshly built model is a change even
    /// when its contents are identical, so doing this every turn marked the
    /// whole window dirty every turn and the panel repainted forever.
    pub fn view(&mut self, covered: bool) -> Option<DialogView> {
        let key = (
            covered,
            self.dialog.as_ref().filter(|_| !covered).map(|d| (d.lines.clone(), d.left, d.right)),
        );
        if key == self.shown {
            return None;
        }
        self.shown = key;
        let open = self.dialog.as_ref();
        let notice = open.filter(|d| !covered && matches!(d.act, DialogAct::Notice(_)));
        Some(DialogView {
            notice: notice.map(|d| {
                let DialogAct::Notice(icon) = d.act else { unreachable!() };
                (icon, d.lines[0].clone(), d.lines.get(1).cloned().unwrap_or_default())
            }),
            lines: open
                .filter(|d| !covered && !matches!(d.act, DialogAct::Notice(_)))
                .map(|d| d.lines.clone())
                .unwrap_or_default(),
            left: open.map_or("", |d| d.left),
            right: open.map_or("", |d| d.right),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn press(key: FlipperKey) -> KeyEvent {
        KeyEvent { key, down: true }
    }

    fn ask(left: &'static str, right: &'static str, act: DialogAct) -> Modal {
        Modal {
            dialog: Some(Dialog { lines: vec!["Sure?".into()], left, right, act }),
            ..Default::default()
        }
    }

    #[test]
    fn a_question_has_two_answers() {
        let m = ask("Back", "Install", DialogAct::Install(0));
        assert_eq!(
            m.key(press(FlipperKey::Back)),
            vec![Outcome::FlashButton(FlipperKey::Escape, 0)]
        );
        assert_eq!(m.key(press(FlipperKey::Ok)), vec![Outcome::FlashButton(FlipperKey::Run, 4)]);
    }

    #[test]
    fn ok_reads_a_one_button_dialog_and_nothing_stops_a_download() {
        let told = ask("Back", "", DialogAct::None);
        assert_eq!(
            told.key(press(FlipperKey::Ok)),
            vec![Outcome::FlashButton(FlipperKey::Escape, 0)]
        );
        let fetching = ask("", "", DialogAct::None);
        assert!(fetching.key(press(FlipperKey::Ok)).is_empty());
        assert!(fetching.key(press(FlipperKey::Back)).is_empty());
        let notice = ask("", "", DialogAct::Notice(12));
        assert_eq!(notice.key(press(FlipperKey::Back)).len(), 1);
    }

    #[test]
    fn a_notice_goes_by_itself_but_not_mid_flash() {
        let mut m = ask("", "", DialogAct::Notice(12));
        let now = Instant::now();
        m.notice = Some((vec!["Sure?".into()], now));
        m.expire(now, true);
        assert!(m.dialog.is_some());
        m.expire(now + Duration::from_millis(1), false);
        assert!(m.dialog.is_none() && m.notice.is_none());
    }

    #[test]
    fn the_view_changes_only_when_the_dialog_or_its_cover_does() {
        let mut m = ask("", "", DialogAct::Notice(12));
        let shown = m.view(false).unwrap();
        assert_eq!(shown.notice, Some((12, "Sure?".into(), String::new())));
        assert!(m.view(false).is_none());
        assert_eq!(m.view(true).unwrap().notice, None);
        assert!(m.view(false).is_some());
    }
}

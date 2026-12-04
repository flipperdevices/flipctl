//! Motion between frames. Layout stays stateless: an [`Animator`] compares
//! each new frame of one display with the last and says where things are
//! *on the way* there. Focus keys are stable across re-layouts, which is
//! what makes the selection outline glide instead of jump.

use flipctl_contract::layout::{Frame, ItemKind, Rect};
use flipctl_contract::SoftkeyRole;

/// How long the selection outline takes to reach a new row.
pub const FOCUS_MS: f64 = 110.0;
/// How long the body takes to scroll.
pub const SCROLL_MS: f64 = 150.0;
/// How long a pressed item stays inverted before its action runs.
pub const PRESS_MS: f64 = 120.0;

/// Something drawn inverted because it was just pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// The focused item (OK).
    Focus,
    Softkey(SoftkeyRole),
}

/// One moment of motion, for [`crate::paint_at`].
#[derive(Clone, Debug, Default)]
pub struct Anim {
    pub now_ms: f64,
    /// Where the selection outline is now, in screen units.
    pub focus_rect: Option<Rect>,
    /// When the focused item got focus; its icon plays from then.
    pub focus_since_ms: f64,
    /// How far body content is drawn below its final place while scrolling.
    pub scroll_shift: f32,
    pub pressed: Option<Press>,
    /// A message box over the screen.
    pub toast: Option<String>,
}

/// Motion state for one display.
#[derive(Clone, Debug, Default)]
pub struct Animator {
    screen: Option<String>,
    focus_key: Option<String>,
    /// Selection outline in content coordinates (unscrolled).
    from: Rect,
    to: Rect,
    start: f64,
    focus_since: f64,
    scroll_from: f32,
    scroll_to: f32,
    scroll_start: f64,
    press: Option<(Press, f64)>,
}

fn lerp(a: f32, b: f32, t: f64) -> f32 {
    a + (b - a) * t as f32
}

fn lerp_rect(a: Rect, b: Rect, t: f64) -> Rect {
    // Interpolate edges, not position and size, so the far edge does not
    // jitter from rounding.
    let (l, r) = (lerp(a.x, b.x, t).round(), lerp(a.right(), b.right(), t).round());
    let (tp, bt) = (lerp(a.y, b.y, t).round(), lerp(a.bottom(), b.bottom(), t).round());
    Rect::new(l, tp, r - l, bt - tp)
}

impl Animator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Flashes `p` from `now_ms`.
    pub fn press(&mut self, p: Press, now_ms: f64) {
        self.press = Some((p, now_ms + PRESS_MS));
    }

    /// Whether a press flash is still showing.
    pub fn pressing(&self, now_ms: f64) -> bool {
        self.press.is_some_and(|(_, until)| now_ms < until)
    }

    /// Compares `frame` with the previous one. `screen` identifies the
    /// screen shown (a new screen snaps instead of gliding).
    pub fn frame(&mut self, screen: &str, frame: &Frame, now_ms: f64) -> Anim {
        let scroll = frame
            .items
            .iter()
            .find_map(|i| match i.kind {
                ItemKind::Scrollbar { offset, .. } => Some(offset),
                _ => None,
            })
            .unwrap_or(0.0);
        let focused = frame.focused.map(|i| &frame.focus_order[i]);
        let target = focused.map(|f| Rect { y: f.rect.y + scroll, ..f.rect });
        let key = focused.map(|f| f.key.clone());
        let shown_scroll = self.scroll_at(now_ms);
        if self.screen.as_deref() != Some(screen) {
            self.screen = Some(screen.to_string());
            self.scroll_from = scroll;
            self.scroll_to = scroll;
            self.focus_key = key;
            self.focus_since = now_ms;
            if let Some(t) = target {
                (self.from, self.to) = (t, t);
            }
            self.start = f64::MIN;
        } else {
            if scroll != self.scroll_to {
                self.scroll_from = shown_scroll;
                self.scroll_to = scroll;
                self.scroll_start = now_ms;
            }
            if let Some(t) = target {
                if key != self.focus_key {
                    self.from = if self.focus_key.is_some() { self.rect_at(now_ms) } else { t };
                    self.start = now_ms;
                    self.focus_since = now_ms;
                    self.focus_key = key;
                } else if t != self.to && now_ms - self.start >= FOCUS_MS {
                    self.from = t;
                }
                self.to = t;
            } else {
                self.focus_key = None;
            }
        }
        let s = self.scroll_at(now_ms);
        let focus_rect = self.focus_key.as_ref().map(|_| {
            let r = self.rect_at(now_ms);
            Rect { y: r.y - s, ..r }
        });
        Anim {
            now_ms,
            focus_rect,
            focus_since_ms: self.focus_since,
            scroll_shift: self.scroll_to - s,
            pressed: self.press.filter(|(_, until)| now_ms < *until).map(|(p, _)| p),
            toast: None,
        }
    }

    fn rect_at(&self, now_ms: f64) -> Rect {
        let t = crate::ease((now_ms - self.start) / FOCUS_MS);
        lerp_rect(self.from, self.to, t)
    }

    fn scroll_at(&self, now_ms: f64) -> f32 {
        let t = crate::ease((now_ms - self.scroll_start) / SCROLL_MS);
        lerp(self.scroll_from, self.scroll_to, t).round()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipctl_contract::layout::{Focusable, Target};
    use flipctl_contract::Action;

    fn frame(focus: usize) -> Frame {
        let row = |i: usize| Focusable { key: format!("r{i}"), rect: Rect::new(0.0, 20.0 * i as f32, 100.0, 20.0), target: Target::Action(Action::Back) };
        Frame { profile: "t".into(), width: 100.0, height: 100.0, body: Rect::new(0.0, 0.0, 100.0, 100.0), items: vec![], focus_order: vec![row(0), row(1)], focused: Some(focus) }
    }

    #[test]
    fn focus_glides_then_settles_and_new_screens_snap() {
        let mut a = Animator::new();
        assert_eq!(a.frame("s", &frame(0), 0.0).focus_rect.unwrap().y, 0.0);
        a.frame("s", &frame(1), 100.0);
        let mid = a.frame("s", &frame(1), 100.0 + FOCUS_MS / 2.0).focus_rect.unwrap().y;
        assert!(mid > 0.0 && mid < 20.0, "{mid}");
        assert_eq!(a.frame("s", &frame(1), 100.0 + FOCUS_MS).focus_rect.unwrap().y, 20.0);
        // Another screen: no glide.
        assert_eq!(a.frame("other", &frame(0), 300.0).focus_rect.unwrap().y, 0.0);
    }

    #[test]
    fn presses_flash_briefly() {
        let mut a = Animator::new();
        a.press(Press::Focus, 0.0);
        assert_eq!(a.frame("s", &frame(0), 50.0).pressed, Some(Press::Focus));
        assert_eq!(a.frame("s", &frame(0), PRESS_MS + 1.0).pressed, None);
    }
}

//! Something the system tells the loop about, rather than something it asks.
//!
//! A `Source` says when it has news, with a descriptor the loop can wait on next
//! to its keys, and hands the news over with `take_dirty`. Reading what changed
//! is the source's own business: `get()` on the source itself.
//!
//! `Flag` is the usual way to be one: whatever learns of a change raises it, which
//! makes its descriptor readable until the loop takes it.

use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::wake::Bell;

pub trait Source {
    /// Readable from news arriving until `woken` or `take_dirty`. `None` for a
    /// source that has no descriptor, which the loop then only finds out about
    /// when it next wakes for something else.
    fn fd(&self) -> Option<RawFd>;

    /// The loop is awake: the descriptor stops being readable, the news stays for
    /// `take_dirty`. Without it, news that the loop leaves for later (a screen
    /// not showing, an app in front) would end every wait until it was taken.
    fn woken(&self);

    /// Whether anything changed since the last call. True once per change.
    fn take_dirty(&self) -> bool;
}

/// A change not yet taken, and a descriptor that says so.
pub struct Flag {
    raised: AtomicBool,
    /// None when no eventfd could be had: the flag still works, only silently.
    bell: Option<Bell>,
}

impl Flag {
    pub fn new() -> Self {
        let bell = Bell::new()
            .map_err(|e| flipper_log::logline!("source         no eventfd, not waking: {e}"))
            .ok();
        Self { raised: AtomicBool::new(false), bell }
    }

    /// Something changed.
    pub fn raise(&self) {
        self.raised.store(true, Ordering::Relaxed);
        if let Some(bell) = &self.bell {
            bell.ring();
        }
    }
}

impl Default for Flag {
    fn default() -> Self {
        Self::new()
    }
}

impl Source for Flag {
    fn fd(&self) -> Option<RawFd> {
        self.bell.as_ref().map(Bell::fd)
    }

    fn woken(&self) {
        if let Some(bell) = &self.bell {
            bell.clear();
        }
    }

    /// The bell is cleared before the flag is read: a raise in between then leaves
    /// one more wake than needed, never a change nobody is woken for.
    fn take_dirty(&self) -> bool {
        self.woken();
        self.raised.swap(false, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wake::wait;
    use std::time::{Duration, Instant};

    fn woken(flag: &Flag) -> bool {
        let t = Instant::now();
        wait(&[flag.fd().expect("an eventfd")], Some(Duration::from_millis(20)));
        t.elapsed() < Duration::from_millis(20)
    }

    #[test]
    fn a_raise_wakes_once_and_is_taken_once() {
        let flag = Flag::new();
        assert!(!woken(&flag));
        flag.raise();
        flag.raise();
        assert!(woken(&flag));
        assert!(flag.take_dirty());
        assert!(!woken(&flag));
        assert!(!flag.take_dirty());
    }

    #[test]
    fn news_left_for_later_stops_waking_but_is_kept() {
        let flag = Flag::new();
        flag.raise();
        assert!(woken(&flag));
        flag.woken();
        assert!(!woken(&flag));
        assert!(flag.take_dirty());
    }
}

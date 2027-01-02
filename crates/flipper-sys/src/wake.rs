//! Sleeping until one of several descriptors speaks, and an eventfd for a thread to
//! be one of them.
//!
//! A loop that sleeps a fixed time notices a key or a frame only when it wakes.
//! Waiting here instead, it wakes for whichever comes first and costs nothing more
//! while nothing does.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::time::Duration;

/// Sleep until one of `fds` has something to read or `timeout` passes, `None`
/// meaning forever, and say whether one had. Which one is not said: the caller drains
/// them all.
///
/// A timeout is rounded up to the millisecond, so a wait that has under one left
/// still sleeps rather than spinning.
pub fn wait(fds: &[RawFd], timeout: Option<Duration>) -> bool {
    let mut polls: Vec<libc::pollfd> =
        fds.iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
    let ms = timeout.map_or(-1, |t| t.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32);
    // SAFETY: the vector and its length describe the same entries, all owned by the
    // caller for the duration.
    unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, ms) > 0 }
}

/// An eventfd one thread rings and another waits on through `wait`.
pub struct Bell(OwnedFd);

impl Bell {
    pub fn new() -> io::Result<Self> {
        // SAFETY: constant arguments, checked before ownership is taken.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a fresh descriptor this call owns.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// Wake whoever waits on it. Rings already pending are one ring.
    pub fn ring(&self) {
        let one = 1u64.to_ne_bytes();
        // SAFETY: eight bytes from a local buffer to an eventfd, which is what it reads.
        unsafe { libc::write(self.0.as_raw_fd(), one.as_ptr().cast(), one.len()) };
    }

    /// Forget the rings so far, so the next wait sleeps until a new one.
    pub fn clear(&self) {
        let mut buf = [0u8; 8];
        // SAFETY: eight bytes into a local buffer from a non-blocking eventfd.
        unsafe { libc::read(self.0.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
    }

    /// The descriptor to hand to `wait`.
    pub fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_ring_ends_the_wait_and_clearing_resets_it() {
        let bell = Bell::new().expect("an eventfd");
        bell.ring();
        bell.ring();
        let t = Instant::now();
        assert!(wait(&[bell.fd()], Some(Duration::from_secs(5))), "and says so");
        assert!(t.elapsed() < Duration::from_secs(1), "a ring wakes at once");
        bell.clear();
        let t = Instant::now();
        assert!(!wait(&[bell.fd()], Some(Duration::from_millis(20))));
        assert!(t.elapsed() >= Duration::from_millis(20), "two rings were cleared as one");
    }

    #[test]
    fn a_ring_from_another_thread_wakes_the_waiter() {
        let bell = std::sync::Arc::new(Bell::new().expect("an eventfd"));
        let ringer = bell.clone();
        let t = Instant::now();
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            ringer.ring();
        });
        wait(&[bell.fd()], Some(Duration::from_secs(5)));
        h.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}

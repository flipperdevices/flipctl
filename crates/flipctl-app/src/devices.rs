//! Device rows kept current by the kernel's own announcements.
//!
//! A `Watched` holds one row's selector and what it was made from. A thread waits on
//! whatever says the list may have changed, a netlink group or a file the kernel
//! flags, waits out the burst one change is, lists again and sends the list when it
//! differs. Nothing is polled, unless the list holds a number that drifts on its
//! own, as free space does; then it is listed again at that cadence too. The app
//! calls `poll` once a turn and acts when it says the choice changed.

use std::sync::mpsc::Receiver;
#[cfg(any(feature = "storage", feature = "network", feature = "input", feature = "serial"))]
use std::sync::mpsc::{self, Sender};
#[cfg(any(feature = "storage", feature = "network", feature = "input", feature = "serial"))]
use std::time::Duration;

#[cfg(any(feature = "storage", feature = "network", feature = "input", feature = "serial"))]
use flipper_sys::netlink::Subscription;

pub use flipper_vmodel::device::*;

#[cfg(any(feature = "storage", feature = "network", feature = "input", feature = "serial"))]
/// How long the announcements have to stop for before listing again: a disk with
/// its partitions, or a link coming up, is a burst of them.
const SETTLE: Duration = Duration::from_millis(250);

/// `NETLINK_KOBJECT_UEVENT`, the kernel's device announcements.
#[cfg(any(feature = "storage", feature = "input", feature = "serial"))]
pub(crate) const UEVENT: libc::c_int = 15;

/// What says the list may have changed.
#[cfg(any(feature = "storage", feature = "network", feature = "input", feature = "serial"))]
pub(crate) enum Signal {
    /// A netlink group, and which of its messages count.
    Netlink { protocol: libc::c_int, groups: u32, matters: fn(&[u8]) -> bool },
    /// A file the kernel flags with `POLLPRI` when it changes, as the mount table.
    #[cfg(feature = "storage")]
    Flagged(std::path::PathBuf),
}

/// Whether a uevent is about `subsystem`.
#[cfg(any(feature = "storage", feature = "input", feature = "serial"))]
pub(crate) fn uevent_of(message: &[u8], subsystem: &str) -> bool {
    let key = format!("SUBSYSTEM={subsystem}");
    message.split(|b| *b == 0).any(|field| field == key.as_bytes())
}

/// Turns the records into what the row offers.
type Offer<T> = Box<dyn Fn(&[T]) -> Vec<Device>>;

/// One row's selector, and the records it was made from.
pub struct Watched<T> {
    pub selector: Selector,
    /// The newest list, for what the row does not show.
    pub listed: Vec<T>,
    listings: Option<Receiver<Vec<T>>>,
    offer: Offer<T>,
}

impl<T: Clone + PartialEq + Send + 'static> Watched<T> {
    /// List now and from then on whenever `signals` say to, off the thread that
    /// draws. The selector is empty until the first list arrives.
    #[cfg(any(feature = "storage", feature = "network", feature = "input", feature = "serial"))]
    pub(crate) fn watch(
        name: &str,
        signals: Vec<Signal>,
        every: Option<Duration>,
        scan: impl Fn() -> Vec<T> + Send + 'static,
        offer: impl Fn(&[T]) -> Vec<Device> + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(&tx, &signals, every, &scan))
            .expect("spawn a device watcher");
        Self::fed(rx, offer)
    }

    /// A selector fed by a thread of the caller's own.
    pub(crate) fn fed(
        listings: Receiver<Vec<T>>,
        offer: impl Fn(&[T]) -> Vec<Device> + 'static,
    ) -> Self {
        Self { listings: Some(listings), ..Self::idle(offer) }
    }

    /// A selector nothing feeds but `apply`: for an app's tests.
    pub fn idle(offer: impl Fn(&[T]) -> Vec<Device> + 'static) -> Self {
        Self {
            selector: Selector::default(),
            listed: Vec::new(),
            listings: None,
            offer: Box::new(offer),
        }
    }

    /// Take the newest list, if there is one. Says whether the choice changed.
    pub fn poll(&mut self) -> bool {
        match self.listings.as_ref().and_then(|rx| rx.try_iter().last()) {
            Some(listed) => self.apply(listed),
            None => false,
        }
    }

    /// A list, as `poll` takes it.
    pub fn apply(&mut self, listed: Vec<T>) -> bool {
        let changed = self.selector.update((self.offer)(&listed));
        self.listed = listed;
        changed
    }

    pub fn current(&self) -> Option<&Device> {
        self.selector.current()
    }
}

#[cfg(any(feature = "storage", feature = "network", feature = "input", feature = "serial"))]
fn run<T: PartialEq + Clone>(
    tx: &Sender<Vec<T>>,
    signals: &[Signal],
    every: Option<Duration>,
    scan: &dyn Fn() -> Vec<T>,
) {
    let mut subs = Vec::new();
    // Only the disk row has a flagged file to wait on.
    #[cfg_attr(not(feature = "storage"), allow(unused_mut))]
    let mut files: Vec<std::fs::File> = Vec::new();
    for signal in signals {
        match signal {
            Signal::Netlink { protocol, groups, matters } => {
                if let Ok(sub) = Subscription::new(*protocol, *groups) {
                    subs.push((sub, *matters));
                }
            }
            #[cfg(feature = "storage")]
            Signal::Flagged(path) => files.extend(std::fs::File::open(path).ok()),
        }
    }
    let mut fds: Vec<libc::pollfd> = subs
        .iter()
        .map(|(s, _)| libc::pollfd { fd: s.fd(), events: libc::POLLIN, revents: 0 })
        .chain(files.iter().map(|f| libc::pollfd {
            fd: std::os::fd::AsRawFd::as_raw_fd(f),
            events: libc::POLLPRI,
            revents: 0,
        }))
        .collect();
    let wait = |fds: &mut [libc::pollfd], timeout: Option<Duration>| -> bool {
        let ms = timeout.map_or(-1, |t| t.as_millis() as libc::c_int);
        // SAFETY: the descriptors are owned by `subs` and `files`, which outlive the
        // call, and the length is the slice's own.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
        for (sub, matters) in &subs {
            sub.drain(matters);
        }
        n > 0
    };

    let mut last: Option<Vec<T>> = None;
    loop {
        let now = scan();
        if last.as_ref() != Some(&now) {
            if tx.send(now.clone()).is_err() {
                return;
            }
            last = Some(now);
        }
        loop {
            let told = wait(&mut fds, every);
            let netlink = subs.iter().any(|(s, _)| s.take());
            let flagged = fds[subs.len()..].iter().any(|p| p.revents != 0);
            if !told || netlink || flagged {
                break;
            }
        }
        while wait(&mut fds, Some(SETTLE)) {
            subs.iter().for_each(|(s, _)| {
                s.take();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(feature = "storage", feature = "input", feature = "serial"))]
    #[test]
    fn a_uevent_is_read_by_its_subsystem() {
        let block = b"add@/devices/x/block/sde\0ACTION=add\0SUBSYSTEM=block\0DEVNAME=sde\0";
        assert!(uevent_of(block, "block"));
        assert!(!uevent_of(block, "net"));
        assert!(!uevent_of(b"SUBSYSTEM=blockx\0", "block"));
    }

    /// A list the row was fed changes the choice once, and the same list again
    /// does not.
    #[test]
    fn a_list_feeds_the_selector() {
        let mut w = Watched::idle(|names: &[&str]| {
            names
                .iter()
                .map(|n| Device { name: n.to_string(), label: n.to_string(), kind: Kind::Other })
                .collect()
        });
        assert!(w.apply(vec!["end0", "wlan0"]));
        assert!(!w.apply(vec!["end0", "wlan0"]));
        assert_eq!(w.current().map(|d| d.name.as_str()), Some("end0"));
        assert_eq!(w.listed, ["end0", "wlan0"]);
    }
}

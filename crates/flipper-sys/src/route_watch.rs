//! The routing table, re-read when the kernel says it changed.
//!
//! The Routing info page used to poll `/proc/net/route` and `/proc/net/ipv6_route`
//! once a second, which is 746us of procfs generation per second measured on the
//! device. Not expensive, but the wrong shape: routes do not drift, they change on
//! events, and rtnetlink is how the kernel announces them.
//!
//! Told rather than asked, the same division `net` draws with `nmcli monitor`. The
//! difference is that the event is used only as a *signal*: the message says a
//! route changed, and the answer comes from re-reading the two files with the
//! parser that was already there. Decoding `RTM_NEWROUTE` payloads would mean a
//! second implementation of the same thing, free to disagree with the first, in
//! exchange for saving a file read that only happens when a route actually moved.
//!
//! Better than the poll on both counts: nothing at all while the table is still,
//! and the page updates the moment it is not, rather than up to a second later.
//!
//! No thread: the socket is the descriptor the loop waits on, and the loop reads it.

use std::os::fd::RawFd;
use std::sync::Mutex;

use crate::netlink::{self, Subscription};
use crate::source::Source;
use crate::sysinfo::{routes, Route};

/// The `RTMGRP_*` groups: a route changing in either family.
///
/// `RTMGRP_LINK` and the address groups arrive on the same socket and are what an
/// interface or an address changing would come in on, if a screen wanted those.
const RTMGRP_IPV4_ROUTE: u32 = 0x40;
const RTMGRP_IPV6_ROUTE: u32 = 0x400;

/// The routing table as it stands, kept current by the kernel's own events.
///
/// Dropping it closes the subscription, which is what closing the page does.
pub struct RouteWatch {
    state: Mutex<Vec<Route>>,
    /// None when the subscription could not be set up. The page then has the one
    /// read it opened with and does not follow, which is worse than the poll it
    /// replaced but better than no page.
    told: Option<Subscription>,
}

impl RouteWatch {
    /// Read the table once, then follow it.
    ///
    /// The first read happens here, so the page has its rows on the frame it opens:
    /// waiting for an event would show an empty table until something changed, which
    /// on a settled machine is never.
    pub fn open() -> Self {
        let told = Subscription::new(netlink::ROUTE, RTMGRP_IPV4_ROUTE | RTMGRP_IPV6_ROUTE)
            .map_err(|e| eprintln!("routes         no rtnetlink, not following: {e}"))
            .ok();
        Self { state: Mutex::new(routes()), told }
    }

    pub fn get(&self) -> Vec<Route> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Source for RouteWatch {
    fn fd(&self) -> Option<RawFd> {
        self.told.as_ref().map(Subscription::fd)
    }

    /// One message or a dozen mean the same thing: the table is no longer what was
    /// last read.
    fn woken(&self) {
        if let Some(told) = &self.told {
            told.drain(|_| true);
        }
    }

    fn take_dirty(&self) -> bool {
        self.woken();
        if !self.told.as_ref().is_some_and(Subscription::take) {
            return false;
        }
        let fresh = routes();
        let mut cur = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if *cur == fresh {
            return false;
        }
        *cur = fresh;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is there before any event arrives: a settled machine emits none,
    /// and a page that waited for one would show nothing at all.
    #[test]
    fn the_first_read_happens_on_open() {
        let watch = RouteWatch::open();
        // Whatever this host's table is, the same answer as a direct read.
        assert_eq!(watch.get(), routes());
        assert!(!watch.take_dirty(), "the first read is not a change");
        assert!(watch.fd().is_some(), "a subscription to wait on");
    }
}

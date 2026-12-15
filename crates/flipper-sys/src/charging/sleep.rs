// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Flipper FZCO

//! Hands the port back before the system sleeps, as nothing renews a PPS
//! contract while it does.

use std::thread;
use std::time::Duration;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedFd;

use super::Handle;

const LOGIN1: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
/// Within logind's default 5s for delay inhibitors.
const PAUSE: Duration = Duration::from_secs(4);

pub fn follow(handle: Handle) {
    let spawned = thread::Builder::new().name("charging-sleep".into()).spawn(move || {
        if let Err(e) = run(&handle) {
            flipper_log::logline!("charging       not following sleep: {e}");
        }
    });
    if let Err(e) = spawned {
        flipper_log::logline!("charging       not following sleep: {e}");
    }
}

fn inhibit(manager: &Proxy) -> zbus::Result<OwnedFd> {
    manager
        .call("Inhibit", &("sleep", "flipctl", "Return USB-C charging to a fixed supply", "delay"))
}

fn run(handle: &Handle) -> zbus::Result<()> {
    let conn = Connection::system()?;
    let manager = Proxy::new(&conn, LOGIN1, PATH, MANAGER)?;
    // Before the inhibitor, so that no sleep goes unseen.
    let signals = manager.receive_signal("PrepareForSleep")?;
    let mut lock = Some(inhibit(&manager)?);
    for message in signals {
        if message.body().deserialize::<bool>()? {
            if !handle.pause(PAUSE) {
                flipper_log::logline!("charging       still busy with the source at sleep");
            }
            lock.take();
        } else {
            lock.replace(inhibit(&manager)?);
            handle.resume();
        }
    }
    Ok(())
}

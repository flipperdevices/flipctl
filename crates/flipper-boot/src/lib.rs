//! The boot menu's side effects.
//!
//! `flipper_vmodel::boot_menu::BootMenu` decides and asks; `Runner` reads and writes.
//! Two programs show the menu, flipctl's OS Profiles and the boot menu image, and both
//! drive it the same way: open it with `open`, keep a `Runner` beside it, and `pump`
//! once a turn. Keys go to the menu directly; what they ask for is started on the next
//! pump.

use std::time::{Duration, Instant};

use flipper_sys::boot::{self, Kernels, Listing, Space};
use flipper_sys::job::{Job, Poll};
use flipper_vmodel::boot_menu::{Action, Answer, AutoStart, BootMenu, Request, Save};

/// How often the partition table is compared against the one the list was read from.
const PARTS_POLL: Duration = Duration::from_millis(500);

/// How long a boot waits for an arm of the same entry that is still loading, before
/// going ahead without it.
///
/// Room for the slow case: a kernel without the page table fix takes 2.8s on this board
/// against 0.7s with it, and the rest is for a machine under load. A boot never waits
/// for a load of some other entry, which cursor-following makes the common case: the
/// tool retries the kexec syscall itself, so the lock is waited out where the waiting
/// belongs.
const ARM_WAIT: Duration = Duration::from_secs(6);

/// The menu, opened against the kernel this machine is running.
pub fn open(visible: i32, auto_start: AutoStart, kernels: Kernels) -> BootMenu {
    BootMenu::open(visible, auto_start, kernels, boot::running_kernel())
}

/// The kernel's view of what block devices exist, as the cheapest thing that changes
/// when one arrives: a few hundred bytes, read straight from procfs.
fn partitions() -> String {
    std::fs::read_to_string("/proc/partitions").unwrap_or_default()
}

/// What one menu has asked for and not yet had answered, one job per kind.
///
/// A second request of a kind replaces the first, whose answer is then never given:
/// the menu has moved on from it. The boot is the exception, since the menu asks for
/// one only while none is running, and it is never dropped.
pub struct Runner {
    listing: Option<Job<Listing>>,
    arm: Option<Job<Result<bool, String>>>,
    space: Option<(String, String, Job<Option<Space>>)>,
    act: Option<Job<Result<bool, String>>>,
    boot: Option<Job<Result<bool, String>>>,
    reboot: Option<Job<String>>,
    /// What the kernel's partition table looked like at the last look, and when that
    /// was, so a drive that arrives late is noticed.
    parts: String,
    parts_polled: Instant,
    /// The table changed at the last look, so the next one decides whether it has
    /// settled. Devices arrive in pieces -- the disk, then its partitions, and a USB
    /// drive later still -- and a list read costs a mount and a subvolume walk per
    /// filesystem, so it is worth waiting one more look rather than paying that three
    /// times per insertion.
    parts_settling: bool,
}

impl Default for Runner {
    fn default() -> Self {
        Self::new()
    }
}

impl Runner {
    pub fn new() -> Self {
        Self {
            listing: None,
            arm: None,
            space: None,
            act: None,
            boot: None,
            reboot: None,
            parts: partitions(),
            parts_polled: Instant::now(),
            parts_settling: false,
        }
    }

    /// One turn: start what the menu asked for, hand it what landed, and run its
    /// clock. Returns whether anything changed, so a caller can skip a repaint.
    ///
    /// Requests are started before answers are collected, so an answer to a request
    /// the menu has since replaced is never handed over.
    pub fn pump(&mut self, menu: &mut BootMenu) -> bool {
        self.start(menu);
        let mut moved = false;

        // Every block device the kernel knows, so an SD card, a USB drive, a reader that
        // took its time and a drive pulled out are all the same event.
        if self.parts_polled.elapsed() >= PARTS_POLL {
            self.parts_polled = Instant::now();
            let now = partitions();
            if now != self.parts {
                self.parts = now;
                self.parts_settling = true;
            } else if self.parts_settling {
                self.parts_settling = false;
                menu.drives_changed();
            }
        }

        for answer in self.collect() {
            menu.answer(answer);
            moved = true;
        }
        moved |= menu.tick();
        self.start(menu);
        moved
    }

    /// Discard what the menu loaded, as it closes.
    ///
    /// An arm is a whole kernel and initrd loaded into the kexec staging area, ready for
    /// a boot that is now not happening, and the kernel holds one image at a time.
    pub fn leave(&mut self, menu: &BootMenu) {
        if menu.holds_an_arm() {
            // The same sink as everything else the boot menu says, which is /dev/kmsg:
            // the initramfs menu has no journal.
            flipper_log::logline!("boot menu      closed, disarming");
            boot::disarm();
        }
    }

    fn start(&mut self, menu: &mut BootMenu) {
        for request in menu.take_requests() {
            match request {
                Request::Listing(kernels) => {
                    self.listing = Some(Job::once("boot-listing", move || boot::listing(kernels)))
                }
                Request::Arm(p) => {
                    self.arm = Some(Job::once("boot-arm", move || boot::arm(&p)));
                }
                // Detached: the panel must not stop for it, and the tool waits out a load
                // that is still in flight before discarding what lands.
                Request::Disarm => {
                    self.arm = None;
                    boot::disarm();
                }
                Request::Space { dev, name } => {
                    let (d, n) = (dev.clone(), name.clone());
                    let job = Job::once("boot-space", move || measure(&d, &n));
                    self.space = Some((dev, name, job));
                }
                Request::Act(action) => self.act = Some(Job::once("boot-action", || act(action))),
                Request::Boot { profile, wait_arm } => {
                    let arming = if wait_arm { self.arm.take() } else { None };
                    self.boot = Some(Job::once("boot-now", move || {
                        if let Some(arm) = arming {
                            if !matches!(arm.wait(ARM_WAIT), Poll::Ready(_)) {
                                flipper_log::logline!(
                                    "boot menu      gave up waiting for the arm, booting anyway"
                                );
                            }
                        }
                        boot::boot_now(&profile)
                    }));
                }
                Request::Reboot => self.reboot = Some(flipper_sys::system::reboot()),
            }
        }
    }

    /// Every answer that has landed. A job whose thread is gone answers as the
    /// failure closest to it, so nothing waits on it for the life of the menu.
    fn collect(&mut self) -> Vec<Answer> {
        let mut out = Vec::new();
        if let Some(a) = take(&mut self.listing, Listing::default) {
            out.push(Answer::Listing(a));
        }
        if let Some(a) = take(&mut self.arm, || Err("arming stopped".into())) {
            out.push(Answer::Armed(a));
        }
        if let Some((dev, name, job)) = self.space.take() {
            match job.poll() {
                Poll::Pending => self.space = Some((dev, name, job)),
                Poll::Ready(space) => out.push(Answer::Space { dev, name, space }),
                Poll::Lost => out.push(Answer::Space { dev, name, space: None }),
            }
        }
        if let Some(a) = take(&mut self.act, || Err("action stopped".into())) {
            out.push(Answer::Done(a));
        }
        if let Some(a) = take(&mut self.boot, || Ok(false)) {
            out.push(Answer::Booted(a));
        }
        if let Some(a) = take(&mut self.reboot, || "reboot stopped".into()) {
            out.push(Answer::RebootRefused(a));
        }
        out
    }
}

/// A finished job's answer, taking it out of its slot; `lost` stands in for one whose
/// thread is gone.
fn take<T>(slot: &mut Option<Job<T>>, lost: impl FnOnce() -> T) -> Option<T> {
    let answer = match slot.as_ref()?.poll() {
        Poll::Pending => return None,
        Poll::Ready(answer) => answer,
        Poll::Lost => lost(),
    };
    *slot = None;
    Some(answer)
}

/// A profile's size, logged with both numbers, each said to be what it is. The screen
/// shows the exclusive one, so a line reporting only the apparent size under the same
/// name as the row invites the reader to conclude the menu is wrong: 8.0GB in the log
/// against 4.2GB on the panel is one subvolume sharing half its extents with the profile
/// it was stamped from, not a bug.
fn measure(dev: &str, name: &str) -> Option<Space> {
    let at = Instant::now();
    let space = boot::space(dev, name);
    flipper_log::logline!(
        "boot           size {} in {:.3}s: {} exclusive, {} apparent",
        name,
        at.elapsed().as_secs_f64(),
        space.as_ref().map_or("unknown", |s| s.unique.as_str()),
        space.as_ref().map_or("unknown", |s| s.total.as_str())
    );
    space
}

/// One action, as the tools run it. The bool is "and now the device has to reboot",
/// which only a factory reset says yes to.
///
/// A save writes the video out and the RAM first: they go into the entry files by the
/// names the list read, and the boot order tool may rename them. The swap is in the
/// profile's own root, which no rename touches.
fn act(action: Action) -> Result<bool, String> {
    match action {
        Action::Save(save) => {
            let Save { profile: p, video, gpio, ram, swap, entry } = *save;
            video
                .map_or(Ok(()), |at| boot::set_video_out(&p, at))
                .and_then(|()| gpio.map_or(Ok(()), |on| boot::set_gpio_header(&p, &on)))
                .and_then(|()| ram.map_or(Ok(()), |at| boot::set_ram(&p, at)))
                .and_then(|()| swap.map_or(Ok(()), |at| boot::set_swap(&p, at)))
                .and_then(|()| entry.map_or(Ok(()), |e| boot::set_kernel(&p.dev, &e.id)))
                .map(|()| false)
        }
        Action::Rename { dev, from, to } => boot::rename(&dev, &from, &to).map(|()| false),
        Action::AutoStart(p) => boot::set_auto_start(&p.dev, &p.name).map(|_| false),
        Action::Clone { profile: p, dest } => boot::clone(&p.dev, &p.name, &dest).map(|_| false),
        Action::Delete(p) => boot::delete(&p.dev, &p.name).map(|_| false),
        Action::FactoryReset(p) => boot::factory_reset(&p.dev, &p.name, &p.origin),
    }
}

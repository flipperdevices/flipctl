//! The System Update page's side of the server: what an update and a reinstall
//! would do, and the one run either of them started.
//!
//! The answers come from the code the panel's two screens read them with, and a run
//! goes through the same calls, under the same claim, so the page and the panel can
//! never have two going at once. What the page may start is checked against the last
//! answer it was given here, never taken from the request: a reinstall in particular
//! boots whatever image it names.

use std::sync::{Arc, Mutex};

use super::escape;
use flipper_sys::component::{self, DirChannel, Source, Status};
use flipper_sys::profile_update::{self, Listing, Step};
use flipper_sys::update::{self, Image, Progress};

/// The channel the page opens on, as the panel's screen does.
const DEFAULT_CHANNEL: &str = "nightly";

/// What an update would do on one channel, as last read.
struct Reading {
    channel: String,
    listing: Result<Listing, String>,
    channels: Vec<DirChannel>,
    parts: Vec<Status>,
}

impl Reading {
    fn dir_channel(&self) -> Option<&DirChannel> {
        self.channels.iter().find(|c| c.id == self.channel)
    }
}

/// The run started from the page, as last reported.
#[derive(Default)]
struct Job {
    /// "update", "rollback" or "reinstall"; empty before the first one.
    kind: &'static str,
    running: bool,
    pct: u8,
    step: String,
    done: Option<Vec<String>>,
    failed: Option<String>,
    /// The installer has been handed the machine. The next thing that happens is
    /// this process going away.
    booting: bool,
}

#[derive(Default)]
pub(super) struct Updates {
    reading: Mutex<Option<Reading>>,
    images: Mutex<Option<Vec<Image>>>,
    job: Arc<Mutex<Job>>,
    /// Debug Mode as the page asked for it, waiting for the loop: turning it changes
    /// rows in menus only the loop holds.
    debug: Mutex<Option<bool>>,
}

impl Updates {
    pub(super) fn take_debug(&self) -> Option<bool> {
        self.debug.lock().ok().and_then(|mut slot| slot.take())
    }

    /// Debug Mode as the page should show it: the value it asked for, until the loop
    /// has taken it.
    fn debug_mode(&self) -> bool {
        self.debug
            .lock()
            .ok()
            .and_then(|slot| *slot)
            .unwrap_or_else(flipper_sys::settings::debug_mode)
    }

    pub(super) fn set_debug(&self, on: bool) -> Result<String, String> {
        *self.debug.lock().map_err(|_| "the panel is not listening")? = Some(on);
        Ok(format!("Debug Mode {}", if on { "on" } else { "off" }))
    }

    /// Read what an update on `channel` would do. Blocks for as long as the tool
    /// checks the profiles and the servers answer, which is seconds.
    pub(super) fn profiles_json(&self, channel: Option<&str>) -> String {
        let listing = flipper_sys::job::Job::once("web-profiles", || profile_update::list(false));
        let channels = component::channels(&component::directory());
        let channel = channel
            .filter(|want| channels.iter().any(|c| c.id == *want))
            .unwrap_or(DEFAULT_CHANNEL)
            .to_string();
        let mut parts: Vec<Status> =
            component::spawn_checks(Source::Directory(channel.clone())).finish();
        parts.sort_by_key(|s| component::Part::ALL.iter().position(|p| *p == s.part));
        let listing =
            (listing.finish().pop()).unwrap_or_else(|| Err("update-profile did not answer".into()));
        let reading = Reading { channel, listing, channels, parts };
        let json = reading_json(&reading);
        if let Ok(mut slot) = self.reading.lock() {
            *slot = Some(reading);
        }
        json
    }

    /// The installers on every channel of the update directory. The build server's
    /// dev builds stay behind the panel's PTT unlock. Blocks for the update server.
    pub(super) fn reinstall_json(&self) -> String {
        let found = update::catalogue();
        let json = images_json(&found);
        if let Ok(mut slot) = self.images.lock() {
            *slot = found.ok();
        }
        json
    }

    pub(super) fn job_json(&self) -> String {
        let job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = format!(
            "{{\"kind\":\"{}\",\"running\":{},\"pct\":{},\"step\":\"{}\",\"booting\":{},\"debug\":{},\"busy\":{}",
            job.kind,
            job.running,
            job.pct,
            escape(&job.step),
            job.booting,
            self.debug_mode(),
            update::running(),
        );
        if let Some(done) = &job.done {
            out.push_str(&format!(",\"done\":{}", strings(done)));
        }
        if let Some(failed) = &job.failed {
            out.push_str(&format!(",\"failed\":\"{}\"", escape(failed)));
        }
        out.push('}');
        out
    }

    /// Update to build `number` on the channel last read, or with none only write the
    /// parts, as the panel's Update does.
    pub(super) fn start_update(&self, number: Option<u32>) -> Result<String, String> {
        let reading = self.reading.lock().map_err(|_| "try again")?;
        let reading = reading.as_ref().ok_or("read the profiles first")?;
        let listing = reading.listing.as_ref().map_err(Clone::clone)?;
        let offer = match number {
            Some(n) => Some(
                listing
                    .offers(reading.dir_channel(), false, None)
                    .into_iter()
                    .find(|o| o.number == n && !listing.going(o, false, None).is_empty())
                    .ok_or_else(|| format!("build {n} updates no profile"))?,
            ),
            None => None,
        };
        let parts = component::pending(&reading.parts);
        if offer.is_none() && parts.is_empty() {
            return Err("nothing to update".into());
        }
        let said = match &offer {
            Some(o) => format!("Updating to build {}", o.number),
            None => "Updating".into(),
        };
        self.run("update", move |say| profile_update::update_all(offer, false, None, parts, say))?;
        Ok(said)
    }

    /// Put back the build the booted profile's last update kept.
    pub(super) fn start_rollback(&self) -> Result<String, String> {
        let kept = {
            let reading = self.reading.lock().map_err(|_| "try again")?;
            let listing = reading
                .as_ref()
                .and_then(|r| r.listing.as_ref().ok())
                .ok_or("read the profiles first")?;
            listing.booted.as_ref().and(listing.kept).ok_or("there is no build to go back to")?
        };
        self.run("rollback", profile_update::rollback)?;
        Ok(format!("Rolling back to build {kept}"))
    }

    /// Fetch and boot the installer build at `url`, which has to be one the page was
    /// offered. Only in Debug Mode, which is the only time the panel offers it.
    pub(super) fn start_reinstall(&self, url: &str) -> Result<String, String> {
        if !self.debug_mode() {
            return Err("Debug Mode is off".into());
        }
        let image = self
            .images
            .lock()
            .map_err(|_| "try again")?
            .as_ref()
            .and_then(|all| all.iter().find(|i| i.url == url).cloned())
            .ok_or("that build is not on offer")?;
        self.begin("reinstall")?;
        let job = self.job.clone();
        let version = image.version.clone();
        std::thread::Builder::new()
            .name("web-reinstall".into())
            .spawn(move || {
                update::install(&image, |p| {
                    let mut job = job.lock().unwrap_or_else(|e| e.into_inner());
                    match p {
                        Progress::Fetching(got, total) => {
                            job.pct = (got.min(total) * 100).checked_div(total).unwrap_or(0) as u8;
                            job.step = match total {
                                0 => format!("Downloading {}", update::megabytes(got)),
                                _ => format!(
                                    "Downloading {} of {}",
                                    update::megabytes(got),
                                    update::megabytes(total)
                                ),
                            };
                        }
                        Progress::Ready(_) => {
                            job.pct = 100;
                            job.step = "Starting the installer".into();
                            job.booting = true;
                        }
                        Progress::Failed(e) => {
                            job.failed = Some(e);
                            job.booting = false;
                        }
                    }
                });
                // Back only when it failed or on a dry run; a real boot never returns.
                job.lock().unwrap_or_else(|e| e.into_inner()).running = false;
            })
            .map_err(|e| e.to_string())?;
        Ok(format!("Reinstalling build {version}"))
    }

    /// Start a run of the profile tool on a thread, its reports going to the job.
    fn run(
        &self,
        kind: &'static str,
        work: impl FnOnce(&mut dyn FnMut(Step)) + Send + 'static,
    ) -> Result<(), String> {
        self.begin(kind)?;
        let job = self.job.clone();
        let started = flipper_sys::job::detach("web-update", move || {
            let mut ended = false;
            let mut report = |step| {
                let mut job = job.lock().unwrap_or_else(|e| e.into_inner());
                match step {
                    Step::Working(pct, step) => {
                        job.pct = pct;
                        job.step = step;
                    }
                    Step::Done(said) => {
                        job.done = Some(said);
                        ended = true;
                    }
                    Step::Failed(e) => {
                        job.failed = Some(e);
                        ended = true;
                    }
                }
            };
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&mut report)));
            let mut job = job.lock().unwrap_or_else(|e| e.into_inner());
            if !ended {
                job.failed = Some("update-profile stopped without a word".into());
            }
            job.running = false;
        });
        if !started {
            self.job.lock().unwrap_or_else(|e| e.into_inner()).running = false;
            return Err("cannot start a thread".into());
        }
        Ok(())
    }

    /// A fresh job of `kind`, refused while any update is running, the panel's too.
    /// The claim itself is taken by the run; this only spares the page a run that
    /// would fail at once.
    fn begin(&self, kind: &'static str) -> Result<(), String> {
        let mut job = self.job.lock().map_err(|_| "try again")?;
        if job.running || update::running() {
            return Err(update::BUSY.into());
        }
        *job = Job { kind, running: true, step: "Starting".into(), ..Job::default() };
        Ok(())
    }
}

fn strings(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|s| format!("\"{}\"", escape(s))).collect();
    format!("[{}]", quoted.join(","))
}

fn reading_json(r: &Reading) -> String {
    let channels: Vec<String> = r
        .channels
        .iter()
        .map(|c| format!("{{\"id\":\"{}\",\"label\":\"{}\"}}", escape(&c.id), escape(&c.label())))
        .collect();
    let parts: Vec<String> = r
        .parts
        .iter()
        .filter(|s| s.state != component::State::Absent)
        .map(|s| {
            format!(
                "{{\"label\":\"{}\",\"value\":\"{}\",\"pending\":{}}}",
                escape(s.part.label()),
                escape(&flipper_vmodel::detail::part_value(s)),
                s.offer().is_some()
            )
        })
        .collect();
    let mut out = format!(
        "{{\"channel\":\"{}\",\"channels\":[{}],\"parts\":[{}]",
        escape(&r.channel),
        channels.join(","),
        parts.join(",")
    );
    match &r.listing {
        Err(why) => out.push_str(&format!(",\"error\":\"{}\"", escape(why))),
        Ok(listing) => {
            let profiles: Vec<String> = listing
                .profiles
                .iter()
                .map(|p| {
                    format!(
                        "{{\"name\":\"{}\",\"build\":{},\"state\":\"{}\",\"updatable\":{},\"booted\":{}}}",
                        escape(&flipper_sys::boot::display_name(&p.name)),
                        p.build,
                        flipper_vmodel::detail::state_text(&p.state),
                        profile_update::updatable(&p.state),
                        listing.booted.as_ref() == Some(&p.name)
                    )
                })
                .collect();
            let offers: Vec<String> = listing
                .offers(r.dir_channel(), false, None)
                .iter()
                .map(|o| {
                    format!(
                        "{{\"number\":{},\"size\":\"{}\",\"going\":{}}}",
                        o.number,
                        escape(&update::megabytes(o.bytes)),
                        listing.going(o, false, None).len()
                    )
                })
                .collect();
            let kept = match (&listing.booted, listing.kept) {
                (Some(_), Some(kept)) => kept.to_string(),
                _ => "null".into(),
            };
            out.push_str(&format!(
                ",\"profiles\":[{}],\"offers\":[{}],\"kept\":{kept}",
                profiles.join(","),
                offers.join(",")
            ));
        }
    }
    out.push('}');
    out
}

fn images_json(found: &Result<Vec<Image>, String>) -> String {
    let images = match found {
        Err(why) => return format!("{{\"error\":\"{}\"}}", escape(why)),
        Ok(images) => images,
    };
    let channels: Vec<String> = update::channels(images)
        .iter()
        .map(|c| {
            let builds: Vec<String> = images
                .iter()
                .filter(|i| i.channel == *c)
                .map(|i| {
                    format!(
                        "{{\"version\":\"{}\",\"commit\":\"{}\",\"size\":\"{}\",\"url\":\"{}\"}}",
                        escape(&i.version),
                        escape(i.short()),
                        escape(&if i.bytes > 0 {
                            update::megabytes(i.bytes)
                        } else {
                            String::new()
                        }),
                        escape(&i.url)
                    )
                })
                .collect();
            format!(
                "{{\"id\":\"{}\",\"label\":\"{}\",\"builds\":[{}]}}",
                escape(c),
                escape(&update::channel_label(c)),
                builds.join(",")
            )
        })
        .collect();
    format!("{{\"channels\":[{}]}}", channels.join(","))
}

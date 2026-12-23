//! Update Flipper OS: what update-profile offers, and the run it starts.

use super::*;

/// The Update Flipper OS screen: what `update-profile --list --every` said about the
/// profiles, which channel and build are showing, and the run started from here.
pub struct ProfileScreen {
    /// The update directory's id of the channel showing.
    pub channel: String,
    /// The directory's channels; empty when it did not answer.
    channels: Vec<component::DirChannel>,
    /// Which of `offers()` is chosen, an index into that filtered list.
    pub at: usize,
    listing: Option<Answer<Listing>>,
    /// Reads asked for and not yet answered: the listing, the channels.
    reading_list: bool,
    reading_channels: bool,
    /// The newest report of the run started here, if one was.
    pub(super) step: Option<Step>,
    /// What a rollback started here does, said the way the screen says it once it
    /// has: the tool's own line names subvolumes and says to reboot.
    goal: String,
    /// Modified profiles, unlocked for a forced update by five PTT taps.
    force: bool,
    /// Unlocked, the one profile the update is narrowed to; `None` is every one.
    pub(super) only: Option<String>,
    /// PTT taps toward the unlock.
    taps: Taps,
    /// Boot Menu, Recovery and MCU Firmware against the channel.
    parts: Vec<component::Status>,
}

impl ProfileScreen {
    pub(super) fn open() -> Self {
        Self {
            channel: DEFAULT_CHANNEL.into(),
            channels: Vec::new(),
            at: 0,
            listing: None,
            reading_list: true,
            reading_channels: true,
            step: None,
            goal: String::new(),
            force: false,
            only: None,
            taps: Taps::default(),
            parts: Vec::new(),
        }
    }

    /// The reads the screen opens with.
    pub(super) fn first_reads(&mut self) -> Vec<Fetch> {
        vec![Fetch::ProfileChannels, Fetch::ProfileList { all: false }, self.check_parts()]
    }

    /// The parts from the update directory's channel, or unlocked by PTT, from the
    /// newest dev build of each on the build server.
    fn check_parts(&mut self) -> Fetch {
        let source = if self.forced() {
            component::Source::Builders("dev".into())
        } else {
            component::Source::Directory(self.channel.clone())
        };
        self.parts = component::Part::ALL.iter().map(|p| component::Status::checking(*p)).collect();
        Fetch::Parts(source)
    }

    /// Take a read or a report; whether it was one of this screen's.
    pub(super) fn feed(&mut self, reading: Reading) -> bool {
        match reading {
            Reading::ProfileChannels(found) => {
                self.channels = found;
                self.reading_channels = false;
            }
            Reading::ProfileList(found) => {
                self.listing = Some(found);
                self.reading_list = false;
            }
            Reading::Part(status) => {
                if let Some(slot) = self.parts.iter_mut().find(|s| s.part == status.part) {
                    *slot = status;
                }
            }
            Reading::Step(step) => self.step = Some(step),
            _ => return false,
        }
        true
    }

    pub fn loading(&self) -> bool {
        self.reading_list || self.reading_channels
    }

    /// The channel showing, as the directory lists it, once it is read.
    fn dir_channel(&self) -> Option<&component::DirChannel> {
        self.channels.iter().find(|c| c.id == self.channel)
    }

    /// What the Channel row says.
    fn channel_label(&self) -> String {
        component::channel_label(&self.channel)
    }

    /// A run is under way, which the screen may not be left during.
    pub fn busy(&self) -> bool {
        matches!(self.step, Some(Step::Working(..)))
    }

    /// The run started here has finished, whichever way.
    pub fn finished(&self) -> Option<Step> {
        self.step.clone().filter(|s| !matches!(s, Step::Working(..)))
    }

    /// The tool will update some profile as it is.
    pub(super) fn updatable(&self) -> bool {
        self.listing()
            .is_some_and(|l| l.profiles.iter().any(|p| profile_update::updatable(&p.state)))
    }

    /// Some profile the update covers is changed beyond what an update carries.
    pub fn modified(&self) -> bool {
        self.listing().is_some_and(|l| {
            l.profiles
                .iter()
                .filter(|p| self.only.as_ref().is_none_or(|o| &p.name == o))
                .any(|p| !profile_update::updatable(&p.state))
        })
    }

    fn listing(&self) -> Option<&Listing> {
        self.listing.as_ref().and_then(|l| l.as_ref().ok())
    }

    /// The builds a version of the channel showing has its profiles from, newest
    /// first; when forced, every one the profile it is narrowed to has a stock in.
    fn offers(&self) -> Vec<Offer> {
        self.listing().map_or_else(Vec::new, |l| {
            l.offers(self.dir_channel(), self.forced(), self.only_profile().as_ref())
        })
    }

    /// The one profile the update is narrowed to, if it is.
    fn only_profile(&self) -> Option<Profile> {
        let name = self.only.as_ref()?;
        self.listing()?.profiles.iter().find(|p| &p.name == name).cloned()
    }

    /// The profiles the chosen build would update.
    fn going(&self, listing: &Listing, offer: &Offer) -> usize {
        listing.going(offer, self.forced(), self.only.as_deref()).len()
    }

    /// Unlocked, the next of: every profile, then each one alone.
    pub fn step_only(&mut self) {
        let Some(listing) = self.listing() else { return };
        let names: Vec<&String> = listing.profiles.iter().map(|p| &p.name).collect();
        let next = self
            .only
            .as_ref()
            .map_or(0, |n| names.iter().position(|x| *x == n).map_or(names.len(), |i| i + 1));
        self.only = names.get(next).map(|n| n.to_string());
        self.at = 0;
    }

    /// The build the screen is offering, when some profile would move to it.
    fn chosen(&self) -> Option<Offer> {
        let listing = self.listing()?;
        let offer = self.offers().get(self.at).cloned()?;
        (self.going(listing, &offer) > 0).then_some(offer)
    }

    /// Some part is still being read.
    pub fn checking_parts(&self) -> bool {
        self.parts.iter().any(|s| s.state == component::State::Checking)
    }

    /// The parts this machine has, as the screen lists them.
    fn parts(&self) -> impl Iterator<Item = &component::Status> {
        self.parts.iter().filter(|s| s.state != component::State::Absent)
    }

    /// The parts Update writes after the profiles.
    fn pending_parts(&self) -> Vec<(component::Part, component::Build)> {
        component::pending(&self.parts)
    }

    /// Update has something to do.
    pub(super) fn can_update(&self) -> bool {
        self.chosen().is_some() || !self.pending_parts().is_empty()
    }

    /// The number of the build Update would start.
    pub fn chosen_number(&self) -> Option<u32> {
        self.chosen().map(|o| o.number)
    }

    /// Unlocked by PTT: any build may be chosen, and Update forces it, whatever
    /// the profile's state.
    pub fn forced(&self) -> bool {
        self.force
    }

    /// One PTT tap. The fifth within FORCE_WINDOW unlocks a forced update, and
    /// asks for the listing again with every build in it, and for the parts from
    /// the build server: the reads to make, empty when this tap did not unlock.
    pub fn ptt(&mut self, now: std::time::Instant) -> Vec<Fetch> {
        if self.loading() || self.force || self.busy() || self.finished().is_some() {
            return Vec::new();
        }
        if !self.taps.tap(now) {
            return Vec::new();
        }
        self.reading_list = true;
        self.force = true;
        vec![Fetch::ProfileList { all: true }, self.check_parts()]
    }

    /// Any other key starts the count again.
    pub fn reset_taps(&self) {
        self.taps.reset();
    }

    /// The build there is to go back to.
    pub fn kept(&self) -> Option<u32> {
        self.listing()?.kept
    }

    pub fn step_version(&mut self, forward: bool) -> bool {
        let next = step_index(self.at, self.offers().len(), forward);
        let moved = next != self.at;
        self.at = next;
        moved
    }

    /// The directory's next channel, round to the first, and its parts to check;
    /// `None` before the channels are read.
    pub fn step_channel(&mut self) -> Option<Fetch> {
        let at = self.channels.iter().position(|c| c.id == self.channel);
        let next = self.channels.get(at.map_or(0, |i| (i + 1) % self.channels.len()))?;
        self.channel = next.id.clone();
        self.at = 0;
        Some(self.check_parts())
    }

    /// At the oldest build, where the left chevron goes out.
    pub fn at_start(&self) -> bool {
        self.at + 1 >= self.offers().len()
    }

    /// At the newest build, where the right chevron goes out.
    pub fn at_end(&self) -> bool {
        self.at == 0
    }

    /// A run of `run` is starting: the screen shows it from its first report.
    fn starting(&mut self, run: Run) -> Run {
        self.step = Some(Step::Working(0, "Starting".into()));
        run
    }

    /// Update every profile that goes to the chosen build, or the one it is
    /// narrowed to. Nothing happens while a run is under way.
    pub fn start_update(&mut self) -> Option<Run> {
        let offer = self.chosen();
        let parts = self.pending_parts();
        if self.busy() || (offer.is_none() && parts.is_empty()) {
            return None;
        }
        self.goal.clear();
        let (force, only) = (self.forced(), self.only_profile());
        Some(self.starting(Run::Update { offer, force, only, parts }))
    }

    /// Put the booted profile's kept build back. Asked for through a dialog first.
    pub fn start_rollback(&mut self) -> Option<Run> {
        let booted = self.listing().and_then(|l| l.booted.clone())?;
        let kept = self.kept()?;
        if self.busy() {
            return None;
        }
        self.goal = format!("{} is back at build {kept}", boot::display_name(&booted));
        Some(self.starting(Run::Rollback))
    }
}

pub(super) fn profile_rows(p: &ProfileScreen) -> Vec<DetailRow> {
    if p.loading() {
        return vec![text("Checking the build server...")];
    }
    let listing = match p.listing.clone() {
        Some(Ok(l)) => l,
        Some(Err(why)) => {
            let mut out = vec![row("Cannot check for updates", "")];
            out.extend(wrapped(&why));
            return out;
        }
        None => return Vec::new(),
    };
    // Profiles in two groups: those an update takes as they are, and the rest,
    // which a forced update takes too, dropping their changes.
    let (free, held): (Vec<_>, Vec<_>) =
        listing.profiles.iter().partition(|p| profile_update::updatable(&p.state));
    let mut out = Vec::new();
    for (heading, group) in [
        ("Updated automatically", &free),
        (if p.forced() { "Changes dropped" } else { "Blocked" }, &held),
    ] {
        if group.is_empty() {
            continue;
        }
        out.push(row(heading, ""));
        for profile in group {
            out.extend(long(
                &format!("{} {}", boot::display_name(&profile.name), profile.build),
                state_text(&profile.state),
            ));
        }
    }
    if let Some(kept) = listing.kept {
        out.push(row("Previous", &kept.to_string()));
    }
    for part in p.parts() {
        out.push(row(part.part.label(), &part_value(part)));
    }
    out.push(divider());
    match p.step.clone() {
        Some(Step::Working(pct, step)) => {
            out.push(row(&step, ""));
            out.push(gauge(&format!("{pct}%"), i32::from(pct)));
            out.push(text("Do not power off"));
        }
        Some(Step::Done(results)) => {
            out.push(row("Done", ""));
            out.extend(wrapped(&p.goal));
            for said in &results {
                out.extend(wrapped(said));
            }
            out.push(text("Reboot to use it"));
        }
        Some(Step::Failed(e)) => {
            out.push(row("Update failed", ""));
            out.extend(wrapped(&e));
        }
        None if free.is_empty() && !p.forced() => {}
        None => {
            if p.forced() {
                let only = p.only_profile().map(|o| boot::display_name(&o.name));
                out.push(row("Profiles", only.as_deref().unwrap_or("All")));
            }
            match p.offers().get(p.at) {
                Some(offer) => {
                    out.push(chevron("Version", &offer.number.to_string()));
                    let channel =
                        if p.forced() { branch_label(&offer.branch) } else { p.channel_label() };
                    out.push(row("Channel", &channel));
                    out.push(row("Download", &update::megabytes(offer.bytes)));
                    let going = p.going(&listing, offer);
                    let of = listing.profiles.len();
                    out.push(text(&format!("Updates {going} of {of} profiles")));
                    if p.forced() && p.modified() {
                        out.push(text("Package and system changes are dropped"));
                        out.push(text("These keep a copy to go back to"));
                    }
                }
                None if p.forced() => out.push(text("no build for these profiles")),
                None => {
                    out.push(no_version());
                    let label = p.channel_label();
                    out.push(row("Channel", &label));
                    let none = if p.channels.is_empty() {
                        "the update server did not answer".to_string()
                    } else {
                        format!("no newer {label} build")
                    };
                    out.push(text(&none));
                }
            }
        }
    }
    out
}

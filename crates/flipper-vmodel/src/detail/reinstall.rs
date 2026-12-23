//! Reinstall: the update directory's images, a channel and a version to step through.

use super::*;

/// How far an update the user started has got.
///
/// There is no `Done`: the last thing a successful update does is hand this
/// kernel over to the installer's, so the screen that would show it is gone.
/// `Booting` is as far as this ever gets, and seeing it stay is the symptom of
/// a kexec that did not take.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum Applying {
    #[default]
    No,
    /// Bytes fetched, and bytes expected when the server said.
    Fetching(u64, u64),
    Booting,
    Failed(String),
}

/// The Reinstall screen: the installers the update directory offers, which channel
/// is showing and which of its versions is chosen. Unlocked by PTT, the build
/// server's dev builds too, on a channel of their own.
///
/// Read once: the directory is one request, the build server one a build, and
/// asking as the keys moved is what once froze this screen.
pub struct UpdateScreen {
    /// The channel id showing.
    pub channel: String,
    /// Which of `on_channel()` is chosen, an index into that filtered list.
    pub at: usize,
    /// The directory's, `None` until read.
    pub(super) cdn: Option<Answer<Vec<Image>>>,
    /// The build server's, once unlocked: `Some(None)` until read.
    pub(super) builds: Option<Option<Answer<Vec<Image>>>>,
    taps: Taps,
}

impl UpdateScreen {
    pub(super) fn open() -> Self {
        Self {
            channel: DEFAULT_CHANNEL.into(),
            at: 0,
            cdn: None,
            builds: None,
            taps: Taps::default(),
        }
    }

    /// Still waiting on a read.
    pub fn loading(&self) -> bool {
        self.cdn.is_none() || self.builds.as_ref().is_some_and(Option::is_none)
    }

    /// The channels there are to step through: the directory's, then the build
    /// server's once unlocked.
    fn channels(&self) -> Vec<String> {
        let mut all = match &self.cdn {
            Some(Ok(images)) => update::channels(images),
            _ => Vec::new(),
        };
        if self.builds.is_some() {
            all.push(update::BUILDS.into());
        }
        all
    }

    /// The images on the channel showing, newest first.
    pub fn on_channel(&self) -> Result<Vec<Image>, String> {
        let source = match &self.builds {
            Some(b) if self.channel == update::BUILDS => b,
            _ => &self.cdn,
        };
        match source {
            None => Ok(Vec::new()),
            Some(Err(e)) => Err(e.clone()),
            Some(Ok(all)) => {
                Ok(all.iter().filter(|i| i.channel == self.channel).cloned().collect())
            }
        }
    }

    /// The image the screen is offering, if there is one.
    pub fn chosen(&self) -> Option<Image> {
        self.on_channel().ok()?.get(self.at).cloned()
    }

    /// What the Channel row says.
    pub fn channel_label(&self) -> String {
        update::channel_label(&self.channel)
    }

    /// Move along this channel's versions.
    pub fn step_version(&mut self, forward: bool) -> bool {
        let total = self.on_channel().map(|v| v.len()).unwrap_or(0);
        if total == 0 {
            return false;
        }
        let next = step_index(self.at, total, forward);
        let moved = next != self.at;
        self.at = next;
        moved
    }

    /// Next channel, back to its newest version.
    pub fn step_channel(&mut self) {
        let channels = self.channels();
        let at = channels.iter().position(|c| *c == self.channel);
        if let Some(next) = channels.get(at.map_or(0, |i| (i + 1) % channels.len())) {
            self.channel = next.clone();
        }
        self.at = 0;
    }

    /// One PTT tap. The fifth within FORCE_WINDOW shows the build server's dev
    /// builds, which the shell is then asked for; returns whether this tap did.
    pub fn ptt(&mut self, now: std::time::Instant) -> bool {
        if self.builds.is_some() || !self.taps.tap(now) {
            return false;
        }
        self.builds = Some(None);
        self.channel = update::BUILDS.into();
        self.at = 0;
        true
    }

    pub fn reset_taps(&self) {
        self.taps.reset();
    }

    /// At the oldest version, where the left chevron goes out.
    pub fn at_start(&self) -> bool {
        let total = self.on_channel().map(|v| v.len()).unwrap_or(0);
        total == 0 || self.at + 1 >= total
    }

    /// At the newest version, where the right chevron goes out.
    pub fn at_end(&self) -> bool {
        self.at == 0
    }
}

/// What the screen shows: the version with its chevrons, the channel, a rule, and
/// then either the build's facts or how the update is getting on.
///
/// While an update runs the version is shown plain, not between chevrons: the
/// download already has its URL, and a row that invited a change it could not make
/// would be a lie.
pub(super) fn update_rows(u: &UpdateScreen, applying: &Applying) -> Vec<DetailRow> {
    if u.loading() {
        return vec![text("Checking the build server...")];
    }
    let builds = match u.on_channel() {
        Ok(builds) => builds,
        Err(why) => {
            let mut out = vec![no_version(), row("Channel", &u.channel_label()), divider()];
            out.extend(wrapped(&why));
            return out;
        }
    };
    let Some(image) = builds.get(u.at) else {
        let none = format!("no {} build to install", u.channel_label());
        return vec![no_version(), row("Channel", &u.channel_label()), divider(), text(&none)];
    };
    let version = if *applying == Applying::No {
        chevron("Version", &image.version)
    } else {
        row("Version", &image.version)
    };
    let mut out = vec![version, row("Channel", &u.channel_label()), divider()];
    match applying {
        Applying::Fetching(so_far, total) => {
            let got = update::megabytes(*so_far);
            let said =
                if *total > 0 { format!("{got} of {}", update::megabytes(*total)) } else { got };
            out.push(row("Downloading", &said));
            out.push(text("Do not power off"));
        }
        Applying::Booting => {
            out.push(row("Starting the installer", ""));
            out.push(text("Do not power off"));
        }
        Applying::Failed(e) => {
            out.push(row("Install failed", ""));
            out.extend(wrapped(e));
        }
        Applying::No => {
            if !image.revision.is_empty() {
                out.push(row("Commit", image.short()));
            }
            if image.bytes > 0 {
                out.push(row("Size", &update::megabytes(image.bytes)));
            }
            out.push(text("Reboots into the installer"));
        }
    }
    out
}

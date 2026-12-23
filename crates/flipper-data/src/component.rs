//! The parts of the system outside the profiles (the boot menu, the recovery system
//! and the MCU firmware) and where each stands against what is offered.

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Part {
    BootMenu,
    Recovery,
    Mcu,
}

impl Part {
    /// In the order they are written: the MCU last, as the installer does, so a run
    /// that fails earlier leaves its firmware alone.
    pub const ALL: [Part; 3] = [Part::BootMenu, Part::Recovery, Part::Mcu];

    pub fn label(self) -> &'static str {
        match self {
            Part::BootMenu => "Boot Menu",
            Part::Recovery => "Recovery",
            Part::Mcu => "MCU Firmware",
        }
    }

    /// What a run is doing while it is on this part.
    pub fn doing(self) -> &'static str {
        match self {
            Part::BootMenu => "Writing Boot Menu",
            Part::Recovery => "Writing Recovery",
            Part::Mcu => "Updating MCU Firmware",
        }
    }

    /// The installer's name for it in `components`, and so this one's in `updates`.
    pub fn key(self) -> &'static str {
        match self {
            Part::BootMenu => "boot-menu",
            Part::Recovery => "recovery",
            Part::Mcu => "mcu-firmware",
        }
    }
}

/// Where the parts are offered from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The update directory's channel of this name.
    Directory(String),
    /// The build server, the newest build of each builder on this branch.
    Builders(String),
}

/// A channel of the update directory, as the installer lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirChannel {
    pub id: String,
    /// Newest first: each version, and the rootfs build its profiles are from.
    pub versions: Vec<(String, u32)>,
}

impl DirChannel {
    pub fn label(&self) -> String {
        channel_label(&self.id)
    }

    /// Whether a version of this channel has its profiles from rootfs build `build`.
    pub fn has(&self, build: u32) -> bool {
        self.versions.iter().any(|(_, b)| *b == build)
    }
}

/// The channels listed first, in the installer's order; the rest follow by name.
pub const CHANNEL_ORDER: [&str; 4] = ["release", "release-candidate", "nightly", "dev"];

/// A channel's label, as the installer makes it: `release-candidate` is
/// `Release candidate`.
pub fn channel_label(id: &str) -> String {
    let name = id.replace('-', " ");
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().collect::<String>() + chars.as_str())
}

/// A file offered for a part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Build {
    /// What the row shows: the directory's version, or the builder's build number.
    pub version: String,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    /// The part's codebase's revision, when the source says it.
    pub revision: Option<String>,
    /// What the metadata partition records of it.
    pub record: String,
}

/// Where a part stands against its channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Not read yet.
    Checking,
    /// This machine has nowhere to put it.
    Absent,
    /// Nothing to offer: no build on the channel, or the server did not answer.
    Unknown(String),
    Current,
    /// Newer than what is there, or what is there could not be read.
    Offer(Build),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub part: Part,
    pub state: State,
}

impl Status {
    pub fn checking(part: Part) -> Self {
        Self { part, state: State::Checking }
    }

    pub fn offer(&self) -> Option<&Build> {
        match &self.state {
            State::Offer(b) => Some(b),
            _ => None,
        }
    }
}

/// The parts `statuses` offers something newer for, each with what it offers.
pub fn pending(statuses: &[Status]) -> Vec<(Part, Build)> {
    statuses.iter().filter_map(|s| Some((s.part, s.offer()?.clone()))).collect()
}

//! The profiles on the drive and the builds they could move to, as update-profile
//! lists them.

use crate::component::DirChannel;

/// A build some profile could move to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub number: u32,
    /// The update directory's channel it is on, or for a build only the artifact server
    /// has, the branch it was made from.
    pub branch: String,
    /// What would be downloaded for it, in bytes.
    pub bytes: u64,
    /// The kinds of profile that would move to it.
    pub kinds: Vec<String>,
}

/// One profile on the drive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    /// The subvolume, e.g. `@Desktop`.
    pub name: String,
    /// Which stock it is built from, e.g. `Desktop`.
    pub kind: String,
    pub build: u32,
    /// check-profile's word: pristine, booted, customized, packages or system.
    pub state: String,
}

/// Everything the screen shows before anything is started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub profiles: Vec<Profile>,
    /// The booted profile's subvolume, when it is one of them.
    pub booted: Option<String>,
    /// The build the booted profile's last forced update kept, to roll back to.
    pub kept: Option<u32>,
    /// Newest first, as the tool lists them.
    pub offers: Vec<Offer>,
}

impl Listing {
    /// The profiles that move to `offer`, the way the tool decides it: an updatable
    /// state and an older build, or with `force` any of them its build has a stock for.
    /// `only` narrows it to that one profile.
    pub fn going(&self, offer: &Offer, force: bool, only: Option<&str>) -> Vec<&Profile> {
        self.profiles
            .iter()
            .filter(|p| only.is_none_or(|o| p.name == o))
            .filter(|p| offer.kinds.contains(&p.kind))
            .filter(|p| force || (updatable(&p.state) && p.build < offer.number))
            .collect()
    }
}

impl Listing {
    /// The builds a version of `channel` has its profiles from, newest first; with
    /// `forced`, every one. With `only`, those that have a stock for that profile.
    pub fn offers(
        &self,
        channel: Option<&DirChannel>,
        forced: bool,
        only: Option<&Profile>,
    ) -> Vec<Offer> {
        self.offers
            .iter()
            .filter(|o| forced || channel.is_some_and(|c| c.has(o.number)))
            .filter(|o| only.is_none_or(|p| o.kinds.contains(&p.kind)))
            .cloned()
            .collect()
    }
}

/// Whether the tool will update a profile check-profile called `word`. One whose packages
/// or system files changed it updates only with --force, which drops those changes.
pub fn updatable(word: &str) -> bool {
    matches!(word, "pristine" | "booted" | "customized")
}

/// How a run started from the screen is getting on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Percent done, and the step under way.
    Working(u8, String),
    /// Finished; a line per profile saying what became of it.
    Done(Vec<String>),
    Failed(String),
}

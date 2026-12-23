//! The installer images a channel offers, for the whole-OS update.

pub use crate::fetch::{megabytes, Progress};

/// The channel the build server's builds are listed under, beside the directory's.
pub const BUILDS: &str = "build-server";

/// An image a channel is offering: what to say about it, and where to get it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Image {
    /// What the row shows: the directory's version, or for a build server build its
    /// number and the day it was built.
    pub version: String,
    pub url: String,
    /// Bytes, or 0 when the source did not say. The directory does not.
    pub bytes: u64,
    /// The source's sha256 of the file, so what arrives can be checked. Empty only
    /// when it was not published, the one case where a download is taken on trust.
    pub sha256: String,
    /// The installer revision a build server build was made from; empty for the
    /// directory's, whose version already names it.
    pub revision: String,
    /// The directory's channel id it is on, or [`BUILDS`].
    pub channel: String,
}

impl Image {
    /// The revision as git abbreviates one, which is what a person compares against
    /// a commit they are looking at.
    pub fn short(&self) -> &str {
        self.revision.get(..7).unwrap_or(&self.revision)
    }
}

/// A channel's label: the directory's as the installer makes it, and Build server.
pub fn channel_label(id: &str) -> String {
    crate::component::channel_label(id)
}

/// The channels `images` are on, in their order.
pub fn channels(images: &[Image]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in images {
        if !out.contains(&i.channel) {
            out.push(i.channel.clone());
        }
    }
    out
}

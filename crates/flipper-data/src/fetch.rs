//! Downloads, as the thread doing one reports it.

use std::path::PathBuf;

/// How far a download has got, as the thread doing it reports it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Progress {
    /// Bytes so far and, when the server said, bytes expected.
    Fetching(u64, u64),
    /// On disk at this path, and verified.
    Ready(PathBuf),
    Failed(String),
}

/// A size for the screen, in the few characters a row's right edge allows.
pub fn megabytes(bytes: u64) -> String {
    format!("{:.0}MB", bytes as f64 / 1_048_576.0)
}

//! TidySpace core engine.
//!
//! Pure Rust and UI-agnostic. Everything OS-specific goes through
//! [`platform::PlatformApi`] so the scanner, rules and memory model stay testable.

pub mod category;
pub mod cleanup;
pub mod devices;
pub mod dupes;
pub mod hardware;
pub mod index;
pub mod memory;
pub mod network;
pub mod platform;
pub mod privacy;
pub mod rules;
pub mod safety;
pub mod scanner;
pub mod settings;
pub mod startup;
#[cfg(test)]
mod test_util;

pub use category::{Category, Classifier};
pub use cleanup::{CleanupEntry, CleanupReport, SuggestOptions, UndoReport};
pub use dupes::{CloneReport, DupeProgress, DupeReport};
pub use index::{Candidate, CandidateGroup, DirListing, Index, Node, NodeKind, ScanSummary};
pub use platform::{current, PlatformApi, VolumeInfo};
pub use scanner::{Progress, ScanOptions};
pub use settings::Settings;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o error on {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("unsupported on this platform")]
    Unsupported,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Seconds since the epoch.
pub fn index_now() -> i64 {
    index::now()
}

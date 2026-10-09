//! TidySpace core engine.
//!
//! Pure Rust and UI-agnostic. Everything OS-specific goes through
//! [`platform::PlatformApi`] so the scanner, rules and memory model stay testable.

pub mod platform;

pub use platform::{current, PlatformApi, VolumeInfo};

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

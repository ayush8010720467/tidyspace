use serde::Serialize;
use std::path::Path;

#[cfg(target_os = "macos")]
mod macos;

/// Capacity of the volume containing a path, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    pub total: u64,
    /// Free space usable by an unprivileged process (`f_bavail`).
    pub available: u64,
    pub used: u64,
}

/// OS-specific operations. One implementation per platform.
pub trait PlatformApi: Send + Sync {
    fn volume_info(&self, path: &Path) -> crate::Result<VolumeInfo>;
}

/// The implementation for the platform we were compiled for.
pub fn current() -> &'static dyn PlatformApi {
    #[cfg(target_os = "macos")]
    {
        &macos::MacOs
    }
    #[cfg(not(target_os = "macos"))]
    {
        &Unsupported
    }
}

#[cfg(not(target_os = "macos"))]
struct Unsupported;

#[cfg(not(target_os = "macos"))]
impl PlatformApi for Unsupported {
    fn volume_info(&self, _path: &Path) -> crate::Result<VolumeInfo> {
        Err(crate::Error::Unsupported)
    }
}

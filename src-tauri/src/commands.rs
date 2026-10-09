//! The command surface exposed to the UI. Keep these thin: real logic lives in `tidyspace-core`.

use std::path::PathBuf;
use tidyspace_core::VolumeInfo;

/// Capacity of the volume holding the user's home folder (the APFS Data volume on macOS).
#[tauri::command]
pub fn volume_info() -> Result<VolumeInfo, String> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into());
    tidyspace_core::current()
        .volume_info(&home)
        .map_err(|e| e.to_string())
}

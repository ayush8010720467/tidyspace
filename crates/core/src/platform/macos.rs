use super::{PlatformApi, VolumeInfo};
use crate::{Error, Result};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub(super) struct MacOs;

impl PlatformApi for MacOs {
    fn volume_info(&self, path: &Path) -> Result<VolumeInfo> {
        let io_err = |source| Error::Io {
            path: path.display().to_string(),
            source,
        };
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|e| io_err(std::io::Error::new(std::io::ErrorKind::InvalidInput, e)))?;

        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: c_path is NUL-terminated and st is a valid out-pointer.
        if unsafe { libc::statfs(c_path.as_ptr(), &mut st) } != 0 {
            return Err(io_err(std::io::Error::last_os_error()));
        }

        let block = st.f_bsize as u64;
        let total = st.f_blocks * block;
        let free = st.f_bfree * block;
        Ok(VolumeInfo {
            total,
            available: st.f_bavail * block,
            used: total.saturating_sub(free),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_volume_is_sane() {
        let v = MacOs.volume_info(Path::new("/")).unwrap();
        assert!(v.total > 0);
        assert!(v.available <= v.total);
        assert!(v.used <= v.total);
    }

    #[test]
    fn missing_path_errors() {
        assert!(MacOs.volume_info(Path::new("/definitely/not/here")).is_err());
    }
}

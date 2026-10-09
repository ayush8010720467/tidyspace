use super::{DirEntry, EntryKind, PlatformApi, VolumeInfo};
use crate::{Error, Result};
use std::ffi::{CString, OsStr};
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
        let available = st.f_bavail * block;
        let purgeable = available_for_important_usage(path).map_or(0, |a| a.saturating_sub(available));
        Ok(VolumeInfo {
            total,
            available,
            used: total.saturating_sub(st.f_bfree * block),
            purgeable,
        })
    }
}

/// `NSURLVolumeAvailableCapacityForImportantUsageKey`: free space plus what macOS
/// would purge to make room. This is the number Finder shows as "Available".
fn available_for_important_usage(path: &Path) -> Option<u64> {
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSNumber, NSString, NSURLVolumeAvailableCapacityForImportantUsageKey, NSURL};

    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
        let mut value = None;
        // SAFETY: the key is a valid NSURLResourceKey and `value` receives an NSNumber.
        unsafe { url.getResourceValue_forKey_error(&mut value, NSURLVolumeAvailableCapacityForImportantUsageKey) }
            .ok()?;
        let number = value?.downcast::<NSNumber>().ok()?;
        u64::try_from(number.longLongValue()).ok()
    })
}

const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const VREG: u32 = 1;
const VDIR: u32 = 2;
const BULK_BUF: usize = 128 * 1024;

thread_local! {
    static BUF: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0; BULK_BUF]);
}

/// `getattrlistbulk(2)` directory listing. Attributes are packed per entry in a fixed
/// order (returned-attrs bitmap, error, then common/dir/file attrs by bit value), and
/// only the ones present in the returned bitmap are packed.
pub(super) fn read_dir_bulk(path: &Path, f: &mut dyn FnMut(&DirEntry)) -> std::io::Result<()> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    // SAFETY: c_path is NUL-terminated.
    let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    struct Fd(i32);
    impl Drop for Fd {
        fn drop(&mut self) {
            unsafe { libc::close(self.0) };
        }
    }
    let fd = Fd(fd);

    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS
            | ATTR_CMN_ERROR
            | libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_DEVID
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_ACCTIME
            | libc::ATTR_CMN_FILEID,
        volattr: 0,
        dirattr: libc::ATTR_DIR_MOUNTSTATUS,
        fileattr: libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_ALLOCSIZE | libc::ATTR_FILE_DATALENGTH,
        forkattr: 0,
    };

    BUF.with_borrow_mut(|buf| loop {
        // SAFETY: attrs and buf are valid for the duration of the call.
        let count = unsafe {
            libc::getattrlistbulk(
                fd.0,
                (&mut attrs as *mut libc::attrlist).cast(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
            )
        };
        if count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if count == 0 {
            return Ok(());
        }
        let mut entry_start = 0usize;
        for _ in 0..count {
            let mut r = Reader { buf, pos: entry_start };
            let len = r.u32() as usize;
            entry_start += len;
            if let Some(e) = parse_entry(&mut r) {
                f(&e);
            }
        }
    })
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let out = self.buf[self.pos..self.pos + N].try_into().unwrap();
        self.pos += N;
        out
    }
    fn u32(&mut self) -> u32 {
        u32::from_ne_bytes(self.take())
    }
    fn i32(&mut self) -> i32 {
        i32::from_ne_bytes(self.take())
    }
    fn u64(&mut self) -> u64 {
        u64::from_ne_bytes(self.take())
    }
    fn i64(&mut self) -> i64 {
        i64::from_ne_bytes(self.take())
    }
    /// `struct timespec`, seconds only.
    fn timespec(&mut self) -> i64 {
        let secs = self.i64();
        self.i64();
        secs
    }
}

fn parse_entry<'a>(r: &mut Reader<'a>) -> Option<DirEntry<'a>> {
    let common = r.u32();
    let _vol = r.u32();
    let dir = r.u32();
    let file = r.u32();
    let _fork = r.u32();
    let has = |set: u32, bit: u32| set & bit != 0;

    if has(common, ATTR_CMN_ERROR) && r.u32() != 0 {
        return None;
    }
    if !has(common, libc::ATTR_CMN_NAME) {
        return None;
    }
    let name_ref = r.pos;
    let name_off = r.i32();
    let name_len = r.u32() as usize;
    let start = (name_ref as isize + name_off as isize) as usize;
    // attr_length includes the trailing NUL.
    let name = OsStr::from_bytes(&r.buf[start..start + name_len.saturating_sub(1)]);

    let dev = if has(common, libc::ATTR_CMN_DEVID) { r.i32() as u32 as u64 } else { 0 };
    let objtype = if has(common, libc::ATTR_CMN_OBJTYPE) { r.u32() } else { 0 };
    let mtime = if has(common, libc::ATTR_CMN_MODTIME) { r.timespec() } else { 0 };
    let atime = if has(common, libc::ATTR_CMN_ACCTIME) { r.timespec() } else { 0 };
    let ino = if has(common, libc::ATTR_CMN_FILEID) { r.u64() } else { 0 };
    let mount_point = has(dir, libc::ATTR_DIR_MOUNTSTATUS) && r.u32() & libc::DIR_MNTSTATUS_MNTPOINT != 0;
    let nlink = if has(file, libc::ATTR_FILE_LINKCOUNT) { r.u32() } else { 1 };
    let alloc = if has(file, libc::ATTR_FILE_ALLOCSIZE) { r.i64().max(0) as u64 } else { 0 };
    let size = if has(file, libc::ATTR_FILE_DATALENGTH) { r.i64().max(0) as u64 } else { 0 };

    let kind = match objtype {
        VREG => EntryKind::File,
        VDIR => EntryKind::Dir,
        _ => EntryKind::Other,
    };
    Some(DirEntry { name, kind, dev, ino, nlink, alloc, size, mtime, atime, mount_point })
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
        assert!(v.available + v.purgeable <= v.total);
    }

    /// The packed-buffer parser must agree with lstat for every entry.
    #[test]
    fn bulk_listing_matches_std() {
        use std::collections::BTreeMap;
        let dirs = [Path::new("/Applications"), Path::new("/usr/lib"), Path::new("/private/etc")];
        for dir in dirs {
            let mut bulk = BTreeMap::new();
            read_dir_bulk(dir, &mut |e| {
                bulk.insert(e.name.to_owned(), (e.kind, e.alloc, e.size, e.mtime, e.ino, e.nlink));
            })
            .unwrap();
            let mut std = BTreeMap::new();
            super::super::read_dir_std(dir, &mut |e| {
                std.insert(e.name.to_owned(), (e.kind, e.alloc, e.size, e.mtime, e.ino, e.nlink));
            })
            .unwrap();
            assert!(!bulk.is_empty(), "{dir:?} listed nothing");
            for (name, (kind, alloc, size, mtime, ino, nlink)) in &std {
                let b = bulk.get(name).unwrap_or_else(|| panic!("{name:?} missing from bulk listing"));
                assert_eq!(b.0, *kind, "{name:?} kind");
                assert_eq!(b.4, *ino, "{name:?} ino");
                assert_eq!(b.3, *mtime, "{name:?} mtime");
                if *kind == EntryKind::File {
                    assert_eq!((b.1, b.2, b.5), (*alloc, *size, *nlink), "{name:?} alloc/size/nlink");
                }
            }
            assert_eq!(bulk.len(), std.len(), "{dir:?} entry count");
        }
    }

    #[test]
    fn missing_path_errors() {
        assert!(MacOs.volume_info(Path::new("/definitely/not/here")).is_err());
    }
}

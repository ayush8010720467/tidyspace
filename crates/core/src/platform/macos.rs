use super::{CloneInfo, DirEntry, EntryKind, PlatformApi, VolumeInfo};
use crate::{Error, Result};
use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub(super) struct MacOs;

impl PlatformApi for MacOs {
    fn last_opened(&self, roots: &[PathBuf]) -> Vec<(PathBuf, i64)> {
        spotlight::last_used(roots)
    }

    fn bundle_identifier(&self, app: &Path) -> Option<String> {
        use objc2::rc::autoreleasepool;
        use objc2_foundation::{NSBundle, NSString};
        autoreleasepool(|_| {
            let bundle = NSBundle::bundleWithPath(&NSString::from_str(app.to_str()?))?;
            Some(bundle.bundleIdentifier()?.to_string())
        })
    }

    fn is_system_protected(&self, path: &Path) -> bool {
        use std::os::macos::fs::MetadataExt;
        const UF_IMMUTABLE: u32 = 0x0000_0002;
        const UF_APPEND: u32 = 0x0000_0004;
        const SF_IMMUTABLE: u32 = 0x0002_0000;
        const SF_APPEND: u32 = 0x0004_0000;
        const SF_RESTRICTED: u32 = 0x0008_0000;
        const SF_NOUNLINK: u32 = 0x0010_0000;
        let mask = UF_IMMUTABLE | UF_APPEND | SF_IMMUTABLE | SF_APPEND | SF_RESTRICTED | SF_NOUNLINK;
        std::fs::symlink_metadata(path).is_ok_and(|m| m.st_flags() & mask != 0)
    }

    fn clone_info(&self, path: &Path) -> Option<CloneInfo> {
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut attrs = libc::attrlist {
            bitmapcount: libc::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
            volattr: 0,
            dirattr: 0,
            fileattr: 0,
            // Extended common attributes travel in the fork slot.
            forkattr: libc::ATTR_CMNEXT_PRIVATESIZE | libc::ATTR_CMNEXT_CLONEID,
        };
        let mut buf = [0u8; 64];
        // SAFETY: attrs and buf are valid for the call; c_path is NUL-terminated.
        let rc = unsafe {
            libc::getattrlist(
                c_path.as_ptr(),
                (&mut attrs as *mut libc::attrlist).cast(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                libc::FSOPT_ATTR_CMN_EXTENDED | libc::FSOPT_NOFOLLOW,
            )
        };
        if rc != 0 {
            return None;
        }
        let mut r = Reader { buf: &buf, pos: 4 }; // skip the length
        let (_common, _vol, _dir, _file, fork) = (r.u32(), r.u32(), r.u32(), r.u32(), r.u32());
        let private = (fork & libc::ATTR_CMNEXT_PRIVATESIZE != 0).then(|| r.i64().max(0) as u64)?;
        let clone_id = if fork & libc::ATTR_CMNEXT_CLONEID != 0 { r.u64() } else { 0 };
        Some(CloneInfo { private_size: private, clone_id })
    }

    fn clone_file(&self, src: &Path, dst: &Path) -> std::result::Result<(), String> {
        const CLONE_NOFOLLOW: u32 = 0x0001;
        let src = CString::new(src.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let dst = CString::new(dst.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: both paths are NUL-terminated.
        if unsafe { libc::clonefile(src.as_ptr(), dst.as_ptr(), CLONE_NOFOLLOW) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }

    fn move_to_trash(&self, path: &Path) -> std::result::Result<PathBuf, String> {
        use objc2::rc::autoreleasepool;
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        autoreleasepool(|_| {
            let path_str = path.to_str().ok_or("Path isn't valid UTF-8")?;
            let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
            let mut resulting = None;
            NSFileManager::defaultManager()
                .trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting))
                .map_err(|e| e.localizedDescription().to_string())?;
            resulting
                .and_then(|u| u.path())
                .map(|p| PathBuf::from(p.to_string()))
                .ok_or_else(|| "Moved to the Trash, but macOS didn't report where".to_string())
        })
    }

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

/// Spotlight's `kMDItemLastUsedDate`, which LaunchServices sets whenever the user
/// opens a file or launches an app. One synchronous metadata query covers all roots.
mod spotlight {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    type CFTypeRef = *const c_void;
    type CFIndex = isize;
    /// Seconds between 1970-01-01 and Core Foundation's 2001-01-01 epoch.
    const CF_EPOCH_OFFSET: f64 = 978_307_200.0;
    const UTF8: u32 = 0x0800_0100;
    const MD_QUERY_SYNCHRONOUS: u32 = 1;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeArrayCallBacks: c_void;
        fn CFStringCreateWithCString(alloc: CFTypeRef, s: *const c_char, encoding: u32) -> CFTypeRef;
        fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, len: CFIndex, encoding: u32) -> bool;
        fn CFArrayCreate(alloc: CFTypeRef, values: *const CFTypeRef, n: CFIndex, cb: *const c_void) -> CFTypeRef;
        fn CFDateGetAbsoluteTime(date: CFTypeRef) -> f64;
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFDateGetTypeID() -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFRelease(cf: CFTypeRef);
    }

    #[link(name = "CoreServices", kind = "framework")]
    extern "C" {
        fn MDQueryCreate(alloc: CFTypeRef, query: CFTypeRef, value_list: CFTypeRef, sort: CFTypeRef) -> CFTypeRef;
        fn MDQuerySetSearchScope(query: CFTypeRef, scope: CFTypeRef, options: u32);
        fn MDQueryExecute(query: CFTypeRef, options: u32) -> bool;
        fn MDQueryGetResultCount(query: CFTypeRef) -> CFIndex;
        fn MDQueryGetAttributeValueOfResultAtIndex(query: CFTypeRef, name: CFTypeRef, idx: CFIndex) -> CFTypeRef;
        fn MDQueryGetResultAtIndex(query: CFTypeRef, idx: CFIndex) -> CFTypeRef;
        fn MDItemCopyAttribute(item: CFTypeRef, name: CFTypeRef) -> CFTypeRef;
    }

    /// Owned CF object, released on drop.
    struct Cf(CFTypeRef);
    impl Drop for Cf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) }
            }
        }
    }

    fn cf_string(s: &[u8]) -> Option<Cf> {
        let c = CString::new(s).ok()?;
        let r = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) };
        (!r.is_null()).then_some(Cf(r))
    }

    fn cf_array(items: &[&Cf]) -> Cf {
        let ptrs: Vec<CFTypeRef> = items.iter().map(|c| c.0).collect();
        Cf(unsafe { CFArrayCreate(std::ptr::null(), ptrs.as_ptr(), ptrs.len() as CFIndex, &kCFTypeArrayCallBacks) })
    }

    fn string_value(v: CFTypeRef) -> Option<String> {
        if v.is_null() || unsafe { CFGetTypeID(v) != CFStringGetTypeID() } {
            return None;
        }
        let mut buf = vec![0 as c_char; 4096];
        unsafe { CFStringGetCString(v, buf.as_mut_ptr(), buf.len() as CFIndex, UTF8) }
            .then(|| unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned())
    }

    pub(super) fn last_used(roots: &[PathBuf]) -> Vec<(PathBuf, i64)> {
        let (Some(query_str), Some(path_key), Some(date_key)) =
            (cf_string(b"kMDItemLastUsedDate == *"), cf_string(b"kMDItemPath"), cf_string(b"kMDItemLastUsedDate"))
        else {
            return Vec::new();
        };
        let scope_items: Vec<Cf> = roots.iter().filter_map(|r| cf_string(r.as_os_str().as_bytes())).collect();
        let scope = cf_array(&scope_items.iter().collect::<Vec<_>>());
        // kMDItemPath can't be prefetched through the value list (it always comes back
        // NULL), so only the date is; the path is copied from each result item.
        let value_list = cf_array(&[&date_key]);

        let query = Cf(unsafe { MDQueryCreate(std::ptr::null(), query_str.0, value_list.0, std::ptr::null()) });
        if query.0.is_null() {
            return Vec::new();
        }
        unsafe { MDQuerySetSearchScope(query.0, scope.0, 0) };
        if !unsafe { MDQueryExecute(query.0, MD_QUERY_SYNCHRONOUS) } {
            return Vec::new();
        }

        let count = unsafe { MDQueryGetResultCount(query.0) };
        let mut out = Vec::with_capacity(count.max(0) as usize);
        for i in 0..count {
            // "Get" rule: the date and item are owned by the query, so not released here.
            let date = unsafe { MDQueryGetAttributeValueOfResultAtIndex(query.0, date_key.0, i) };
            if date.is_null() || unsafe { CFGetTypeID(date) != CFDateGetTypeID() } {
                continue;
            }
            let item = unsafe { MDQueryGetResultAtIndex(query.0, i) };
            if item.is_null() {
                continue;
            }
            let path = Cf(unsafe { MDItemCopyAttribute(item, path_key.0) });
            if let Some(path) = string_value(path.0) {
                let secs = unsafe { CFDateGetAbsoluteTime(date) } + CF_EPOCH_OFFSET;
                out.push((PathBuf::from(path), secs as i64));
            }
        }
        out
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
    fn spotlight_query_runs() {
        // Content depends on the machine; this checks the FFI round-trip doesn't crash
        // and returns sane dates for anything it finds.
        let found = MacOs.last_opened(&[PathBuf::from("/Applications")]);
        // Every Mac has launched at least one app from /Applications (Spotlight is
        // rarely fully disabled; if it is, this machine can't exercise the query).
        if std::process::Command::new("mdutil").args(["-s", "/"]).output().is_ok_and(|o| {
            String::from_utf8_lossy(&o.stdout).contains("Indexing enabled")
        }) {
            assert!(!found.is_empty(), "Spotlight is on but returned no last-used items");
        }
        for (path, when) in &found {
            assert!(path.starts_with("/Applications"), "{path:?}");
            assert!(*when > 946_684_800, "{path:?} at {when}"); // after 2000-01-01
        }
    }

    #[test]
    fn apple_apps_have_apple_bundle_ids() {
        // Every macOS install has these.
        let id = MacOs.bundle_identifier(Path::new("/System/Applications/Calculator.app"));
        assert_eq!(id.as_deref(), Some("com.apple.calculator"));
        assert_eq!(MacOs.bundle_identifier(Path::new("/definitely/not/here.app")), None);
    }

    #[test]
    fn system_files_are_protected() {
        assert!(MacOs.is_system_protected(Path::new("/System/Applications/Calculator.app")));
        // (The temp folder itself is flagged no-unlink, so test a file inside it.)
        let f = std::env::temp_dir().join(format!("tidyspace-flags-{}", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        assert!(!MacOs.is_system_protected(&f));
        std::fs::remove_file(&f).unwrap();
    }

    /// Touches the real Trash, so it only runs on request:
    /// `cargo test -p tidyspace-core real_trash -- --ignored`. Leaves nothing behind.
    #[test]
    #[ignore]
    fn real_trash_round_trip() {
        let f = std::env::temp_dir().join(format!("tidyspace-trash-test-{}.txt", std::process::id()));
        std::fs::write(&f, b"tidyspace").unwrap();
        let trashed = MacOs.move_to_trash(&f).expect("move to Trash");
        assert!(!f.exists());
        assert!(trashed.exists(), "{trashed:?} should be in the Trash");
        assert!(trashed.components().any(|c| c.as_os_str() == ".Trash" || c.as_os_str() == ".Trashes"), "{trashed:?}");
        std::fs::rename(&trashed, &f).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"tidyspace");
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn clones_share_their_blocks() {
        let dir = crate::test_util::TempDir::new();
        let (a, b, c) = (dir.0.join("a"), dir.0.join("b"), dir.0.join("c"));
        std::fs::write(&a, vec![42u8; 1 << 20]).unwrap();
        std::fs::write(&c, vec![42u8; 1 << 20]).unwrap(); // same bytes, separate copy
        MacOs.clone_file(&a, &b).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());

        let (ia, ib, ic) = (MacOs.clone_info(&a).unwrap(), MacOs.clone_info(&b).unwrap(), MacOs.clone_info(&c).unwrap());
        assert_eq!(ia.clone_id, ib.clone_id, "clones share a clone id");
        assert_ne!(ia.clone_id, ic.clone_id);
        assert_eq!(ib.private_size, 0, "deleting a clone frees nothing");
        assert!(ic.private_size >= 1 << 20, "a real copy frees its size");
        assert!(MacOs.clone_file(&a, &b).is_err(), "never overwrites an existing file");
    }

    #[test]
    fn missing_path_errors() {
        assert!(MacOs.volume_info(Path::new("/definitely/not/here")).is_err());
    }
}

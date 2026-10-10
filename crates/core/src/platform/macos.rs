use super::{CloneInfo, DirEntry, EntryKind, PlatformApi, ProcessInfo, RunningApp, VolumeInfo};
use crate::memory::{Pressure, SystemMemory};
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

    // libc marks its mach bindings deprecated in favour of the `mach2` crate; they're
    // still correct, and two calls don't justify another dependency.
    #[allow(deprecated)]
    fn system_memory(&self) -> Option<SystemMemory> {
        let total: u64 = sysctl("hw.memsize")?;
        let page: u64 = sysctl::<u32>("vm.pagesize").map(u64::from).or_else(|| sysctl::<u64>("vm.pagesize"))?;
        let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
        let mut count = (std::mem::size_of::<libc::vm_statistics64>() / std::mem::size_of::<libc::integer_t>()) as u32;
        // SAFETY: vm is a valid out-buffer of `count` integers.
        let kr = unsafe {
            libc::host_statistics64(libc::mach_host_self(), libc::HOST_VM_INFO64, (&mut vm as *mut libc::vm_statistics64).cast(), &mut count)
        };
        if kr != 0 {
            return None;
        }
        let pages = |n: u32| u64::from(n) * page;
        // Activity Monitor's definitions.
        let app = pages(vm.internal_page_count.saturating_sub(vm.purgeable_count));
        let wired = pages(vm.wire_count);
        let compressed = pages(vm.compressor_page_count);
        let swap: Option<libc::xsw_usage> = sysctl("vm.swapusage");
        let pressure = match sysctl::<i32>("kern.memorystatus_vm_pressure_level") {
            Some(4) => Pressure::Critical,
            Some(2) => Pressure::Warning,
            _ => Pressure::Normal,
        };
        Some(SystemMemory {
            total,
            used: app + wired + compressed,
            app,
            wired,
            compressed,
            cached: pages(vm.external_page_count) + pages(vm.purgeable_count),
            swap_used: swap.map_or(0, |s| s.xsu_used),
            pressure,
        })
    }

    fn current_uid(&self) -> u32 {
        unsafe { libc::getuid() }
    }

    fn list_processes(&self) -> Vec<ProcessInfo> {
        let mut pids = vec![0i32; 4096];
        // SAFETY: the buffer holds `len` bytes of pids.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as i32) };
        if n <= 0 {
            return Vec::new();
        }
        pids.truncate(n as usize);
        pids.into_iter().filter(|p| *p > 0).filter_map(|p| self.process_info(p)).collect()
    }

    fn running_executables(&self) -> std::collections::HashSet<PathBuf> {
        let mut pids = vec![0i32; 4096];
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as i32) };
        pids.truncate(n.max(0) as usize);
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        pids.into_iter()
            .filter_map(|pid| {
                let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
                (len > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..len as usize])))
            })
            .collect()
    }

    fn process_info(&self, pid: i32) -> Option<ProcessInfo> {
        let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: bsd is a valid out-buffer of `size` bytes.
        if unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut bsd as *mut libc::proc_bsdinfo).cast(), size) } != size {
            return None;
        }
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: buf is valid for its length.
        let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if len <= 0 {
            return None;
        }
        buf.truncate(len as usize);
        let mut ri: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        // SAFETY: ri is a valid rusage_info_v4 out-buffer. Fails for other users' processes.
        let (footprint, cpu_ns) =
            if unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, (&mut ri as *mut libc::rusage_info_v4).cast()) } == 0 {
                (ri.ri_phys_footprint, abs_to_ns(ri.ri_user_time + ri.ri_system_time))
            } else {
                (0, 0)
            };
        Some(ProcessInfo {
            pid,
            ppid: bsd.pbi_ppid as i32,
            uid: bsd.pbi_uid,
            path: PathBuf::from(std::ffi::OsStr::from_bytes(&buf)),
            footprint,
            cpu_ns,
            started: bsd.pbi_start_tvsec as i64,
        })
    }

    fn running_app(&self, pid: i32) -> Option<RunningApp> {
        use objc2::rc::autoreleasepool;
        use objc2_app_kit::NSRunningApplication;
        autoreleasepool(|_| {
            let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
            Some(RunningApp {
                name: app.localizedName().map(|n| n.to_string()),
                bundle_id: app.bundleIdentifier().map(|n| n.to_string()),
                policy: app.activationPolicy().0,
            })
        })
    }

    fn frontmost_pid(&self) -> Option<i32> {
        use objc2::rc::autoreleasepool;
        use objc2_app_kit::NSWorkspace;
        autoreleasepool(|_| NSWorkspace::sharedWorkspace().frontmostApplication().map(|a| a.processIdentifier()))
    }

    fn hardware_report(&self) -> crate::hardware::HardwareReport {
        let (battery, disk) = std::thread::scope(|s| {
            let battery = s.spawn(hardware::battery);
            let disk = s.spawn(hardware::disk);
            (battery.join().ok().flatten(), disk.join().ok().flatten())
        });
        crate::hardware::HardwareReport { battery, disk, displays: hardware::displays() }
    }

    fn all_pids(&self) -> std::collections::HashSet<i32> {
        let mut pids = vec![0i32; 4096];
        // SAFETY: the buffer holds `len` bytes of pids.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as i32) };
        pids.truncate(n.max(0) as usize);
        pids.into_iter().filter(|p| *p > 0).collect()
    }

    fn process_path(&self, pid: i32) -> Option<PathBuf> {
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: buf is valid for its length.
        let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        (len > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..len as usize])))
    }

    fn responsible_pid(&self, pid: i32) -> Option<i32> {
        // SPI, looked up at runtime so a future macOS without it just loses attribution.
        type F = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;
        static FUNC: std::sync::OnceLock<Option<F>> = std::sync::OnceLock::new();
        let f = (*FUNC.get_or_init(|| {
            let name = CString::new("responsibility_get_pid_responsible_for_pid").ok()?;
            // SAFETY: dlsym with a valid C string; the symbol has this signature.
            let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
            (!sym.is_null()).then(|| unsafe { std::mem::transmute::<*mut libc::c_void, F>(sym) })
        }))?;
        let r = unsafe { f(pid) };
        (r > 0 && r != pid).then_some(r)
    }

    fn app_path_for_bundle_id(&self, bundle_id: &str) -> Option<PathBuf> {
        use objc2::rc::autoreleasepool;
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::NSString;
        autoreleasepool(|_| {
            let url = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))?;
            Some(PathBuf::from(url.path()?.to_string()))
        })
    }

    fn interface_counters(&self) -> Vec<crate::network::InterfaceCounters> {
        let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
        let mut len = 0usize;
        // SAFETY: size query, then a buffer of that size.
        if unsafe { libc::sysctl(mib.as_mut_ptr(), 6, std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0) } != 0 {
            return Vec::new();
        }
        let mut buf = vec![0u8; len];
        if unsafe { libc::sysctl(mib.as_mut_ptr(), 6, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) } != 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut off = 0usize;
        while off + std::mem::size_of::<libc::if_msghdr>() <= len {
            // SAFETY: each routing message starts with ifm_msglen/ifm_type; bounds checked.
            let hdr = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const libc::if_msghdr) };
            let msglen = hdr.ifm_msglen as usize;
            if msglen == 0 {
                break;
            }
            if hdr.ifm_type as i32 == libc::RTM_IFINFO2 && off + std::mem::size_of::<libc::if_msghdr2>() <= len {
                let m = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const libc::if_msghdr2) };
                let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
                if !unsafe { libc::if_indextoname(u32::from(m.ifm_index), name.as_mut_ptr()) }.is_null() {
                    out.push(crate::network::InterfaceCounters {
                        name: unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_string_lossy().into_owned(),
                        bytes_in: m.ifm_data.ifi_ibytes,
                        bytes_out: m.ifm_data.ifi_obytes,
                        up: m.ifm_flags & libc::IFF_UP != 0,
                    });
                }
            }
            off += msglen;
        }
        out
    }

    fn nettop(&self, connections: bool) -> Option<String> {
        let mut cmd = std::process::Command::new("/usr/bin/nettop");
        // `-t external`: real network interfaces only, so local traffic between processes
        // (dev servers, app helpers on 127.0.0.1) isn't counted as internet use.
        cmd.args(["-L", "1", "-x", "-t", "external"]);
        if connections {
            cmd.args(["-J", "state,bytes_in,bytes_out"]);
        } else {
            cmd.args(["-P", "-J", "bytes_in,bytes_out"]);
        }
        let out = cmd.output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn devices(&self, kind: crate::devices::DeviceKind) -> Option<Vec<crate::devices::Device>> {
        use crate::devices::DeviceKind::*;
        match kind {
            Usb => Some(attached::usb()),
            Storage => Some(attached::volumes()),
            Display => Some(attached::displays()),
            Audio => Some(attached::audio()),
            Network => Some(attached::network()),
            Power => Some(attached::power()),
            Bluetooth => attached::bluetooth(),
        }
    }

    fn sensors(&self) -> crate::privacy::SensorReading {
        sensors::read()
    }

    fn has_full_disk_access(&self) -> bool {
        // The privacy database is readable only with Full Disk Access. Opening it reads
        // nothing; it's the standard probe.
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let probe = home.join("Library/Application Support/com.apple.TCC/TCC.db");
        match std::fs::File::open(&probe) {
            Ok(_) => true,
            Err(e) => e.kind() != std::io::ErrorKind::PermissionDenied,
        }
    }

    fn process_name(&self, pid: i32) -> Option<String> {
        // KERN_PROCARGS2: argc, the exec path, padding NULs, then argv.
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut buf = vec![0u8; 8192];
        let mut len = buf.len();
        // SAFETY: buf is valid for `len` bytes.
        let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
        if rc != 0 || len < 4 {
            return None;
        }
        let rest = &buf[4..len];
        let after_exec = rest.iter().position(|b| *b == 0)?;
        let argv0_start = after_exec + rest[after_exec..].iter().position(|b| *b != 0)?;
        let argv0_end = argv0_start + rest[argv0_start..].iter().position(|b| *b == 0)?;
        let argv0 = std::str::from_utf8(&rest[argv0_start..argv0_end]).ok()?;
        Path::new(argv0).file_name().map(|n| n.to_string_lossy().trim_start_matches('-').to_string())
    }

    fn terminate_app(&self, pid: i32, force: bool) -> bool {
        use objc2::rc::autoreleasepool;
        use objc2_app_kit::NSRunningApplication;
        autoreleasepool(|_| {
            NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                .is_some_and(|app| if force { app.forceTerminate() } else { app.terminate() })
        })
    }

    fn signal(&self, pid: i32, force: bool) -> bool {
        // SAFETY: plain syscall; the caller verified the pid's identity just before.
        unsafe { libc::kill(pid, if force { libc::SIGKILL } else { libc::SIGTERM }) == 0 }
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

/// Reads a fixed-size sysctl value by name.
fn sysctl<T: Copy>(name: &str) -> Option<T> {
    let name = CString::new(name).ok()?;
    let mut value: std::mem::MaybeUninit<T> = std::mem::MaybeUninit::uninit();
    let mut len = std::mem::size_of::<T>();
    // SAFETY: value is a valid out-buffer of `len` bytes; the size check guards the read.
    let rc = unsafe { libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
    (rc == 0 && len == std::mem::size_of::<T>()).then(|| unsafe { value.assume_init() })
}

/// Mach absolute time units to nanoseconds (1:1 on Intel, 125:3 on Apple silicon).
#[allow(deprecated)] // see system_memory
fn abs_to_ns(t: u64) -> u64 {
    static TIMEBASE: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    let (numer, denom) = *TIMEBASE.get_or_init(|| {
        let mut tb = libc::mach_timebase_info { numer: 1, denom: 1 };
        unsafe { libc::mach_timebase_info(&mut tb) };
        (u64::from(tb.numer), u64::from(tb.denom.max(1)))
    });
    (t as u128 * numer as u128 / denom as u128) as u64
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

/// Camera (CoreMediaIO) and microphone (CoreAudio) activity. Querying these needs no
/// permission for the microphone; macOS hides cameras from apps without camera access.
mod sensors {
    use crate::privacy::SensorReading;
    use std::ffi::c_void;

    const fn fourcc(b: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*b)
    }
    const SYSTEM_OBJECT: u32 = 1;
    const SCOPE_GLOBAL: u32 = fourcc(b"glob");

    #[repr(C)]
    struct Address {
        selector: u32,
        scope: u32,
        element: u32,
    }
    const fn addr(selector: &[u8; 4]) -> Address {
        Address { selector: fourcc(selector), scope: SCOPE_GLOBAL, element: 0 }
    }

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyDataSize(obj: u32, a: *const Address, qs: u32, q: *const c_void, size: *mut u32) -> i32;
        fn AudioObjectGetPropertyData(obj: u32, a: *const Address, qs: u32, q: *const c_void, size: *mut u32, out: *mut c_void) -> i32;
    }
    #[link(name = "CoreMediaIO", kind = "framework")]
    extern "C" {
        fn CMIOObjectGetPropertyDataSize(obj: u32, a: *const Address, qs: u32, q: *const c_void, size: *mut u32) -> i32;
        fn CMIOObjectGetPropertyData(obj: u32, a: *const Address, qs: u32, q: *const c_void, size: u32, used: *mut u32, out: *mut c_void) -> i32;
    }

    fn audio_u32(obj: u32, sel: &[u8; 4]) -> Option<u32> {
        let mut v = 0u32;
        let mut size = 4u32;
        // SAFETY: v is a valid 4-byte out-buffer.
        (unsafe { AudioObjectGetPropertyData(obj, &addr(sel), 0, std::ptr::null(), &mut size, (&mut v as *mut u32).cast()) } == 0)
            .then_some(v)
    }

    fn audio_list(obj: u32, sel: &[u8; 4]) -> Vec<u32> {
        let a = addr(sel);
        let mut size = 0u32;
        // SAFETY: size query, then a buffer of that many u32s.
        if unsafe { AudioObjectGetPropertyDataSize(obj, &a, 0, std::ptr::null(), &mut size) } != 0 {
            return Vec::new();
        }
        let mut v = vec![0u32; size as usize / 4];
        if unsafe { AudioObjectGetPropertyData(obj, &a, 0, std::ptr::null(), &mut size, v.as_mut_ptr().cast()) } != 0 {
            return Vec::new();
        }
        v.truncate(size as usize / 4);
        v
    }

    pub fn read() -> SensorReading {
        // Microphone: per-process input (macOS 14.2+), else "the default input is running".
        let processes = audio_list(SYSTEM_OBJECT, b"prs#");
        let (mic_on, mic_pids) = if !processes.is_empty() {
            let pids: Vec<i32> = processes
                .iter()
                .filter(|p| audio_u32(**p, b"piri") == Some(1))
                .filter_map(|p| audio_u32(*p, b"ppid").map(|v| v as i32))
                .collect();
            (!pids.is_empty(), Some(pids))
        } else {
            let running = audio_u32(SYSTEM_OBJECT, b"dIn ").and_then(|dev| audio_u32(dev, b"gone")) == Some(1);
            (running, None)
        };

        // Camera: any device "running somewhere".
        let a = addr(b"dev#");
        let mut size = 0u32;
        let mut cams = Vec::new();
        // SAFETY: size query, then a buffer of that many device ids.
        if unsafe { CMIOObjectGetPropertyDataSize(SYSTEM_OBJECT, &a, 0, std::ptr::null(), &mut size) } == 0 && size > 0 {
            cams = vec![0u32; size as usize / 4];
            let mut used = 0u32;
            if unsafe { CMIOObjectGetPropertyData(SYSTEM_OBJECT, &a, 0, std::ptr::null(), size, &mut used, cams.as_mut_ptr().cast()) } != 0 {
                cams.clear();
            }
            cams.truncate(used as usize / 4);
        }
        let camera_on = cams.iter().any(|d| {
            let mut v = 0u32;
            let mut used = 0u32;
            // SAFETY: v is a valid 4-byte out-buffer.
            let rc = unsafe { CMIOObjectGetPropertyData(*d, &addr(b"gone"), 0, std::ptr::null(), 4, &mut used, (&mut v as *mut u32).cast()) };
            rc == 0 && v != 0
        });
        SensorReading { cameras_visible: cams.len(), camera_on, mic_on, mic_pids }
    }
}

/// Readers for the device tracker. All are cheap except Bluetooth (~0.3 s), which the
/// caller polls rarely.
mod attached {
    use crate::devices::{is_builtin_port, parse_bluetooth, parse_hardware_ports, Device, DeviceKind};
    use std::ffi::{c_char, c_void, CStr, CString};

    type CFTypeRef = *const c_void;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
        fn IOServiceGetMatchingServices(main_port: u32, matching: CFTypeRef, existing: *mut u32) -> i32;
        fn IOIteratorNext(iter: u32) -> u32;
        fn IOObjectRelease(obj: u32) -> i32;
        fn IORegistryEntryCreateCFProperty(entry: u32, key: CFTypeRef, alloc: CFTypeRef, options: u32) -> CFTypeRef;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(alloc: CFTypeRef, s: *const c_char, enc: u32) -> CFTypeRef;
        fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, len: isize, enc: u32) -> bool;
        fn CFNumberGetValue(n: CFTypeRef, kind: isize, out: *mut c_void) -> bool;
        fn CFBooleanGetValue(b: CFTypeRef) -> bool;
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFRelease(cf: CFTypeRef);
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
        fn CGDisplayIsBuiltin(d: u32) -> u32;
        fn CGDisplayVendorNumber(d: u32) -> u32;
        fn CGDisplayModelNumber(d: u32) -> u32;
        fn CGDisplaySerialNumber(d: u32) -> u32;
        fn CGDisplayPixelsWide(d: u32) -> usize;
        fn CGDisplayPixelsHigh(d: u32) -> usize;
    }
    const UTF8: u32 = 0x0800_0100;

    struct Cf(CFTypeRef);
    impl Drop for Cf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) }
            }
        }
    }

    fn cfstr(s: &str) -> Cf {
        let c = CString::new(s).unwrap_or_default();
        Cf(unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) })
    }

    fn to_string(v: CFTypeRef) -> Option<String> {
        if v.is_null() || unsafe { CFGetTypeID(v) } != unsafe { CFStringGetTypeID() } {
            return None;
        }
        let mut buf = [0 as c_char; 512];
        unsafe { CFStringGetCString(v, buf.as_mut_ptr(), buf.len() as isize, UTF8) }
            .then(|| unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().trim().to_string())
    }

    /// One registry property as text (strings, numbers and booleans).
    fn prop(entry: u32, key: &str) -> Option<String> {
        let k = cfstr(key);
        let v = Cf(unsafe { IORegistryEntryCreateCFProperty(entry, k.0, std::ptr::null(), 0) });
        if v.0.is_null() {
            return None;
        }
        let t = unsafe { CFGetTypeID(v.0) };
        if t == unsafe { CFStringGetTypeID() } {
            to_string(v.0)
        } else if t == unsafe { CFNumberGetTypeID() } {
            let mut n: i64 = 0;
            unsafe { CFNumberGetValue(v.0, 4, (&mut n as *mut i64).cast()) }.then(|| n.to_string())
        } else if t == unsafe { CFBooleanGetTypeID() } {
            Some(if unsafe { CFBooleanGetValue(v.0) } { "Yes" } else { "No" }.to_string())
        } else {
            None
        }
    }

    pub fn usb() -> Vec<Device> {
        let mut out = Vec::new();
        let name = CString::new("IOUSBHostDevice").unwrap();
        let mut iter = 0u32;
        // SAFETY: the matching dictionary is consumed by the call; iter is released below.
        if unsafe { IOServiceGetMatchingServices(0, IOServiceMatching(name.as_ptr()), &mut iter) } != 0 {
            return out;
        }
        loop {
            let entry = unsafe { IOIteratorNext(iter) };
            if entry == 0 {
                break;
            }
            let product = prop(entry, "USB Product Name").or_else(|| prop(entry, "kUSBProductString"));
            let vendor = prop(entry, "USB Vendor Name").or_else(|| prop(entry, "kUSBVendorString"));
            let vid = prop(entry, "idVendor").unwrap_or_default();
            let pid = prop(entry, "idProduct").unwrap_or_default();
            let serial = prop(entry, "USB Serial Number").or_else(|| prop(entry, "kUSBSerialNumberString")).unwrap_or_default();
            let location = prop(entry, "locationID").unwrap_or_default();
            let built_in = prop(entry, "Built-In").as_deref() == Some("Yes") || prop(entry, "non-removable").as_deref() == Some("yes");
            let speed = match prop(entry, "Device Speed").and_then(|s| s.parse::<i64>().ok()) {
                Some(0) => "USB 1 (1.5 Mb/s)",
                Some(1) => "USB 1 (12 Mb/s)",
                Some(2) => "USB 2 (480 Mb/s)",
                Some(3) => "USB 3 (5 Gb/s)",
                Some(4) => "USB 3 (10 Gb/s)",
                _ => "",
            };
            unsafe { IOObjectRelease(entry) };
            // Hubs and controllers without a product name aren't interesting on their own.
            let Some(product) = product else { continue };
            // A serial identifies the exact device; otherwise use where it's plugged in.
            let serial: String = serial.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let id = if serial.is_empty() || serial.chars().all(|c| c == '0') { format!("loc{location}") } else { serial };
            out.push(Device {
                kind: DeviceKind::Usb,
                key: format!("usb:{vid}:{pid}:{id}"),
                name: product,
                vendor,
                details: speed.to_string(),
                built_in,
            });
        }
        unsafe { IOObjectRelease(iter) };
        out
    }

    pub fn volumes() -> Vec<Device> {
        // SAFETY: first call sizes the list; second fills a buffer of that many entries.
        let n = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        if n <= 0 {
            return Vec::new();
        }
        let mut buf: Vec<libc::statfs> = vec![unsafe { std::mem::zeroed() }; n as usize];
        let size = (buf.len() * std::mem::size_of::<libc::statfs>()) as i32;
        let n = unsafe { libc::getfsstat(buf.as_mut_ptr(), size, libc::MNT_NOWAIT) };
        buf.truncate(n.max(0) as usize);
        let s = |a: &[c_char]| unsafe { CStr::from_ptr(a.as_ptr()) }.to_string_lossy().into_owned();
        buf.iter()
            .filter_map(|f| {
                let mount = s(&f.f_mntonname);
                let fstype = s(&f.f_fstypename);
                let network = matches!(fstype.as_str(), "smbfs" | "afpfs" | "nfs" | "webdav" | "ftp");
                if !mount.starts_with("/Volumes/") && !network {
                    return None;
                }
                let size = f.f_blocks * u64::from(f.f_bsize);
                let gb = size as f64 / 1e9;
                Some(Device {
                    kind: DeviceKind::Storage,
                    key: format!("vol:{}", s(&f.f_mntfromname)),
                    name: mount.rsplit('/').next().unwrap_or(&mount).to_string(),
                    vendor: None,
                    details: if network { format!("Network share ({fstype})") } else { format!("{fstype}, {gb:.0} GB") },
                    built_in: false,
                })
            })
            .collect()
    }

    pub fn displays() -> Vec<Device> {
        let mut ids = [0u32; 16];
        let mut count = 0u32;
        if unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut count) } != 0 {
            return Vec::new();
        }
        ids[..count as usize]
            .iter()
            .map(|&d| unsafe {
                let (v, m, s) = (CGDisplayVendorNumber(d), CGDisplayModelNumber(d), CGDisplaySerialNumber(d));
                let built_in = CGDisplayIsBuiltin(d) != 0;
                let (w, h) = (CGDisplayPixelsWide(d), CGDisplayPixelsHigh(d));
                Device {
                    kind: DeviceKind::Display,
                    key: format!("display:{v}:{m}:{s}"),
                    name: if built_in { "Built-in display".into() } else { "External display".into() },
                    vendor: None,
                    details: format!("{w} × {h}"),
                    built_in,
                }
            })
            .collect()
    }

    pub fn audio() -> Vec<Device> {
        #[repr(C)]
        struct Addr {
            sel: u32,
            scope: u32,
            elem: u32,
        }
        #[link(name = "CoreAudio", kind = "framework")]
        extern "C" {
            fn AudioObjectGetPropertyDataSize(o: u32, a: *const Addr, qs: u32, q: *const c_void, size: *mut u32) -> i32;
            fn AudioObjectGetPropertyData(o: u32, a: *const Addr, qs: u32, q: *const c_void, size: *mut u32, out: *mut c_void) -> i32;
        }
        let fc = |b: &[u8; 4]| u32::from_be_bytes(*b);
        let addr = |sel: &[u8; 4]| Addr { sel: fc(sel), scope: fc(b"glob"), elem: 0 };
        let a = addr(b"dev#");
        let mut size = 0u32;
        if unsafe { AudioObjectGetPropertyDataSize(1, &a, 0, std::ptr::null(), &mut size) } != 0 {
            return Vec::new();
        }
        let mut devs = vec![0u32; size as usize / 4];
        if unsafe { AudioObjectGetPropertyData(1, &a, 0, std::ptr::null(), &mut size, devs.as_mut_ptr().cast()) } != 0 {
            return Vec::new();
        }
        devs.iter()
            .filter_map(|&d| {
                let string = |sel: &[u8; 4]| {
                    let mut v: CFTypeRef = std::ptr::null();
                    let mut sz = std::mem::size_of::<CFTypeRef>() as u32;
                    let ok = unsafe { AudioObjectGetPropertyData(d, &addr(sel), 0, std::ptr::null(), &mut sz, (&mut v as *mut CFTypeRef).cast()) } == 0;
                    let v = Cf(if ok { v } else { std::ptr::null() });
                    to_string(v.0)
                };
                let mut transport = 0u32;
                let mut sz = 4u32;
                unsafe { AudioObjectGetPropertyData(d, &addr(b"tran"), 0, std::ptr::null(), &mut sz, (&mut transport as *mut u32).cast()) };
                let (label, built_in) = match &transport.to_be_bytes() {
                    b"bltn" => ("Built-in", true),
                    b"usb " => ("USB", false),
                    b"blue" | b"blea" => ("Bluetooth", false),
                    b"hdmi" => ("HDMI", false),
                    b"dprt" => ("DisplayPort", false),
                    b"airp" => ("AirPlay", false),
                    b"thun" => ("Thunderbolt", false),
                    // Virtual and aggregate devices (Zoom, Teams, BlackHole…) aren't hardware.
                    b"virt" | b"grup" | b"aggr" => return None,
                    _ => ("Audio", false),
                };
                Some(Device {
                    kind: DeviceKind::Audio,
                    key: format!("audio:{}", string(b"uid ").unwrap_or_else(|| d.to_string())),
                    name: string(b"lnam")?,
                    vendor: None,
                    details: label.to_string(),
                    built_in,
                })
            })
            .collect()
    }

    /// Interface names last seen, and their hardware-port names.
    type PortCache = Option<(Vec<String>, std::collections::HashMap<String, String>)>;

    pub fn network() -> Vec<Device> {
        static PORTS: std::sync::Mutex<PortCache> = std::sync::Mutex::new(None);
        // Up interfaces that look like hardware.
        let mut names = Vec::new();
        let mut ifa: *mut libc::ifaddrs = std::ptr::null_mut();
        if unsafe { libc::getifaddrs(&mut ifa) } == 0 {
            let mut p = ifa;
            while !p.is_null() {
                let i = unsafe { &*p };
                let name = unsafe { CStr::from_ptr(i.ifa_name) }.to_string_lossy().into_owned();
                if name.starts_with("en") && i.ifa_flags & (libc::IFF_UP as u32) != 0 && !names.contains(&name) {
                    names.push(name);
                }
                p = i.ifa_next;
            }
            unsafe { libc::freeifaddrs(ifa) };
        }
        names.sort();
        // Port names only change when interfaces do: ask networksetup only then.
        let mut cache = PORTS.lock().unwrap();
        if cache.as_ref().map(|(n, _)| n != &names).unwrap_or(true) {
            let text = std::process::Command::new("/usr/sbin/networksetup")
                .arg("-listallhardwareports")
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            *cache = Some((names.clone(), parse_hardware_ports(&text)));
        }
        let ports = &cache.as_ref().unwrap().1;
        names
            .into_iter()
            .filter_map(|n| {
                let port = ports.get(&n)?;
                Some(Device {
                    kind: DeviceKind::Network,
                    key: format!("net:{port}"),
                    name: port.clone(),
                    vendor: None,
                    details: n.clone(),
                    built_in: is_builtin_port(port),
                })
            })
            .collect()
    }

    pub fn power() -> Vec<Device> {
        // IOKit's power-source API: no subprocess, microseconds.
        #[link(name = "IOKit", kind = "framework")]
        extern "C" {
            fn IOPSCopyExternalPowerAdapterDetails() -> CFTypeRef;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        extern "C" {
            fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        }
        let details = Cf(unsafe { IOPSCopyExternalPowerAdapterDetails() });
        if details.0.is_null() {
            return Vec::new(); // on battery, or a desktop Mac
        }
        let key = cfstr("Watts");
        let v = unsafe { CFDictionaryGetValue(details.0, key.0) }; // borrowed
        let mut watts: i64 = 0;
        if !v.is_null() && unsafe { CFGetTypeID(v) } == unsafe { CFNumberGetTypeID() } {
            unsafe { CFNumberGetValue(v, 4, (&mut watts as *mut i64).cast()) };
        }
        let label = if watts > 0 { format!("{watts} W") } else { "connected".into() };
        vec![Device {
            kind: DeviceKind::Power,
            key: format!("power:{watts}"),
            name: format!("Power adapter ({label})"),
            vendor: None,
            details: String::new(),
            built_in: false,
        }]
    }

    pub fn bluetooth() -> Option<Vec<Device>> {
        let out = std::process::Command::new("/usr/sbin/system_profiler").args(["SPBluetoothDataType", "-json"]).output().ok()?;
        out.status.success().then(|| parse_bluetooth(&String::from_utf8_lossy(&out.stdout)))
    }
}

mod hardware {
    use crate::hardware::{parse_ioreg_battery, Battery, Disk, Display};
    use std::process::Command;

    fn run(cmd: &str, args: &[&str]) -> Option<Vec<u8>> {
        let out = Command::new(cmd).args(args).output().ok()?;
        out.status.success().then_some(out.stdout)
    }

    /// A plist on stdin as JSON (plutil reads XML and binary plists).
    fn plist_json(plist: &[u8]) -> Option<serde_json::Value> {
        use std::io::Write;
        let mut child = Command::new("/usr/bin/plutil")
            .args(["-convert", "json", "-o", "-", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .ok()?;
        child.stdin.take()?.write_all(plist).ok()?;
        let out = child.wait_with_output().ok()?;
        serde_json::from_slice(&out.stdout).ok()
    }

    pub fn battery() -> Option<Battery> {
        let text = String::from_utf8(run("/usr/sbin/ioreg", &["-rn", "AppleSmartBattery"])?).ok()?;
        let mut b = parse_ioreg_battery(&text)?;
        // macOS's own verdict ("Normal", "Service Recommended"…).
        b.condition = run("/usr/sbin/system_profiler", &["SPPowerDataType", "-json"])
            .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o).ok())
            .and_then(|v| {
                v["SPPowerDataType"].as_array()?.iter().find_map(|x| {
                    x["sppower_battery_health_info"]["sppower_battery_health"].as_str().map(String::from)
                })
            });
        Some(b)
    }

    pub fn disk() -> Option<Disk> {
        // The physical disk behind the startup volume's APFS container.
        let root = plist_json(&run("/usr/sbin/diskutil", &["info", "-plist", "/"])?)?;
        let store = root["APFSPhysicalStores"][0]["APFSPhysicalStore"].as_str().or(root["ParentWholeDisk"].as_str())?;
        let part = plist_json(&run("/usr/sbin/diskutil", &["info", "-plist", store])?)?;
        let whole = part["ParentWholeDisk"].as_str().unwrap_or(store).to_string();
        let d = plist_json(&run("/usr/sbin/diskutil", &["info", "-plist", &whole])?)?;
        Some(Disk {
            model: d["MediaName"].as_str().unwrap_or("Startup disk").trim().to_string(),
            solid_state: d["SolidState"].as_bool().unwrap_or(false),
            smart_status: d["SMARTStatus"].as_str().unwrap_or("Not Supported").to_string(),
        })
    }

    type ModeRef = *const std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
        fn CGMainDisplayID() -> u32;
        fn CGDisplayIsBuiltin(display: u32) -> u32;
        fn CGDisplayCopyDisplayMode(display: u32) -> ModeRef;
        fn CGDisplayCopyAllDisplayModes(display: u32, options: *const std::ffi::c_void) -> *const std::ffi::c_void;
        fn CGDisplayModeGetRefreshRate(mode: ModeRef) -> f64;
        fn CGDisplayModeGetPixelWidth(mode: ModeRef) -> usize;
        fn CGDisplayModeGetPixelHeight(mode: ModeRef) -> usize;
        fn CGDisplayModeRelease(mode: ModeRef);
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFArrayGetCount(array: *const std::ffi::c_void) -> isize;
        fn CFArrayGetValueAtIndex(array: *const std::ffi::c_void, idx: isize) -> ModeRef;
        fn CFRelease(cf: *const std::ffi::c_void);
    }

    pub fn displays() -> Vec<Display> {
        let mut ids = [0u32; 16];
        let mut count = 0u32;
        // SAFETY: ids holds 16 entries; CoreGraphics writes at most that many.
        if unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut count) } != 0 {
            return Vec::new();
        }
        let main = unsafe { CGMainDisplayID() };
        ids[..count as usize]
            .iter()
            .filter_map(|&id| unsafe {
                let mode = CGDisplayCopyDisplayMode(id);
                if mode.is_null() {
                    return None;
                }
                // Built-in LCDs report 0 Hz: they run at a fixed 60.
                let hz = |m: ModeRef| match CGDisplayModeGetRefreshRate(m) {
                    r if r > 0.0 => r as f32,
                    _ => 60.0,
                };
                let refresh = hz(mode);
                let (w, h) = (CGDisplayModeGetPixelWidth(mode) as u32, CGDisplayModeGetPixelHeight(mode) as u32);
                CGDisplayModeRelease(mode);
                let mut max = refresh;
                let all = CGDisplayCopyAllDisplayModes(id, std::ptr::null());
                if !all.is_null() {
                    for i in 0..CFArrayGetCount(all) {
                        max = max.max(hz(CFArrayGetValueAtIndex(all, i)));
                    }
                    CFRelease(all);
                }
                Some(Display {
                    id,
                    built_in: CGDisplayIsBuiltin(id) != 0,
                    main: id == main,
                    width_px: w,
                    height_px: h,
                    refresh_hz: refresh,
                    max_refresh_hz: max,
                })
            })
            .collect()
    }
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
    fn reads_system_memory_and_own_process() {
        let m = MacOs.system_memory().unwrap();
        assert!(m.total >= 2 << 30, "{m:?}");
        assert!(m.used > 0 && m.used <= m.total, "{m:?}");
        let me = MacOs.process_info(std::process::id() as i32).unwrap();
        assert!(me.footprint > 0);
        assert_eq!(me.uid, MacOs.current_uid());
        assert!(MacOs.list_processes().iter().any(|p| p.pid == me.pid));
        // launchd belongs to root: either hidden from us, or visible as root's.
        assert!(MacOs.process_info(1).is_none_or(|p| p.uid == 0));
    }

    #[test]
    fn hardware_report_reads_this_mac() {
        let r = MacOs.hardware_report();
        // With the screen asleep or locked macOS reports no active displays; that's fine.
        for d in &r.displays {
            assert!(d.width_px > 0 && d.refresh_hz >= 24.0 && d.max_refresh_hz >= d.refresh_hz, "{d:?}");
        }
        let disk = r.disk.expect("startup disk");
        assert!(["Verified", "Failing", "Not Supported", "Not supported"].contains(&disk.smart_status.as_str()), "{disk:?}");
        if let Some(b) = r.battery {
            assert!(b.design_capacity_mah > 0 && b.health_percent > 0.0, "{b:?}");
        }
    }

    #[test]
    fn network_counters_and_nettop() {
        let ifs = MacOs.interface_counters();
        assert!(ifs.iter().any(|i| i.name == "lo0"), "{ifs:?}");
        let apps = MacOs.nettop(false).expect("nettop runs without admin rights");
        assert!(apps.lines().count() > 3, "{apps}");
        assert!(MacOs.process_path(std::process::id() as i32).is_some());
        assert_eq!(MacOs.responsible_pid(std::process::id() as i32).filter(|p| *p <= 1), None);
    }

    #[test]
    fn sensors_read_without_prompts() {
        let r = MacOs.sensors();
        // The machine may or may not be in a call; the per-process list must exist on 14.2+.
        assert!(r.mic_pids.is_some() || !r.mic_on, "{r:?}");
    }

    #[test]
    fn device_readers_run() {
        use crate::devices::DeviceKind::*;
        let usb = MacOs.devices(Usb).unwrap();
        // Every Mac has some USB device in the registry (often built-in ones).
        assert!(usb.iter().all(|d| d.key.starts_with("usb:")), "{usb:?}");
        // Empty while the screen is asleep; otherwise every display has a key.
        assert!(MacOs.devices(Display).unwrap().iter().all(|d| d.key.starts_with("display:")));
        let audio = MacOs.devices(Audio).unwrap();
        assert!(audio.iter().all(|d| !d.name.is_empty()));
        assert!(MacOs.devices(Storage).is_some() && MacOs.devices(Network).is_some() && MacOs.devices(Power).is_some());
    }

    #[test]
    fn missing_path_errors() {
        assert!(MacOs.volume_info(Path::new("/definitely/not/here")).is_err());
    }
}

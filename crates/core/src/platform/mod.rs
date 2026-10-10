use serde::Serialize;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod macos;

/// Capacity of the volume containing a path, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    pub total: u64,
    /// Free right now (`f_bavail`).
    pub available: u64,
    pub used: u64,
    /// Space macOS can free on demand (local snapshots, iCloud-evictable files, caches).
    /// Finder's "Available" is `available + purgeable`.
    pub purgeable: u64,
}

/// OS-specific operations. One implementation per platform.
pub trait PlatformApi: Send + Sync {
    fn volume_info(&self, path: &Path) -> crate::Result<VolumeInfo>;

    /// Items under `roots` the user explicitly opened (double-click, Open With…), with
    /// when they last did, in seconds since the epoch. Best effort: empty when unknown.
    fn last_opened(&self, _roots: &[PathBuf]) -> Vec<(PathBuf, i64)> {
        Vec::new()
    }

    /// The bundle identifier of an app bundle (`com.apple.Safari`), if it has one.
    fn bundle_identifier(&self, _app: &Path) -> Option<String> {
        None
    }

    /// The OS marks this item as untouchable (SIP-restricted, immutable, append-only).
    fn is_system_protected(&self, _path: &Path) -> bool {
        false
    }

    /// Moves an item to the user's Trash and returns where it ended up, so it can be
    /// put back. Never deletes.
    fn move_to_trash(&self, _path: &Path) -> std::result::Result<PathBuf, String> {
        Err("Moving to the Trash isn't supported on this platform".into())
    }

    /// Bytes deleting this file would actually free (excludes blocks shared with APFS
    /// clones or snapshots), and its clone family id. `None` when unknown.
    fn clone_info(&self, _path: &Path) -> Option<CloneInfo> {
        None
    }

    /// Creates `dst` as a copy-on-write clone of `src` (same volume, no extra space).
    fn clone_file(&self, _src: &Path, _dst: &Path) -> std::result::Result<(), String> {
        Err("Cloning isn't supported on this platform".into())
    }

    fn system_memory(&self) -> Option<crate::memory::SystemMemory> {
        None
    }

    fn current_uid(&self) -> u32 {
        u32::MAX
    }

    /// Executable paths of everything running, including other users' processes
    /// (paths are visible even when details aren't).
    fn running_executables(&self) -> std::collections::HashSet<PathBuf> {
        Default::default()
    }

    /// Every process this user can inspect.
    fn list_processes(&self) -> Vec<ProcessInfo> {
        Vec::new()
    }

    fn process_info(&self, _pid: i32) -> Option<ProcessInfo> {
        None
    }

    /// The GUI app behind a pid, if it is one.
    fn running_app(&self, _pid: i32) -> Option<RunningApp> {
        None
    }

    fn frontmost_pid(&self) -> Option<i32> {
        None
    }

    /// Battery, disk and display readings. Slow (~1 s): call off the UI thread.
    fn hardware_report(&self) -> crate::hardware::HardwareReport {
        crate::hardware::HardwareReport { battery: None, disk: None, displays: Vec::new() }
    }

    /// Every running pid (any user).
    fn all_pids(&self) -> std::collections::HashSet<i32> {
        Default::default()
    }

    /// Executable path of any process (works for other users' processes too).
    fn process_path(&self, _pid: i32) -> Option<PathBuf> {
        None
    }

    /// The process macOS holds responsible for `pid` (an XPC helper's app), if different.
    fn responsible_pid(&self, _pid: i32) -> Option<i32> {
        None
    }

    /// Where the app with this bundle identifier is installed.
    fn app_path_for_bundle_id(&self, _bundle_id: &str) -> Option<PathBuf> {
        None
    }

    /// Byte counters per network interface (64-bit, since boot).
    fn interface_counters(&self) -> Vec<crate::network::InterfaceCounters> {
        Vec::new()
    }

    /// Raw `nettop` output: per-process totals (`connections == false`) or every
    /// connection under its process (`connections == true`).
    fn nettop(&self, _connections: bool) -> Option<String> {
        None
    }

    /// Connected devices of one kind; `None` when this kind can't be read here.
    fn devices(&self, _kind: crate::devices::DeviceKind) -> Option<Vec<crate::devices::Device>> {
        None
    }

    /// Camera and microphone activity right now. Cheap; polled every 2 s.
    fn sensors(&self) -> crate::privacy::SensorReading {
        Default::default()
    }

    /// Whether this app was granted Full Disk Access (unknown counts as granted).
    fn has_full_disk_access(&self) -> bool {
        true
    }

    /// The name a process was started as (`argv[0]`'s last component).
    fn process_name(&self, _pid: i32) -> Option<String> {
        None
    }

    /// Asks a GUI app to quit (it may ask to save), or force-quits it.
    fn terminate_app(&self, _pid: i32, _force: bool) -> bool {
        false
    }

    /// SIGTERM, or SIGKILL when `force`.
    fn signal(&self, _pid: i32, _force: bool) -> bool {
        false
    }
}

#[derive(Debug, Clone)]
pub struct ProcessInfo {
    pub pid: i32,
    pub ppid: i32,
    pub uid: u32,
    pub path: PathBuf,
    /// Physical footprint: what Activity Monitor shows as "Memory".
    pub footprint: u64,
    /// Total CPU time used so far, in nanoseconds.
    pub cpu_ns: u64,
    /// Start time, seconds since the epoch. With the pid, identifies the process.
    pub started: i64,
}

#[derive(Debug, Clone)]
pub struct RunningApp {
    pub name: Option<String>,
    pub bundle_id: Option<String>,
    /// 0 = regular (Dock), 1 = accessory (menu bar), 2 = background only.
    pub policy: isize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloneInfo {
    pub private_size: u64,
    pub clone_id: u64,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// Symlinks, sockets, devices: never followed or counted.
    Other,
}

/// One directory entry, as returned by [`read_dir`]. Symlinks are not followed.
#[derive(Debug)]
pub struct DirEntry<'a> {
    pub name: &'a OsStr,
    pub kind: EntryKind,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u32,
    /// Bytes allocated on disk.
    pub alloc: u64,
    /// Logical length.
    pub size: u64,
    pub mtime: i64,
    pub atime: i64,
    /// Another filesystem is mounted on this directory.
    pub mount_point: bool,
}

/// Calls `f` for every entry in `path`. This is the scanner's hot path: on macOS it
/// uses `getattrlistbulk`, which returns metadata for many entries per syscall
/// instead of one `lstat` per file.
pub fn read_dir(path: &Path, f: &mut dyn FnMut(&DirEntry)) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::read_dir_bulk(path, f)
    }
    #[cfg(not(target_os = "macos"))]
    {
        read_dir_std(path, f)
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn read_dir_std(path: &Path, f: &mut dyn FnMut(&DirEntry)) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    for entry in std::fs::read_dir(path)?.flatten() {
        // DirEntry::metadata does not follow symlinks.
        let Ok(m) = entry.metadata() else { continue };
        let ft = m.file_type();
        let kind = if ft.is_dir() {
            EntryKind::Dir
        } else if ft.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        let name = entry.file_name();
        f(&DirEntry {
            name: &name,
            kind,
            dev: m.dev(),
            ino: m.ino(),
            nlink: m.nlink() as u32,
            alloc: m.blocks() * 512,
            size: m.len(),
            mtime: m.mtime(),
            atime: m.atime(),
            mount_point: false,
        });
    }
    Ok(())
}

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

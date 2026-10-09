//! Parallel filesystem walk.
//!
//! Directories are walked concurrently on a dedicated rayon pool and streamed as
//! [`Record`]s to a single consumer (the index writer). Directory ids are handed out
//! when a directory is discovered, so a child's id is always greater than its
//! parent's; [`crate::index`] relies on that to aggregate sizes in one reverse pass.

use crate::category::{Category, Classifier, PROJECT_MARKERS};
use crate::platform::{self, EntryKind};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::SyncSender;
use std::sync::Mutex;

pub struct ScanOptions {
    /// Top-level directories to scan. They must not contain one another.
    pub roots: Vec<PathBuf>,
    /// Files at least this large (allocated bytes) are recorded individually;
    /// smaller ones only count towards their directory's totals.
    pub file_record_min: u64,
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub denied: AtomicU64,
    pub current: Mutex<PathBuf>,
}

pub struct DirRecord {
    pub id: u32,
    pub parent: Option<u32>,
    /// Full path for roots, last component otherwise.
    pub name: String,
    pub category: Category,
    /// Allocated bytes of files directly in this directory.
    pub own_bytes: u64,
    pub own_files: u64,
    pub mtime: i64,
    /// Latest access time of the files directly in this directory (0 if none).
    pub own_accessed: i64,
    /// Latest modification time of the files directly in this directory (0 if none).
    pub own_modified: i64,
    /// Contains a project marker (.git, package.json, Cargo.toml…).
    pub is_project: bool,
}

pub struct FileRecord {
    pub dir: u32,
    pub name: String,
    /// Allocated on disk: what deleting it frees (before clones/snapshots).
    pub bytes: u64,
    pub logical: u64,
    pub mtime: i64,
    pub atime: i64,
}

pub enum Record {
    Dir(DirRecord),
    File(FileRecord),
    Denied(PathBuf),
}

struct Walker<'a> {
    classifier: &'a Classifier,
    progress: &'a Progress,
    cancel: &'a AtomicBool,
    file_record_min: u64,
    next_id: AtomicU32,
    /// (dev, inode) of multiply-linked files already counted.
    seen_links: Mutex<HashSet<(u64, u64)>>,
}

/// Walks every root, sending one `Record::Dir` per directory (including unreadable ones)
/// and a `Record::File` per file of at least `file_record_min` bytes.
/// Returns early, with a partial stream, once `cancel` is set.
pub fn walk(
    opts: &ScanOptions,
    classifier: &Classifier,
    progress: &Progress,
    cancel: &AtomicBool,
    sink: SyncSender<Record>,
) {
    // Listing is syscall-bound: 2x cores measured ~1.7x faster than 1x on a 12-thread Intel Mac.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 8) * 2;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("scan-{i}"))
        .build()
        .expect("failed to build scan thread pool");

    let w = Walker {
        classifier,
        progress,
        cancel,
        file_record_min: opts.file_record_min,
        next_id: AtomicU32::new(0),
        seen_links: Mutex::new(HashSet::new()),
    };
    let w = &w;
    pool.scope(|s| {
        for root in &opts.roots {
            let Ok(meta) = fs::symlink_metadata(root) else { continue };
            if !meta.is_dir() {
                continue;
            }
            let category = classifier.classify(root, root.as_os_str(), Category::Other);
            let id = w.next_id.fetch_add(1, Relaxed);
            let name = root.to_string_lossy().into_owned();
            let sink = sink.clone();
            let (dev, mtime) = (meta.dev(), meta.mtime());
            s.spawn(move |s| w.walk_dir(s, root.clone(), name, id, None, category, dev, mtime, sink));
        }
    });
}

impl<'a> Walker<'a> {
    #[allow(clippy::too_many_arguments)]
    fn walk_dir<'s>(
        &'s self,
        scope: &rayon::Scope<'s>,
        path: PathBuf,
        name: String,
        id: u32,
        parent: Option<u32>,
        mut category: Category,
        dev: u64,
        mtime: i64,
        sink: SyncSender<Record>,
    ) {
        if self.cancel.load(Relaxed) {
            return;
        }
        let mut own_bytes = 0u64;
        let mut own_files = 0u64;
        let mut own_accessed = 0i64;
        let mut own_modified = 0i64;
        let mut is_project = false;
        // Subdirectories are walked after the listing, once we know whether this
        // folder is a project root (which changes how its children are classified).
        let mut subdirs: Vec<(OsString, i64)> = Vec::new();

        let listed = platform::read_dir(&path, &mut |e| {
            if !is_project && e.name.to_str().is_some_and(|n| PROJECT_MARKERS.contains(&n)) {
                is_project = true;
            }
            match e.kind {
                // Stay on this volume: skip mounted disks and network shares.
                EntryKind::Dir if e.dev == dev && !e.mount_point => subdirs.push((e.name.to_owned(), e.mtime)),
                EntryKind::File => {
                    if e.nlink > 1 && !self.seen_links.lock().unwrap().insert((e.dev, e.ino)) {
                        return;
                    }
                    // Allocated size: iCloud placeholders and sparse files report what they really use.
                    own_bytes += e.alloc;
                    own_files += 1;
                    own_accessed = own_accessed.max(e.atime);
                    own_modified = own_modified.max(e.mtime);
                    if e.alloc >= self.file_record_min {
                        let _ = sink.send(Record::File(FileRecord {
                            dir: id,
                            name: e.name.to_string_lossy().into_owned(),
                            bytes: e.alloc,
                            logical: e.size,
                            mtime: e.mtime,
                            atime: e.atime,
                        }));
                    }
                }
                _ => {}
            }
        });
        if listed.is_err() {
            self.progress.denied.fetch_add(1, Relaxed);
            let _ = sink.send(Record::Denied(path.clone()));
        }
        if is_project {
            category = self.classifier.project_root(category);
        }

        for (child_name, child_mtime) in subdirs {
            let child_path = path.join(&child_name);
            let child_cat = self.classifier.classify(&child_path, &child_name, category);
            let child_id = self.next_id.fetch_add(1, Relaxed);
            let child_name = child_name.to_string_lossy().into_owned();
            let sink = sink.clone();
            scope.spawn(move |s| {
                self.walk_dir(s, child_path, child_name, child_id, Some(id), child_cat, dev, child_mtime, sink)
            });
        }

        self.progress.files.fetch_add(own_files, Relaxed);
        self.progress.bytes.fetch_add(own_bytes, Relaxed);
        self.progress.dirs.fetch_add(1, Relaxed);
        if let Ok(mut current) = self.progress.current.try_lock() {
            *current = path;
        }
        let _ = sink.send(Record::Dir(DirRecord {
            id,
            parent,
            name,
            category,
            own_bytes,
            own_files,
            mtime,
            own_accessed,
            own_modified,
            is_project,
        }));
    }
}

/// The user's home folder.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// What TidySpace scans by default: the home folder plus /Applications.
pub fn default_roots(home: &Path) -> Vec<PathBuf> {
    vec![home.to_path_buf(), PathBuf::from("/Applications")]
}

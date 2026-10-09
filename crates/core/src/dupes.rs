//! Exact duplicate finder.
//!
//! A funnel that reads as little as possible: files of equal size, then equal hashes of
//! their first and last 16 KB, then equal BLAKE3 hashes of the whole content. Hashes are
//! cached per (device, inode, size, mtime), so a second run only reads new or changed
//! files. Reading never changes a file's "last used" time: access times are restored.

use crate::category::Category;
use crate::cleanup::{Failed, Moved};
use crate::index::{path_string, Index};
use crate::platform::PlatformApi;
use crate::safety::check_removable;
use rayon::prelude::*;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

const EDGE: u64 = 16 * 1024;
const HASH_THREADS: usize = 4;
/// Folders duplicates are looked for in. App data, caches and developer trees are full
/// of intentional copies that their apps manage.
const CATEGORIES: [Category; 4] = [Category::Documents, Category::Downloads, Category::Media, Category::Other];

pub(crate) const HASH_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS hashes (
    dev INTEGER NOT NULL,
    ino INTEGER NOT NULL,
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    partial BLOB,
    full BLOB,
    PRIMARY KEY (dev, ino)
);
";

#[derive(Default)]
pub struct DupeProgress {
    /// 1 = comparing starts and ends, 2 = hashing whole files.
    pub stage: AtomicU64,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub bytes_read: AtomicU64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupeFile {
    pub path: String,
    /// Allocated on disk.
    pub bytes: u64,
    /// What removing this copy would actually free (0 for an APFS clone).
    pub reclaimable: u64,
    pub last_used: i64,
    /// The copy TidySpace suggests keeping.
    pub keep: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupeGroup {
    /// Content size in bytes.
    pub size: u64,
    /// Short content hash, stable across runs: identifies the group.
    pub hash: String,
    pub files: Vec<DupeFile>,
    /// Freed by removing every copy except the kept one.
    pub reclaimable: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupeReport {
    pub groups: Vec<DupeGroup>,
    pub reclaimable: u64,
    /// Files that had at least one other file of the same size.
    pub files_compared: u64,
    pub bytes_read: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneReport {
    pub replaced: Vec<Moved>,
    pub failed: Vec<Failed>,
    pub bytes: u64,
}

#[derive(Clone)]
struct Cand {
    path: PathBuf,
    size: u64,
    alloc: u64,
    dev: u64,
    ino: u64,
    mtime: i64,
    created: i64,
    last_used: i64,
    category: Category,
}

impl Index {
    /// Finds exact duplicates among files of at least `min_bytes` from the last scan.
    /// Returns `None` if cancelled.
    pub fn find_duplicates(
        &mut self,
        home: &Path,
        platform: &dyn PlatformApi,
        min_bytes: u64,
        progress: &DupeProgress,
        cancel: &AtomicBool,
    ) -> rusqlite::Result<Option<DupeReport>> {
        let cands = self.dupe_candidates(home, platform, min_bytes)?;

        // 1. Same size.
        let mut by_size: HashMap<u64, Vec<Cand>> = HashMap::new();
        for c in cands {
            by_size.entry(c.size).or_default().push(c);
        }
        let same_size: Vec<Cand> = by_size.into_values().filter(|g| g.len() > 1).flatten().collect();
        let files_compared = same_size.len() as u64;

        // 2. Same start and end.
        progress.stage.store(1, Relaxed);
        let partial = self.hash_all(&same_size, Kind::Partial, progress, cancel)?;
        if cancel.load(Relaxed) {
            return Ok(None);
        }
        let mut by_partial: HashMap<(u64, [u8; 32]), Vec<Cand>> = HashMap::new();
        for (c, h) in same_size.into_iter().zip(partial) {
            if let Some(h) = h {
                by_partial.entry((c.size, h)).or_default().push(c);
            }
        }
        // Files no bigger than the two edges were hashed completely already.
        let mut groups: Vec<([u8; 32], Vec<Cand>)> = Vec::new();
        let mut need_full: Vec<Cand> = Vec::new();
        for ((size, h), g) in by_partial {
            if g.len() < 2 {
                continue;
            }
            if size <= 2 * EDGE {
                groups.push((h, g));
            } else {
                need_full.extend(g);
            }
        }

        // 3. Same content.
        progress.stage.store(2, Relaxed);
        let full = self.hash_all(&need_full, Kind::Full, progress, cancel)?;
        if cancel.load(Relaxed) {
            return Ok(None);
        }
        let mut by_full: HashMap<(u64, [u8; 32]), Vec<Cand>> = HashMap::new();
        for (c, h) in need_full.into_iter().zip(full) {
            if let Some(h) = h {
                by_full.entry((c.size, h)).or_default().push(c);
            }
        }
        groups.extend(by_full.into_iter().filter(|(_, g)| g.len() > 1).map(|((_, h), g)| (h, g)));

        let mut out: Vec<DupeGroup> = groups.into_iter().filter_map(|(h, g)| make_group(h, g, platform)).collect();
        out.sort_by_key(|g| std::cmp::Reverse(g.reclaimable));
        Ok(Some(DupeReport {
            reclaimable: out.iter().map(|g| g.reclaimable).sum(),
            groups: out,
            files_compared,
            bytes_read: progress.bytes_read.load(Relaxed),
        }))
    }

    fn dupe_candidates(&self, home: &Path, platform: &dyn PlatformApi, min_bytes: u64) -> rusqlite::Result<Vec<Cand>> {
        let cats = CATEGORIES.iter().map(|c| (*c as u8).to_string()).collect::<Vec<_>>().join(",");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT f.dir, f.name, f.logical, f.bytes, MAX(f.atime, f.mtime, COALESCE(f.opened_at, 0)), d.category
             FROM files f JOIN dirs d ON d.id = f.dir
             WHERE d.category IN ({cats}) AND f.logical >= ?1
               AND f.logical IN (SELECT logical FROM files WHERE logical >= ?1 GROUP BY logical HAVING COUNT(*) > 1)"
        ))?;
        let rows: Vec<(i64, String, u64, u64, i64, u8)> = stmt
            .query_map([min_bytes], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .collect::<rusqlite::Result<_>>()?;

        let mut dir_paths: HashMap<i64, PathBuf> = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (dir, name, size, alloc, last_used, category) in rows {
            if let std::collections::hash_map::Entry::Vacant(e) = dir_paths.entry(dir) {
                e.insert(PathBuf::from(path_string(&self.path(dir)?)));
            }
            let path = dir_paths[&dir].join(&name);
            if check_removable(&path, home, platform).is_err() {
                continue;
            }
            // The file may have changed since the scan; trust only what's on disk now.
            let Ok(m) = std::fs::symlink_metadata(&path) else { continue };
            if !m.is_file() || m.len() != size || !seen.insert((m.dev(), m.ino())) {
                continue;
            }
            let created = m.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            out.push(Cand {
                path,
                size,
                alloc,
                dev: m.dev(),
                ino: m.ino(),
                mtime: m.mtime(),
                created: created.map_or(m.mtime(), |d| d.as_secs() as i64),
                last_used,
                category: Category::from_u8(category),
            });
        }
        Ok(out)
    }

    /// Hashes every candidate (in parallel, cache first). `None` for unreadable files.
    fn hash_all(
        &mut self,
        cands: &[Cand],
        kind: Kind,
        progress: &DupeProgress,
        cancel: &AtomicBool,
    ) -> rusqlite::Result<Vec<Option<[u8; 32]>>> {
        progress.done.store(0, Relaxed);
        progress.total.store(cands.len() as u64, Relaxed);
        let cached: Vec<Option<[u8; 32]>> = cands.iter().map(|c| self.cached_hash(c, kind)).collect::<rusqlite::Result<_>>()?;

        let pool = rayon::ThreadPoolBuilder::new().num_threads(HASH_THREADS).build().expect("hash pool");
        let hashes: Vec<Option<[u8; 32]>> = pool.install(|| {
            cands
                .par_iter()
                .zip(&cached)
                .map(|(c, cached)| {
                    let h = if cancel.load(Relaxed) {
                        None
                    } else if cached.is_some() {
                        *cached
                    } else {
                        hash_file(&c.path, c.size, kind, &progress.bytes_read).ok()
                    };
                    progress.done.fetch_add(1, Relaxed);
                    h
                })
                .collect()
        });

        let tx = self.conn.transaction()?;
        {
            let column = kind.column();
            // A changed file (new size or mtime) invalidates both of its cached hashes.
            let mut upsert = tx.prepare(
                "INSERT INTO hashes (dev, ino, size, mtime) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (dev, ino) DO UPDATE SET
                    partial = CASE WHEN size = excluded.size AND mtime = excluded.mtime THEN partial END,
                    full = CASE WHEN size = excluded.size AND mtime = excluded.mtime THEN full END,
                    size = excluded.size, mtime = excluded.mtime",
            )?;
            let mut set = tx.prepare(&format!("UPDATE hashes SET {column} = ?3 WHERE dev = ?1 AND ino = ?2"))?;
            for ((c, h), was_cached) in cands.iter().zip(&hashes).zip(&cached) {
                if let (Some(h), None) = (h, was_cached) {
                    upsert.execute(params![c.dev, c.ino, c.size, c.mtime])?;
                    set.execute(params![c.dev, c.ino, &h[..]])?;
                }
            }
        }
        tx.commit()?;
        Ok(hashes)
    }

    fn cached_hash(&self, c: &Cand, kind: Kind) -> rusqlite::Result<Option<[u8; 32]>> {
        let blob: Option<Option<Vec<u8>>> = self
            .conn
            .query_row(
                &format!("SELECT {} FROM hashes WHERE dev = ?1 AND ino = ?2 AND size = ?3 AND mtime = ?4", kind.column()),
                params![c.dev, c.ino, c.size, c.mtime],
                |r| r.get(0),
            )
            .optional()?;
        Ok(blob.flatten().and_then(|b| b.try_into().ok()))
    }

    /// Frees the space of `extras` by turning each into an APFS clone of `keep`: every
    /// path keeps working, but the copies share one set of blocks. Each extra is
    /// re-verified to be byte-identical before it's replaced.
    pub fn replace_with_clones(
        &mut self,
        keep: &str,
        extras: &[String],
        home: &Path,
        platform: &dyn PlatformApi,
    ) -> rusqlite::Result<CloneReport> {
        let mut report = CloneReport { replaced: Vec::new(), failed: Vec::new(), bytes: 0 };
        let keep_path = Path::new(keep);
        let keep_meta = std::fs::symlink_metadata(keep_path);
        let keep_hash = keep_meta.as_ref().ok().and_then(|m| hash_file(keep_path, m.len(), Kind::Full, &AtomicU64::new(0)).ok());

        for extra in extras {
            let fail = |reason: &str| Failed { path: extra.clone(), reason: reason.into() };
            let path = Path::new(extra);
            let (Ok(km), Some(kh)) = (&keep_meta, keep_hash) else {
                report.failed.push(fail("The copy to keep is missing or unreadable"));
                continue;
            };
            if path == keep_path {
                continue;
            }
            if let Err(reason) = check_removable(path, home, platform) {
                report.failed.push(fail(&reason));
                continue;
            }
            let Ok(em) = std::fs::symlink_metadata(path) else {
                report.failed.push(fail("No longer exists"));
                continue;
            };
            if !em.is_file() || em.len() != km.len() || em.dev() != km.dev() {
                report.failed.push(fail("Not an identical file on the same disk"));
                continue;
            }
            if hash_file(path, em.len(), Kind::Full, &AtomicU64::new(0)).ok() != Some(kh) {
                report.failed.push(fail("Contents changed since the duplicate search"));
                continue;
            }
            let freed = platform.clone_info(path).map_or(em.blocks() * 512, |i| i.private_size);
            match clone_over(keep_path, path, &em, platform) {
                Ok(()) => {
                    report.bytes += freed;
                    report.replaced.push(Moved { path: extra.clone(), bytes: freed });
                }
                Err(reason) => report.failed.push(fail(&reason)),
            }
        }
        Ok(report)
    }
}

/// Clones `keep` next to `target`, carries over target's permissions and timestamps,
/// then atomically renames the clone over it.
fn clone_over(keep: &Path, target: &Path, target_meta: &std::fs::Metadata, platform: &dyn PlatformApi) -> Result<(), String> {
    let tmp = target.with_file_name(format!(
        ".{}.tidyspace-clone",
        target.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
    ));
    let _ = std::fs::remove_file(&tmp);
    platform.clone_file(keep, &tmp)?;
    let finish = || -> std::io::Result<()> {
        std::fs::set_permissions(&tmp, target_meta.permissions())?;
        set_times(&tmp, target_meta.atime(), target_meta.mtime());
        std::fs::rename(&tmp, target)
    };
    finish().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

#[derive(Clone, Copy)]
enum Kind {
    Partial,
    Full,
}

impl Kind {
    fn column(self) -> &'static str {
        match self {
            Kind::Partial => "partial",
            Kind::Full => "full",
        }
    }
}

/// BLAKE3 of the first and last 16 KB (`Partial`) or of everything (`Full`). Bypasses
/// the file cache and restores the access time, so hashing leaves no trace.
fn hash_file(path: &Path, size: u64, kind: Kind, bytes_read: &AtomicU64) -> std::io::Result<[u8; 32]> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    #[cfg(target_os = "macos")]
    unsafe {
        use std::os::fd::AsRawFd;
        libc::fcntl(f.as_raw_fd(), libc::F_NOCACHE, 1);
    }
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut read_range = |f: &mut File, len: u64| -> std::io::Result<()> {
        let mut left = len;
        while left > 0 {
            let want = left.min(buf.len() as u64) as usize;
            let n = f.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            bytes_read.fetch_add(n as u64, Relaxed);
            left -= n as u64;
        }
        Ok(())
    };
    match kind {
        Kind::Full => read_range(&mut f, size)?,
        Kind::Partial if size <= 2 * EDGE => read_range(&mut f, size)?,
        Kind::Partial => {
            read_range(&mut f, EDGE)?;
            f.seek(SeekFrom::Start(size - EDGE))?;
            read_range(&mut f, EDGE)?;
        }
    }
    set_times(path, meta.atime(), meta.mtime());
    Ok(*hasher.finalize().as_bytes())
}

/// Restores access and modification times (best effort).
fn set_times(path: &Path, atime: i64, mtime: i64) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return };
    let tv = [libc::timeval { tv_sec: atime, tv_usec: 0 }, libc::timeval { tv_sec: mtime, tv_usec: 0 }];
    unsafe { libc::utimes(c.as_ptr(), tv.as_ptr()) };
}

fn make_group(hash: [u8; 32], cands: Vec<Cand>, platform: &dyn PlatformApi) -> Option<DupeGroup> {
    let mut files: Vec<(Cand, u64)> = cands
        .into_iter()
        .map(|c| {
            let freed = platform.clone_info(&c.path).map_or(c.alloc, |i| i.private_size);
            (c, freed)
        })
        .collect();
    files.sort_by_key(|(c, _)| keeper_rank(c));
    let reclaimable: u64 = files.iter().skip(1).map(|(_, r)| r).sum();
    if reclaimable == 0 {
        return None; // already clones of each other: nothing to gain
    }
    let size = files[0].0.size;
    Some(DupeGroup {
        size,
        hash: hash[..8].iter().map(|b| format!("{b:02x}")).collect(),
        reclaimable,
        files: files
            .into_iter()
            .enumerate()
            .map(|(i, (c, r))| DupeFile {
                path: c.path.to_string_lossy().into_owned(),
                bytes: c.alloc,
                reclaimable: r,
                last_used: c.last_used,
                keep: i == 0,
            })
            .collect(),
    })
}

/// Lower is a better copy to keep: organized folders over Downloads/Trash, then names
/// that don't look like copies, then the oldest, then the shortest path.
fn keeper_rank(c: &Cand) -> (u8, bool, i64, usize) {
    let place = match c.category {
        Category::Documents | Category::Media => 0,
        Category::Other => 1,
        Category::Downloads => 2,
        _ => 3,
    };
    let stem = c.path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    (place, looks_like_copy(&stem), c.created, c.path.as_os_str().len())
}

/// "report copy", "report (2)", "report-1", "report 2".
fn looks_like_copy(stem: &str) -> bool {
    if stem.ends_with(" copy") || stem.contains(" copy ") || stem.ends_with("-copy") || stem.ends_with("_copy") {
        return true;
    }
    let trimmed = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let had_digits = trimmed.len() < stem.len();
    (stem.ends_with(')') && stem.trim_end_matches(')').trim_end_matches(|c: char| c.is_ascii_digit()).ends_with(" ("))
        || (had_digits && (trimmed.ends_with(' ') || trimmed.ends_with('-') || trimmed.ends_with('_')) && stem.len() - trimmed.len() <= 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::category::Classifier;
    use crate::scanner::{Progress, ScanOptions};
    use crate::test_util::{set_times as touch, TempDir};

    const MB: usize = 1 << 20;

    fn content(seed: u8) -> Vec<u8> {
        (0..2 * MB).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
    }

    fn put(home: &Path, rel: &str, data: &[u8]) -> PathBuf {
        let p = home.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data).unwrap();
        p
    }

    fn scanned(home: &Path) -> Index {
        let mut idx = Index::open_in_memory().unwrap();
        let opts = ScanOptions { roots: vec![home.to_path_buf()], file_record_min: 100_000 };
        idx.scan(&opts, &Classifier::new(home), None, &Progress::default(), &AtomicBool::new(false)).unwrap().unwrap();
        idx
    }

    fn find(idx: &mut Index, home: &Path) -> DupeReport {
        idx.find_duplicates(home, crate::platform::current(), MB as u64, &DupeProgress::default(), &AtomicBool::new(false))
            .unwrap()
            .unwrap()
    }

    fn rel(home: &Path, p: &str) -> String {
        p.strip_prefix(home.to_str().unwrap()).unwrap().trim_start_matches('/').to_string()
    }

    #[test]
    fn finds_exact_duplicates_only() {
        let d = TempDir::new();
        let home = d.0.join("home");
        let a = content(1);
        put(&home, "Documents/report.pdf", &a);
        let dl = put(&home, "Downloads/report.pdf", &a);
        put(&home, "Downloads/report (1).pdf", &a);
        // Same size and identical first/last 16 KB, different middle: not a duplicate.
        let mut b = a.clone();
        b[MB] ^= 0xff;
        put(&home, "Documents/almost.pdf", &b);
        // Copies apps manage themselves, and small files, are out of scope.
        put(&home, "Library/Application Support/App/report.pdf", &a);
        put(&home, "Documents/small1.txt", &[9u8; 1000]);
        put(&home, "Documents/small2.txt", &[9u8; 1000]);
        touch(&dl, 1_000_000_000, 1_000_000_000);

        let mut idx = scanned(&home);
        let report = find(&mut idx, &home);

        assert_eq!(report.groups.len(), 1, "{:#?}", report.groups);
        let g = &report.groups[0];
        let paths: Vec<_> = g.files.iter().map(|f| rel(&home, &f.path)).collect();
        assert_eq!(paths.len(), 3, "{paths:?}");
        assert_eq!(paths[0], "Documents/report.pdf", "keeps the organized original");
        assert!(g.files[0].keep && !g.files[1].keep && !g.files[2].keep);
        assert!(g.reclaimable >= 2 * (2 * MB) as u64);

        // Hashing didn't touch the file's "last used" time.
        assert_eq!(std::fs::metadata(&dl).unwrap().atime(), 1_000_000_000);

        // Second run: everything comes from the hash cache.
        let again = find(&mut idx, &home);
        assert_eq!(again.bytes_read, 0);
        assert_eq!(again.groups.len(), 1);
    }

    #[test]
    fn clones_are_not_duplicates_worth_removing() {
        let d = TempDir::new();
        let home = d.0.join("home");
        let a = put(&home, "Documents/a.bin", &content(2));
        crate::platform::current().clone_file(&a, &home.join("Documents/b.bin")).unwrap();
        let mut idx = scanned(&home);
        assert!(find(&mut idx, &home).groups.is_empty());
    }

    #[test]
    fn replace_with_clones_frees_space_and_keeps_paths() {
        let d = TempDir::new();
        let home = d.0.join("home");
        let data = content(3);
        let keep = put(&home, "Documents/movie.mov", &data);
        let extra = put(&home, "Downloads/movie.mov", &data);
        let changed = put(&home, "Downloads/movie copy.mov", &data);
        touch(&extra, 1_200_000_000, 1_100_000_000);
        let mut idx = scanned(&home);
        let platform = crate::platform::current();
        assert_eq!(find(&mut idx, &home).groups[0].files.len(), 3);

        // Changes after the search must be caught.
        let mut altered = data.clone();
        altered[MB] ^= 1;
        std::fs::write(&changed, &altered).unwrap();

        let s = |p: &Path| p.to_string_lossy().into_owned();
        let report = idx.replace_with_clones(&s(&keep), &[s(&extra), s(&changed)], &home, platform).unwrap();
        assert_eq!(report.replaced.len(), 1, "{:?}", report.failed);
        assert_eq!(report.failed.len(), 1);
        assert!(report.bytes >= (2 * MB) as u64);

        assert_eq!(std::fs::read(&extra).unwrap(), data, "path still has the content");
        let m = std::fs::metadata(&extra).unwrap();
        assert_eq!((m.atime(), m.mtime()), (1_200_000_000, 1_100_000_000), "timestamps carried over");
        assert_eq!(platform.clone_info(&extra).unwrap().private_size, 0, "now shares blocks");
        assert_eq!(platform.clone_info(&keep).unwrap().clone_id, platform.clone_info(&extra).unwrap().clone_id);
        assert_eq!(std::fs::read(&changed).unwrap(), altered, "changed file untouched");
        assert!(!home.join("Downloads/.movie.mov.tidyspace-clone").exists());
    }

    #[test]
    fn copy_names() {
        for s in ["report copy", "report (2)", "report-1", "report 2", "report copy 3", "photo_copy"] {
            assert!(looks_like_copy(s), "{s}");
        }
        for s in ["report", "ubuntu-24.04", "img_2024", "track 2024", "v2"] {
            assert!(!looks_like_copy(s), "{s}");
        }
    }
}

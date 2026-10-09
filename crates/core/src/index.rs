//! On-disk index of the latest scan (SQLite, WAL mode).
//!
//! A scan replaces the previous tree inside one transaction, so readers on another
//! connection keep seeing the last complete scan until the new one commits.
//! Only directories and large files are stored; small files are folded into their
//! directory's totals to keep the database small.

use crate::category::{Category, Classifier};
use crate::platform::VolumeInfo;
use crate::scanner::{self, DirRecord, Progress, Record, ScanOptions};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
CREATE TABLE IF NOT EXISTS scans (
    id INTEGER PRIMARY KEY,
    started_at INTEGER NOT NULL,
    finished_at INTEGER NOT NULL,
    total_bytes INTEGER NOT NULL,
    files INTEGER NOT NULL,
    dirs INTEGER NOT NULL,
    denied INTEGER NOT NULL,
    volume_total INTEGER,
    volume_used INTEGER,
    volume_available INTEGER
);
CREATE TABLE IF NOT EXISTS scan_categories (
    scan_id INTEGER NOT NULL,
    category INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    files INTEGER NOT NULL,
    PRIMARY KEY (scan_id, category)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS dirs (
    id INTEGER PRIMARY KEY,
    parent INTEGER,
    name TEXT NOT NULL,
    category INTEGER NOT NULL,
    own_bytes INTEGER NOT NULL,
    own_files INTEGER NOT NULL,
    total_bytes INTEGER NOT NULL,
    total_files INTEGER NOT NULL,
    mtime INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS dirs_parent ON dirs (parent, total_bytes DESC);
CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY,
    dir INTEGER NOT NULL,
    name TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    logical INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    atime INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS files_dir ON files (dir, bytes DESC);
CREATE TABLE IF NOT EXISTS denied (path TEXT PRIMARY KEY);
";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryTotal {
    pub category: Category,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub id: i64,
    pub started_at: i64,
    pub finished_at: i64,
    pub total_bytes: u64,
    pub files: u64,
    pub dirs: u64,
    /// Folders macOS wouldn't let us read (usually: Full Disk Access not granted).
    pub denied: u64,
    pub categories: Vec<CategoryTotal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    Dir,
    File,
    /// Files below the per-file recording threshold, aggregated.
    SmallFiles,
    /// Children folded together because there are too many to show.
    Rest,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub kind: NodeKind,
    /// Dir id for `Dir`, file id for `File`, absent for aggregates.
    pub id: Option<i64>,
    pub name: String,
    pub bytes: u64,
    pub files: u64,
    pub category: Category,
    /// Seconds since the epoch. For files this is last access, for dirs last modification.
    pub last_used: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crumb {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirListing {
    /// Root → this directory. Empty for the virtual top level.
    pub path: Vec<Crumb>,
    pub full_path: Option<String>,
    pub bytes: u64,
    pub children: Vec<Node>,
}

pub struct Index {
    conn: Connection,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Index {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Index { conn })
    }

    #[cfg(test)]
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Index { conn })
    }

    /// Runs a full scan and replaces the stored tree. Returns `None` if cancelled,
    /// in which case the previous scan is left untouched.
    pub fn scan(
        &mut self,
        opts: &ScanOptions,
        classifier: &Classifier,
        volume: Option<VolumeInfo>,
        progress: &Progress,
        cancel: &AtomicBool,
    ) -> rusqlite::Result<Option<ScanSummary>> {
        let started_at = now();
        let tx = self.conn.transaction()?;
        tx.execute_batch("DELETE FROM dirs; DELETE FROM files; DELETE FROM denied;")?;

        let mut dirs: Vec<Option<DirRecord>> = Vec::new();
        let (sink, records) = std::sync::mpsc::sync_channel::<Record>(8192);
        std::thread::scope(|s| -> rusqlite::Result<()> {
            s.spawn(move || scanner::walk(opts, classifier, progress, cancel, sink));

            let mut insert_file = tx.prepare(
                "INSERT INTO files (dir, name, bytes, logical, mtime, atime) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut insert_denied = tx.prepare("INSERT OR IGNORE INTO denied (path) VALUES (?1)")?;
            // Keep draining even after an error so the walker never blocks on a full channel.
            let mut result = Ok(());
            for record in records {
                if result.is_err() {
                    continue;
                }
                result = match record {
                    Record::File(f) => insert_file
                        .execute(params![f.dir, f.name, f.bytes, f.logical, f.mtime, f.atime])
                        .map(drop),
                    Record::Denied(p) => insert_denied.execute([p.to_string_lossy()]).map(drop),
                    Record::Dir(d) => {
                        let i = d.id as usize;
                        if dirs.len() <= i {
                            dirs.resize_with(i + 1, || None);
                        }
                        dirs[i] = Some(d);
                        Ok(())
                    }
                };
            }
            result
        })?;

        if cancel.load(Relaxed) {
            return Ok(None); // dropping `tx` rolls back
        }

        // Children always have larger ids than their parent, so one reverse pass
        // pushes every subtree total up to its parent.
        let mut totals: Vec<(u64, u64)> =
            dirs.iter().map(|d| d.as_ref().map_or((0, 0), |d| (d.own_bytes, d.own_files))).collect();
        for i in (0..dirs.len()).rev() {
            if let Some(p) = dirs[i].as_ref().and_then(|d| d.parent) {
                let (b, f) = totals[i];
                totals[p as usize].0 += b;
                totals[p as usize].1 += f;
            }
        }

        let mut by_category = [(0u64, 0u64); Category::ALL.len()];
        let (mut total_bytes, mut total_files) = (0u64, 0u64);
        {
            let mut insert_dir = tx.prepare(
                "INSERT INTO dirs (id, parent, name, category, own_bytes, own_files, total_bytes, total_files, mtime)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for (d, (tb, tf)) in dirs.iter().zip(&totals) {
                let Some(d) = d else { continue };
                insert_dir.execute(params![
                    d.id,
                    d.parent,
                    d.name,
                    d.category as u8,
                    d.own_bytes,
                    d.own_files,
                    tb,
                    tf,
                    d.mtime
                ])?;
                let c = &mut by_category[d.category as usize];
                c.0 += d.own_bytes;
                c.1 += d.own_files;
                total_bytes += d.own_bytes;
                total_files += d.own_files;
            }
        }

        let denied = progress.denied.load(Relaxed);
        let dir_count = dirs.iter().flatten().count() as u64;
        let finished_at = now();
        tx.execute(
            "INSERT INTO scans (started_at, finished_at, total_bytes, files, dirs, denied,
                                volume_total, volume_used, volume_available)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                started_at,
                finished_at,
                total_bytes,
                total_files,
                dir_count,
                denied,
                volume.map(|v| v.total),
                volume.map(|v| v.used),
                volume.map(|v| v.available)
            ],
        )?;
        let scan_id = tx.last_insert_rowid();
        {
            let mut insert_cat = tx.prepare(
                "INSERT INTO scan_categories (scan_id, category, bytes, files) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (cat, (bytes, files)) in Category::ALL.iter().zip(by_category) {
                insert_cat.execute(params![scan_id, *cat as u8, bytes, files])?;
            }
        }
        tx.commit()?;
        self.latest_summary()
    }

    pub fn latest_summary(&self) -> rusqlite::Result<Option<ScanSummary>> {
        let Some(mut summary) = self
            .conn
            .query_row(
                "SELECT id, started_at, finished_at, total_bytes, files, dirs, denied
                 FROM scans ORDER BY id DESC LIMIT 1",
                [],
                |r| {
                    Ok(ScanSummary {
                        id: r.get(0)?,
                        started_at: r.get(1)?,
                        finished_at: r.get(2)?,
                        total_bytes: r.get(3)?,
                        files: r.get(4)?,
                        dirs: r.get(5)?,
                        denied: r.get(6)?,
                        categories: Vec::new(),
                    })
                },
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut stmt = self
            .conn
            .prepare("SELECT category, bytes, files FROM scan_categories WHERE scan_id = ?1 ORDER BY category")?;
        summary.categories = stmt
            .query_map([summary.id], |r| {
                Ok(CategoryTotal { category: Category::from_u8(r.get(0)?), bytes: r.get(1)?, files: r.get(2)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(summary))
    }

    /// The children of a directory (or the scan roots when `dir` is `None`), largest
    /// first. At most `limit` entries; the remainder is folded into one `Rest` node.
    pub fn children(&self, dir: Option<i64>, limit: usize) -> rusqlite::Result<DirListing> {
        let limit = limit.max(1);
        let mut nodes: Vec<Node> = Vec::new();

        let dir_row = |r: &rusqlite::Row| -> rusqlite::Result<Node> {
            Ok(Node {
                kind: NodeKind::Dir,
                id: Some(r.get(0)?),
                name: r.get(1)?,
                bytes: r.get(2)?,
                files: r.get(3)?,
                category: Category::from_u8(r.get(4)?),
                last_used: Some(r.get(5)?),
            })
        };
        let sql_dirs = "SELECT id, name, total_bytes, total_files, category, mtime FROM dirs
                        WHERE parent IS ?1 ORDER BY total_bytes DESC LIMIT ?2";
        nodes.extend(self.conn.prepare(sql_dirs)?.query_map(params![dir, limit + 1], dir_row)?.flatten());

        let (path, full_path, bytes) = match dir {
            None => (Vec::new(), None, nodes.iter().map(|n| n.bytes).sum()),
            Some(id) => {
                let (own_bytes, own_files, total, category): (u64, u64, u64, u8) = self.conn.query_row(
                    "SELECT own_bytes, own_files, total_bytes, category FROM dirs WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?;
                let mut listed_bytes = 0u64;
                let mut listed_files = 0u64;
                let mut stmt = self.conn.prepare(
                    "SELECT id, name, bytes, atime, mtime FROM files WHERE dir = ?1 ORDER BY bytes DESC",
                )?;
                let category = Category::from_u8(category);
                for f in stmt.query_map([id], |r| {
                    let atime: i64 = r.get(3)?;
                    let mtime: i64 = r.get(4)?;
                    Ok(Node {
                        kind: NodeKind::File,
                        id: Some(r.get(0)?),
                        name: r.get(1)?,
                        bytes: r.get(2)?,
                        files: 1,
                        category,
                        last_used: Some(atime.max(mtime)),
                    })
                })? {
                    let f = f?;
                    listed_bytes += f.bytes;
                    listed_files += 1;
                    nodes.push(f);
                }
                let small_files = own_files.saturating_sub(listed_files);
                if small_files > 0 {
                    nodes.push(Node {
                        kind: NodeKind::SmallFiles,
                        id: None,
                        name: format!("{small_files} smaller files"),
                        bytes: own_bytes.saturating_sub(listed_bytes),
                        files: small_files,
                        category,
                        last_used: None,
                    });
                }
                let path = self.path(id)?;
                let full = path_string(&path);
                (path, Some(full), total)
            }
        };

        nodes.retain(|n| n.bytes > 0);
        nodes.sort_by_key(|n| std::cmp::Reverse(n.bytes));
        if nodes.len() > limit {
            let rest = nodes.split_off(limit - 1);
            nodes.push(Node {
                kind: NodeKind::Rest,
                id: None,
                name: format!("{} more items", rest.len()),
                bytes: rest.iter().map(|n| n.bytes).sum(),
                files: rest.iter().map(|n| n.files).sum(),
                category: rest[0].category,
                last_used: None,
            });
        }
        Ok(DirListing { path, full_path, bytes, children: nodes })
    }

    /// Root → `dir` breadcrumbs.
    pub fn path(&self, dir: i64) -> rusqlite::Result<Vec<Crumb>> {
        let mut stmt = self.conn.prepare(
            "WITH RECURSIVE up(id, parent, name, depth) AS (
                 SELECT id, parent, name, 0 FROM dirs WHERE id = ?1
                 UNION ALL
                 SELECT d.id, d.parent, d.name, up.depth + 1 FROM dirs d JOIN up ON d.id = up.parent
             )
             SELECT id, name FROM up ORDER BY depth DESC",
        )?;
        let crumbs = stmt.query_map([dir], |r| Ok(Crumb { id: r.get(0)?, name: r.get(1)? }))?;
        crumbs.collect()
    }
}

/// Joins crumbs into a filesystem path. The first crumb is a root and already absolute.
fn path_string(path: &[Crumb]) -> String {
    let mut out = std::path::PathBuf::new();
    for c in path {
        out.push(&c.name);
    }
    out.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> tempdir::Dir {
        let d = tempdir::Dir::new();
        fs::create_dir_all(d.0.join("Downloads/sub")).unwrap();
        fs::create_dir_all(d.0.join("Documents/proj/node_modules/pkg")).unwrap();
        fs::write(d.0.join("Downloads/big.dmg"), vec![1u8; 300_000]).unwrap();
        fs::write(d.0.join("Downloads/sub/small.txt"), b"hello").unwrap();
        fs::write(d.0.join("Documents/proj/node_modules/pkg/index.js"), vec![2u8; 50_000]).unwrap();
        fs::write(d.0.join("Documents/notes.txt"), vec![3u8; 10_000]).unwrap();
        d
    }

    fn scan(idx: &mut Index, root: &Path) -> ScanSummary {
        let opts = ScanOptions { roots: vec![root.to_path_buf()], file_record_min: 100_000 };
        let classifier = Classifier::new(root);
        idx.scan(&opts, &classifier, None, &Progress::default(), &AtomicBool::new(false))
            .unwrap()
            .unwrap()
    }

    fn category_bytes(s: &ScanSummary, c: Category) -> u64 {
        s.categories.iter().find(|t| t.category == c).unwrap().bytes
    }

    #[test]
    fn scan_aggregates_sizes_and_categories() {
        let d = fixture();
        let mut idx = Index::open_in_memory().unwrap();
        let s = scan(&mut idx, &d.0);

        assert_eq!(s.files, 4);
        assert_eq!(s.dirs, 7);
        let downloads = category_bytes(&s, Category::Downloads);
        assert!(downloads >= 300_000, "big.dmg is in Downloads: {downloads}");
        assert!(category_bytes(&s, Category::Developer) >= 50_000, "node_modules is Developer");
        assert_eq!(s.categories.iter().map(|c| c.bytes).sum::<u64>(), s.total_bytes);

        let top = idx.children(None, 10).unwrap();
        assert_eq!(top.children.len(), 1);
        assert_eq!(top.children[0].bytes, s.total_bytes, "root total includes the whole tree");
    }

    #[test]
    fn hard_links_count_once() {
        let d = fixture();
        fs::hard_link(d.0.join("Downloads/big.dmg"), d.0.join("Downloads/sub/big-link.dmg")).unwrap();
        let mut idx = Index::open_in_memory().unwrap();
        let s = scan(&mut idx, &d.0);
        assert_eq!(s.files, 4);
        assert!(category_bytes(&s, Category::Downloads) < 600_000);
    }

    #[test]
    fn listing_shows_large_files_and_folds_small_ones() {
        let d = fixture();
        let mut idx = Index::open_in_memory().unwrap();
        scan(&mut idx, &d.0);
        let root = idx.children(None, 10).unwrap().children[0].id.unwrap();
        let downloads = idx
            .children(Some(root), 10)
            .unwrap()
            .children
            .into_iter()
            .find(|n| n.name == "Downloads")
            .unwrap();
        let listing = idx.children(downloads.id, 10).unwrap();

        assert_eq!(listing.path.last().unwrap().name, "Downloads");
        assert!(listing.full_path.unwrap().ends_with("/Downloads"));
        assert_eq!(listing.children[0].kind, NodeKind::File);
        assert_eq!(listing.children[0].name, "big.dmg");
        assert!(listing.children.iter().any(|n| n.kind == NodeKind::Dir && n.name == "sub"));
        assert_eq!(listing.children.iter().map(|n| n.bytes).sum::<u64>(), listing.bytes);
    }

    #[test]
    fn limit_folds_the_tail() {
        let d = fixture();
        let mut idx = Index::open_in_memory().unwrap();
        scan(&mut idx, &d.0);
        let root = idx.children(None, 10).unwrap().children[0].id.unwrap();
        let listing = idx.children(Some(root), 1).unwrap();
        assert_eq!(listing.children.len(), 1);
        assert_eq!(listing.children[0].kind, NodeKind::Rest);
        assert_eq!(listing.children[0].bytes, listing.bytes);
    }

    #[test]
    fn cancelled_scan_keeps_previous_result() {
        let d = fixture();
        let mut idx = Index::open_in_memory().unwrap();
        let first = scan(&mut idx, &d.0);
        let opts = ScanOptions { roots: vec![d.0.clone()], file_record_min: 1 };
        let cancelled = idx
            .scan(&opts, &Classifier::new(&d.0), None, &Progress::default(), &AtomicBool::new(true))
            .unwrap();
        assert!(cancelled.is_none());
        assert_eq!(idx.latest_summary().unwrap().unwrap().id, first.id);
        assert_eq!(idx.children(None, 10).unwrap().children[0].bytes, first.total_bytes);
    }

    /// Minimal self-cleaning temp dir, to avoid a dev-dependency.
    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                use std::sync::atomic::{AtomicU32, Ordering};
                static N: AtomicU32 = AtomicU32::new(0);
                let p = std::env::temp_dir().join(format!(
                    "tidyspace-test-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::Relaxed)
                ));
                std::fs::create_dir_all(&p).unwrap();
                Dir(p.canonicalize().unwrap())
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }
}

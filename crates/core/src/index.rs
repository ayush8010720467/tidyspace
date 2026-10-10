//! On-disk index of the latest scan (SQLite, WAL mode).
//!
//! A scan replaces the previous tree inside one transaction, so readers on another
//! connection keep seeing the last complete scan until the new one commits.
//! Only directories and large files are stored; small files are folded into their
//! directory's totals to keep the database small.

use crate::category::{Category, Classifier};
use crate::platform::VolumeInfo;
use crate::rules::Rule;
use crate::scanner::{self, DirRecord, Progress, Record, ScanOptions};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};

/// Bump when the schema changes. The index is a cache of the disk, so an old
/// version is simply dropped and rebuilt by the next scan.
const SCHEMA_VERSION: i64 = 3;

const DROP_ALL: &str = "
DROP TABLE IF EXISTS scans;
DROP TABLE IF EXISTS scan_categories;
DROP TABLE IF EXISTS dirs;
DROP TABLE IF EXISTS files;
DROP TABLE IF EXISTS denied;
";

const SCHEMA: &str = "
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
    mtime INTEGER NOT NULL,
    -- Latest access/modification of any file in the subtree; for app bundles, last launch.
    last_used INTEGER NOT NULL,
    -- Spotlight: last time the user opened this item (apps, bundles), if known.
    opened_at INTEGER,
    -- Holds a project marker (.git, package.json, ...).
    project INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS dirs_parent ON dirs (parent, total_bytes DESC);
CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY,
    dir INTEGER NOT NULL,
    name TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    logical INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    atime INTEGER NOT NULL,
    opened_at INTEGER
);
CREATE INDEX IF NOT EXISTS files_dir ON files (dir, bytes DESC);
CREATE TABLE IF NOT EXISTS denied (path TEXT PRIMARY KEY);

-- Cleanup history. Not dropped on schema rebuilds: it's the user's undo log.
CREATE TABLE IF NOT EXISTS cleanups (
    id INTEGER PRIMARY KEY,
    created_at INTEGER NOT NULL,
    undone_at INTEGER
);
CREATE TABLE IF NOT EXISTS cleanup_items (
    cleanup_id INTEGER NOT NULL,
    original_path TEXT NOT NULL,
    trashed_path TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    restored INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS cleanup_items_cleanup ON cleanup_items (cleanup_id);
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
    /// Seconds since the epoch: latest open, access or modification. For a folder, the
    /// latest of anything inside it; for an app, its last launch.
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// Dir id when `is_dir`, file id otherwise.
    pub id: i64,
    pub is_dir: bool,
    pub path: String,
    pub bytes: u64,
    pub files: u64,
    pub last_used: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateGroup {
    pub rule: Rule,
    pub bytes: u64,
    /// Largest first, at most [`MAX_GROUP_ITEMS`]; `bytes` covers all of them.
    pub items: Vec<Candidate>,
    pub item_count: usize,
}

const MAX_GROUP_ITEMS: usize = 100;

pub struct Index {
    pub(crate) conn: Connection,
}

pub(crate) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Index {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        Self::migrate(conn)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        Self::migrate(Connection::open_in_memory()?)
    }

    fn migrate(conn: Connection) -> rusqlite::Result<Self> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            conn.execute_batch(DROP_ALL)?;
        }
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(crate::dupes::HASH_SCHEMA)?;
        conn.execute_batch(crate::settings::SETTINGS_SCHEMA)?;
        conn.execute_batch(crate::network::TRAFFIC_SCHEMA)?;
        conn.execute_batch(crate::network::ENDPOINTS_SCHEMA)?;
        conn.execute_batch(crate::network::CONNECTION_LOG_SCHEMA)?;
        conn.execute_batch(crate::devices::DEVICES_SCHEMA)?;
        conn.execute_batch(crate::privacy::PRIVACY_SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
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
        let opened = std::thread::scope(|s| -> rusqlite::Result<Vec<(PathBuf, i64)>> {
            s.spawn(move || scanner::walk(opts, classifier, progress, cancel, sink));
            let spotlight = s.spawn(|| crate::platform::current().last_opened(&opts.roots));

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
            result?;
            Ok(spotlight.join().unwrap_or_default())
        })?;

        if cancel.load(Relaxed) {
            return Ok(None); // dropping `tx` rolls back
        }

        // Children always have larger ids than their parent, so one reverse pass
        // pushes every subtree total (and latest use) up to its parent.
        let mut totals: Vec<(u64, u64)> =
            dirs.iter().map(|d| d.as_ref().map_or((0, 0), |d| (d.own_bytes, d.own_files))).collect();
        let mut last_used: Vec<i64> =
            dirs.iter().map(|d| d.as_ref().map_or(0, |d| d.own_accessed.max(d.own_modified))).collect();
        for i in (0..dirs.len()).rev() {
            if let Some(p) = dirs[i].as_ref().and_then(|d| d.parent) {
                let (b, f) = totals[i];
                totals[p as usize].0 += b;
                totals[p as usize].1 += f;
                last_used[p as usize] = last_used[p as usize].max(last_used[i]);
            }
        }

        // An app bundle's subtree changes on every update, so its "last used" is when
        // its executable was last read (= launched), or Spotlight's date if later.
        for (app, launched) in app_launch_times(&dirs) {
            last_used[app] = launched;
        }
        let mut dir_opened: Vec<Option<i64>> = vec![None; dirs.len()];
        let mut file_opened: Vec<(u32, &str, i64)> = Vec::new();
        {
            let lookup = PathLookup::new(&dirs);
            for (path, when) in &opened {
                match lookup.resolve(path) {
                    Some(Resolved::Dir(id)) => {
                        let id = id as usize;
                        dir_opened[id] = Some(dir_opened[id].unwrap_or(0).max(*when));
                        last_used[id] = last_used[id].max(*when);
                    }
                    Some(Resolved::File(dir, name)) => file_opened.push((dir, name, *when)),
                    None => {}
                }
            }
        }
        {
            let mut update = tx.prepare("UPDATE files SET opened_at = ?3 WHERE dir = ?1 AND name = ?2")?;
            for (dir, name, when) in &file_opened {
                update.execute(params![dir, name, when])?;
            }
        }

        let mut by_category = [(0u64, 0u64); Category::ALL.len()];
        let (mut total_bytes, mut total_files) = (0u64, 0u64);
        {
            let mut insert_dir = tx.prepare(
                "INSERT INTO dirs (id, parent, name, category, own_bytes, own_files, total_bytes, total_files, mtime,
                                   last_used, opened_at, project)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )?;
            for (i, (d, (tb, tf))) in dirs.iter().zip(&totals).enumerate() {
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
                    d.mtime,
                    last_used[i],
                    dir_opened[i],
                    d.is_project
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
        let sql_dirs = "SELECT id, name, total_bytes, total_files, category, last_used FROM dirs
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
                    "SELECT id, name, bytes, atime, mtime, opened_at FROM files WHERE dir = ?1 ORDER BY bytes DESC",
                )?;
                let category = Category::from_u8(category);
                for f in stmt.query_map([id], |r| {
                    let atime: i64 = r.get(3)?;
                    let mtime: i64 = r.get(4)?;
                    let opened: Option<i64> = r.get(5)?;
                    Ok(Node {
                        kind: NodeKind::File,
                        id: Some(r.get(0)?),
                        name: r.get(1)?,
                        bytes: r.get(2)?,
                        files: 1,
                        category,
                        last_used: Some(atime.max(mtime).max(opened.unwrap_or(0))),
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

    /// Folders matching each cleanup rule, largest first. A folder is claimed by the
    /// first rule that matches it (or an ancestor), so nothing is counted twice.
    pub fn cleanup_candidates(&self, rules: &[Rule], home: &Path) -> rusqlite::Result<Vec<CandidateGroup>> {
        Ok(self.rule_groups(rules, home, &self.parent_map()?)?.0)
    }

    /// `parents[id]` = parent dir id.
    pub(crate) fn parent_map(&self) -> rusqlite::Result<Vec<Option<i64>>> {
        let mut parents: Vec<Option<i64>> = Vec::new();
        for row in self.conn.prepare("SELECT id, parent FROM dirs")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (id, parent): (i64, Option<i64>) = row?;
            let i = id as usize;
            if parents.len() <= i {
                parents.resize(i + 1, None);
            }
            parents[i] = parent;
        }
        Ok(parents)
    }

    /// Rule matches plus every dir they claimed.
    pub(crate) fn rule_groups(
        &self,
        rules: &[Rule],
        home: &Path,
        parents: &[Option<i64>],
    ) -> rusqlite::Result<(Vec<CandidateGroup>, std::collections::HashSet<i64>)> {
        let ancestors = |id: i64| std::iter::successors(parents.get(id as usize).copied().flatten(), |p| {
            parents.get(*p as usize).copied().flatten()
        });

        let home_id: Option<i64> = self
            .conn
            .query_row("SELECT id FROM dirs WHERE parent IS NULL AND name = ?1", [home.to_string_lossy()], |r| r.get(0))
            .optional()?;
        let mut child = self.conn.prepare("SELECT id FROM dirs WHERE parent = ?1 AND name = ?2")?;
        let mut all_children = self.conn.prepare("SELECT id FROM dirs WHERE parent = ?1")?;
        let mut by_name = self.conn.prepare(
            "SELECT d.id FROM dirs d LEFT JOIN dirs p ON p.id = d.parent
             WHERE d.name = ?1 AND (?2 = 0 OR p.project = 1)",
        )?;
        let mut info = self.conn.prepare("SELECT total_bytes, total_files, last_used, name FROM dirs WHERE id = ?1")?;

        let mut claimed: std::collections::HashSet<i64> = Default::default();
        let mut claimed_ancestors: std::collections::HashSet<i64> = Default::default();
        let mut groups = Vec::new();

        for rule in rules {
            let mut matches: Vec<i64> = Vec::new();
            if let Some(name) = &rule.dir_name {
                let found: Vec<i64> = by_name
                    .query_map(params![name, rule.require_project_parent], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let set: std::collections::HashSet<i64> = found.iter().copied().collect();
                // Outermost only: node_modules inside node_modules is part of the outer one.
                matches.extend(found.into_iter().filter(|id| !ancestors(*id).any(|a| set.contains(&a))));
            } else if let Some(home_id) = home_id {
                for pattern in &rule.paths {
                    let Some(rel) = pattern.strip_prefix("~/") else { continue };
                    let mut frontier = vec![home_id];
                    for comp in rel.split('/').filter(|c| !c.is_empty()) {
                        let mut next = Vec::new();
                        for id in frontier {
                            if comp == "*" {
                                for c in all_children.query_map([id], |r| r.get(0))? {
                                    next.push(c?);
                                }
                            } else if let Some(c) = child.query_row(params![id, comp], |r| r.get(0)).optional()? {
                                next.push(c);
                            }
                        }
                        frontier = next;
                    }
                    matches.extend(frontier);
                }
            }

            let mut items = Vec::new();
            for id in matches {
                // Skip anything already counted: the folder itself, something above it,
                // or something inside it.
                if claimed.contains(&id) || claimed_ancestors.contains(&id) || ancestors(id).any(|a| claimed.contains(&a)) {
                    continue;
                }
                let (bytes, files, last_used, name): (u64, u64, i64, String) =
                    info.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                if bytes == 0 || rule.exclude_prefixes.iter().any(|p| name.starts_with(p.as_str())) {
                    continue;
                }
                claimed.insert(id);
                claimed_ancestors.extend(ancestors(id));
                items.push(Candidate { id, is_dir: true, path: String::new(), bytes, files, last_used });
            }
            if items.is_empty() {
                continue;
            }
            items.sort_by_key(|c| std::cmp::Reverse(c.bytes));
            let bytes = items.iter().map(|c| c.bytes).sum();
            let item_count = items.len();
            items.truncate(MAX_GROUP_ITEMS);
            for c in &mut items {
                c.path = path_string(&self.path(c.id)?);
            }
            groups.push(CandidateGroup { rule: rule.clone(), bytes, items, item_count });
        }
        groups.sort_by_key(|g| std::cmp::Reverse(g.bytes));
        Ok((groups, claimed))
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

/// For each app bundle (`X.app/Contents/MacOS`), the latest access time of its
/// executables, keyed by the bundle's dir index.
fn app_launch_times(dirs: &[Option<DirRecord>]) -> Vec<(usize, i64)> {
    let name_of = |id: u32| dirs.get(id as usize).and_then(|d| d.as_ref());
    dirs.iter()
        .flatten()
        .filter(|d| d.name == "MacOS" && d.own_accessed > 0)
        .filter_map(|macos| {
            let contents = name_of(macos.parent?)?;
            let app = name_of(contents.parent?)?;
            (contents.name == "Contents" && app.name.ends_with(".app"))
                .then_some((app.id as usize, macos.own_accessed))
        })
        .collect()
}

enum Resolved<'a> {
    Dir(u32),
    /// A file, by its directory and name.
    File(u32, &'a str),
}

/// Maps absolute paths onto scanned directories, without storing full paths.
struct PathLookup<'a> {
    roots: Vec<(&'a Path, u32)>,
    children: HashMap<(u32, &'a str), u32>,
}

impl<'a> PathLookup<'a> {
    fn new(dirs: &'a [Option<DirRecord>]) -> Self {
        let mut roots = Vec::new();
        let mut children = HashMap::with_capacity(dirs.len());
        for d in dirs.iter().flatten() {
            match d.parent {
                None => roots.push((Path::new(d.name.as_str()), d.id)),
                Some(p) => {
                    children.insert((p, d.name.as_str()), d.id);
                }
            }
        }
        PathLookup { roots, children }
    }

    fn resolve<'p>(&self, path: &'p Path) -> Option<Resolved<'p>> {
        let (root, mut id) = self.roots.iter().find(|(r, _)| path.starts_with(r)).copied()?;
        let rest: Vec<&str> = path.strip_prefix(root).ok()?.iter().map(|c| c.to_str()).collect::<Option<_>>()?;
        let Some((last, dirs)) = rest.split_last() else { return Some(Resolved::Dir(id)) };
        for name in dirs {
            id = *self.children.get(&(id, *name))?;
        }
        Some(match self.children.get(&(id, *last)) {
            Some(d) => Resolved::Dir(*d),
            None => Resolved::File(id, last),
        })
    }
}

/// Joins crumbs into a filesystem path. The first crumb is a root and already absolute.
pub(crate) fn path_string(path: &[Crumb]) -> String {
    let mut out = std::path::PathBuf::new();
    for c in path {
        out.push(&c.name);
    }
    out.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{set_times, TempDir};
    use std::fs;

    fn fixture() -> TempDir {
        let d = TempDir::new();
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

    fn find(idx: &Index, parent: Option<i64>, name: &str) -> Node {
        idx.children(parent, 100)
            .unwrap()
            .children
            .into_iter()
            .find(|n| n.name == name)
            .unwrap_or_else(|| panic!("{name} not found"))
    }

    #[test]
    fn last_used_rolls_up_and_apps_use_their_executable() {
        let d = TempDir::new();
        let exe_dir = d.0.join("Applications/Old.app/Contents/MacOS");
        let res_dir = d.0.join("Applications/Old.app/Contents/Resources");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&res_dir).unwrap();
        fs::create_dir_all(d.0.join("Documents/a/b")).unwrap();
        fs::write(exe_dir.join("Old"), b"exe").unwrap();
        fs::write(res_dir.join("data"), b"res").unwrap();
        fs::write(d.0.join("Documents/a/b/deep.txt"), b"x").unwrap();
        fs::write(d.0.join("Documents/a/top.txt"), b"x").unwrap();

        set_times(&exe_dir.join("Old"), 1_000_000_000, 900_000_000); // launched 2001
        set_times(&res_dir.join("data"), 1_600_000_000, 1_600_000_000); // updated 2020
        set_times(&d.0.join("Documents/a/b/deep.txt"), 1_500_000_000, 1_400_000_000);
        set_times(&d.0.join("Documents/a/top.txt"), 1_300_000_000, 1_300_000_000);

        let mut idx = Index::open_in_memory().unwrap();
        scan(&mut idx, &d.0);
        let root = idx.children(None, 10).unwrap().children[0].id;

        let docs = find(&idx, root, "Documents");
        let a = find(&idx, docs.id, "a");
        assert_eq!(a.last_used, Some(1_500_000_000), "folder = latest use anywhere inside");

        let apps = find(&idx, root, "Applications");
        let app = find(&idx, apps.id, "Old.app");
        assert_eq!(app.last_used, Some(1_000_000_000), "app = executable's last access, not its update");
    }

    #[test]
    fn project_folders_are_developer() {
        let d = TempDir::new();
        fs::create_dir_all(d.0.join("Documents/site/.git")).unwrap();
        fs::create_dir_all(d.0.join("Documents/site/src")).unwrap();
        fs::write(d.0.join("Documents/site/src/main.js"), vec![0u8; 20_000]).unwrap();
        fs::write(d.0.join("Documents/essay.txt"), vec![0u8; 20_000]).unwrap();
        let mut idx = Index::open_in_memory().unwrap();
        let s = scan(&mut idx, &d.0);
        let root = idx.children(None, 10).unwrap().children[0].id;
        let docs = find(&idx, root, "Documents");
        assert_eq!(docs.category, Category::Documents);
        assert_eq!(find(&idx, docs.id, "site").category, Category::Developer);
        assert!(category_bytes(&s, Category::Developer) >= 20_000);
        assert!(category_bytes(&s, Category::Documents) >= 20_000);
    }

    #[test]
    fn path_lookup_resolves_dirs_and_files() {
        let rec = |id, parent, name: &str| {
            Some(DirRecord {
                id,
                parent,
                name: name.into(),
                category: Category::Other,
                own_bytes: 0,
                own_files: 0,
                mtime: 0,
                own_accessed: 0,
                own_modified: 0,
                is_project: false,
            })
        };
        let dirs = vec![rec(0, None, "/Users/me"), rec(1, Some(0), "Downloads"), rec(2, Some(1), "Thing.app")];
        let l = PathLookup::new(&dirs);
        assert!(matches!(l.resolve(Path::new("/Users/me")), Some(Resolved::Dir(0))));
        assert!(matches!(l.resolve(Path::new("/Users/me/Downloads/Thing.app")), Some(Resolved::Dir(2))));
        assert!(matches!(l.resolve(Path::new("/Users/me/Downloads/a.pdf")), Some(Resolved::File(1, "a.pdf"))));
        assert!(l.resolve(Path::new("/Users/me/Nope/a.pdf")).is_none());
        assert!(l.resolve(Path::new("/Volumes/x")).is_none());
    }

    #[test]
    fn old_schema_is_rebuilt() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE dirs (id INTEGER PRIMARY KEY, name TEXT); PRAGMA user_version = 1;").unwrap();
        let idx = Index::migrate(conn).unwrap();
        assert!(idx.latest_summary().unwrap().is_none());
        assert!(idx.children(None, 10).unwrap().children.is_empty());
    }

    #[test]
    fn cleanup_rules_match_once_each() {
        use crate::rules::{Risk, Rule};
        let d = TempDir::new();
        for dir in [
            "Library/Caches/Homebrew",
            "Library/Caches/com.example",
            "Library/Caches/com.apple.bird",
            "Library/Application Support/Slack/Cache",
            "proj/node_modules/a/node_modules",
            "other/node_modules",
        ] {
            fs::create_dir_all(d.0.join(dir)).unwrap();
            fs::write(d.0.join(dir).join("blob"), vec![1u8; 10_000]).unwrap();
        }
        fs::create_dir_all(d.0.join("Library/Caches/empty")).unwrap();

        let rule = |id: &str, paths: &[&str], dir_name: Option<&str>| Rule {
            id: id.into(),
            name: id.into(),
            why: String::new(),
            risk: Risk::Safe,
            manual: false,
            paths: paths.iter().map(|p| p.to_string()).collect(),
            dir_name: dir_name.map(Into::into),
            require_project_parent: false,
            exclude_prefixes: vec!["com.apple.".into()],
        };
        let rules = vec![
            rule("brew", &["~/Library/Caches/Homebrew"], None),
            rule("web", &["~/Library/Application Support/*/Cache"], None),
            rule("caches", &["~/Library/Caches/*", "~/Library/Caches"], None),
            rule("nm", &[], Some("node_modules")),
            rule("missing", &["~/Nope/*"], None),
        ];

        let mut idx = Index::open_in_memory().unwrap();
        scan(&mut idx, &d.0);
        let groups = idx.cleanup_candidates(&rules, &d.0).unwrap();
        let get = |id: &str| groups.iter().find(|g| g.rule.id == id);

        assert_eq!(get("brew").unwrap().items.len(), 1);
        assert!(get("brew").unwrap().items[0].path.ends_with("Library/Caches/Homebrew"));
        assert_eq!(get("web").unwrap().items.len(), 1);
        // Homebrew is already claimed; the empty folder is skipped; ~/Library/Caches itself
        // would double-count its claimed children, so it's skipped too.
        let caches = get("caches").unwrap();
        assert_eq!(caches.items.len(), 1);
        assert!(caches.items[0].path.ends_with("com.example"));
        // Outermost node_modules only.
        let nm = get("nm").unwrap();
        assert_eq!(nm.item_count, 2);
        assert!(nm.items.iter().all(|c| c.path.matches("node_modules").count() == 1));
        assert!(get("missing").is_none());
    }
}

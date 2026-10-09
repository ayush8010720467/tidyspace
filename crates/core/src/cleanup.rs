//! Suggestions, moving items to the Trash, and undoing it.
//!
//! Nothing here deletes. Items go to the user's Trash through the OS, every move is
//! logged, and a cleanup can be put back with [`Index::undo_cleanup`].

use crate::category::Category;
use crate::index::{now, path_string, Candidate, CandidateGroup, Index};
use crate::platform::PlatformApi;
use crate::rules::{Risk, Rule};
use crate::safety::check_removable;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const DAY: i64 = 86_400;
const MAX_ITEMS: usize = 100;

#[derive(Debug, Clone, Copy)]
pub struct SuggestOptions {
    /// Large files and old downloads count as stale after this many days unused.
    pub stale_days: i64,
    /// Apps count as unused after this many days.
    pub unused_app_days: i64,
    pub large_file_min: u64,
    pub now: i64,
}

impl Default for SuggestOptions {
    fn default() -> Self {
        SuggestOptions { stale_days: 180, unused_app_days: 90, large_file_min: 100_000_000, now: now() }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub path: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failed {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupReport {
    /// Id to undo with; `None` if nothing was moved.
    pub cleanup_id: Option<i64>,
    pub bytes: u64,
    pub moved: Vec<Moved>,
    pub failed: Vec<Failed>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupEntry {
    pub id: i64,
    pub created_at: i64,
    pub undone_at: Option<i64>,
    pub bytes: u64,
    pub items: u64,
    /// Items still in the Trash (not yet restored).
    pub in_trash: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoReport {
    pub restored: Vec<Moved>,
    pub failed: Vec<Failed>,
}

/// Where a path lives in the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Located {
    Dir(i64),
    /// File id and its dir id.
    File(i64, i64),
}

const INSTALLER_EXTS: &[&str] = &["dmg", "pkg", "mpkg", "zip", "xip", "iso", "exe", "msi"];

impl Index {
    /// Everything worth considering removing: known caches and leftovers, then large
    /// files, downloads and apps that haven't been used in a while. Items the safety
    /// check would refuse are left out.
    pub fn suggestions(
        &self,
        rules: &[Rule],
        home: &Path,
        platform: &dyn PlatformApi,
        opts: SuggestOptions,
    ) -> rusqlite::Result<Vec<CandidateGroup>> {
        let parents = self.parent_map()?;
        let (rule_groups, claimed) = self.rule_groups(rules, home, &parents)?;
        let under_claimed = |dir: i64| {
            std::iter::successors(Some(dir), |d| parents.get(*d as usize).copied().flatten()).any(|d| claimed.contains(&d))
        };
        let ok = |path: &str| check_removable(Path::new(path), home, platform).is_ok();

        let mut groups: Vec<CandidateGroup> = Vec::new();
        for mut g in rule_groups {
            if !g.rule.manual {
                g.items.retain(|c| ok(&c.path));
                g.bytes = g.items.iter().map(|c| c.bytes).sum();
                g.item_count = g.items.len();
            }
            groups.push(g);
        }

        let stale_cutoff = opts.now - opts.stale_days * DAY;
        let ago = |when: i64| describe_age(opts.now - when);

        // Files in Downloads: installers after a week, anything else once stale.
        // Files already inside a rule's folder are counted there.
        let keep = |(c, dir): (Candidate, i64)| (!under_claimed(dir) && ok(&c.path)).then_some(c);

        // Files in Downloads: installers after a week, anything else once stale.
        let downloads = self.stale_files(&[Category::Downloads], 0, opts.now - 7 * DAY)?;
        let (installers, others): (Vec<_>, Vec<_>) = downloads.into_iter().partition(|(c, _)| {
            Path::new(&c.path).extension().and_then(|e| e.to_str()).is_some_and(|e| INSTALLER_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        });
        groups.push(group(
            Rule::synthetic("old-installers", "Installers & archives in Downloads", "Disk images, installers and archives downloaded more than a week ago. Usually installed or extracted already.", Risk::Review),
            installers.into_iter().filter_map(keep).collect(),
        ));
        groups.push(group(
            Rule::synthetic("old-downloads", "Old downloads", &format!("Files in Downloads you haven't opened in {}.", ago(stale_cutoff)), Risk::Review),
            others.into_iter().filter(|(c, _)| c.last_used < stale_cutoff).filter_map(keep).collect(),
        ));

        // Large files elsewhere that nobody's opened.
        let large = self.stale_files(&[Category::Documents, Category::Media, Category::Other], opts.large_file_min, stale_cutoff)?;
        groups.push(group(
            Rule::synthetic("stale-large-files", "Large files you haven't opened", &format!("Files over {} MB not opened in {}. Check before removing; they may be your only copy.", opts.large_file_min / 1_000_000, ago(stale_cutoff)), Risk::Careful),
            large.into_iter().filter_map(keep).collect(),
        ));

        // Apps not launched recently.
        let app_cutoff = opts.now - opts.unused_app_days * DAY;
        let mut apps = Vec::new();
        for root in [PathBuf::from("/Applications"), home.join("Applications")] {
            let Some(Located::Dir(root_id)) = self.locate(&root)? else { continue };
            let mut stmt = self.conn.prepare(
                "SELECT id, name, total_bytes, total_files, last_used FROM dirs
                 WHERE parent = ?1 AND name LIKE '%.app' AND last_used < ?2 AND total_bytes > 0",
            )?;
            let rows = stmt.query_map(params![root_id, app_cutoff], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            for row in rows {
                let (id, name, bytes, files, last_used) = row?;
                let path = root.join(&name).to_string_lossy().into_owned();
                if ok(&path) && platform.bundle_identifier(Path::new(&path)).as_deref() != Some("si.tidyspace.app") {
                    apps.push(Candidate { id, is_dir: true, path, bytes, files, last_used });
                }
            }
        }
        groups.push(group(
            Rule::synthetic("unused-apps", "Apps you haven't used", &format!("Not opened in {}. You can reinstall them later.", ago(app_cutoff)), Risk::Review),
            apps,
        ));

        // Not worth anyone's attention below a megabyte (the Trash is always shown).
        groups.retain(|g| g.item_count > 0 && (g.bytes >= 1_000_000 || g.rule.manual));
        groups.sort_by_key(|g| std::cmp::Reverse(g.bytes));
        Ok(groups)
    }

    /// Recorded files in `categories`, at least `min_bytes`, last used before `cutoff`,
    /// with their dir id.
    fn stale_files(&self, categories: &[Category], min_bytes: u64, cutoff: i64) -> rusqlite::Result<Vec<(Candidate, i64)>> {
        let cats = categories.iter().map(|c| (*c as u8).to_string()).collect::<Vec<_>>().join(",");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT f.id, f.dir, f.name, f.bytes, MAX(f.atime, f.mtime, COALESCE(f.opened_at, 0)) AS used
             FROM files f JOIN dirs d ON d.id = f.dir
             WHERE d.category IN ({cats}) AND f.bytes >= ?1 AND used < ?2
             ORDER BY f.bytes DESC"
        ))?;
        let rows: Vec<(i64, i64, String, u64, i64)> = stmt
            .query_map(params![min_bytes, cutoff], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        rows.into_iter()
            .map(|(id, dir, name, bytes, last_used)| {
                let path = Path::new(&path_string(&self.path(dir)?)).join(name).to_string_lossy().into_owned();
                Ok((Candidate { id, is_dir: false, path, bytes, files: 1, last_used }, dir))
            })
            .collect()
    }

    /// Finds `path` in the index: a scanned folder, or a recorded (large) file.
    pub fn locate(&self, path: &Path) -> rusqlite::Result<Option<Located>> {
        let mut roots = self.conn.prepare("SELECT id, name FROM dirs WHERE parent IS NULL")?;
        let roots: Vec<(i64, String)> = roots.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        let Some((mut id, rest)) = roots.iter().find_map(|(id, name)| Some((*id, path.strip_prefix(name).ok()?))) else {
            return Ok(None);
        };
        let comps: Vec<&str> = match rest.iter().map(|c| c.to_str()).collect::<Option<_>>() {
            Some(c) => c,
            None => return Ok(None),
        };
        let Some((last, dirs)) = comps.split_last() else { return Ok(Some(Located::Dir(id))) };
        let mut child = self.conn.prepare("SELECT id FROM dirs WHERE parent = ?1 AND name = ?2")?;
        for name in dirs {
            match child.query_row(params![id, name], |r| r.get(0)).optional()? {
                Some(c) => id = c,
                None => return Ok(None),
            }
        }
        if let Some(d) = child.query_row(params![id, last], |r| r.get(0)).optional()? {
            return Ok(Some(Located::Dir(d)));
        }
        let file = self
            .conn
            .query_row("SELECT id FROM files WHERE dir = ?1 AND name = ?2", params![id, last], |r| r.get(0))
            .optional()?;
        Ok(file.map(|f| Located::File(f, id)))
    }

    /// Size of a located item, in allocated bytes.
    fn located_bytes(&self, item: Located) -> rusqlite::Result<u64> {
        match item {
            Located::Dir(id) => self.conn.query_row("SELECT total_bytes FROM dirs WHERE id = ?1", [id], |r| r.get(0)),
            Located::File(id, _) => self.conn.query_row("SELECT bytes FROM files WHERE id = ?1", [id], |r| r.get(0)),
        }
    }

    /// Removes an item from the index after it was moved away, keeping every total
    /// (folders, categories, the scan) consistent without a rescan.
    fn forget(&mut self, item: Located) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        let scan_id: Option<i64> = tx.query_row("SELECT MAX(id) FROM scans", [], |r| r.get(0))?;
        // (category, bytes, files) removed, and the dir whose ancestors lose them.
        let (removed, top): (Vec<(u8, u64, u64)>, i64) = match item {
            Located::Dir(id) => {
                tx.execute_batch(&format!(
                    "CREATE TEMP TABLE IF NOT EXISTS forget_ids (id INTEGER PRIMARY KEY);
                     DELETE FROM forget_ids;
                     WITH RECURSIVE sub(id) AS (SELECT {id} UNION ALL SELECT d.id FROM dirs d JOIN sub ON d.parent = sub.id)
                     INSERT INTO forget_ids SELECT id FROM sub;"
                ))?;
                let removed = tx
                    .prepare("SELECT category, SUM(own_bytes), SUM(own_files) FROM dirs WHERE id IN forget_ids GROUP BY category")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                let parent: Option<i64> = tx.query_row("SELECT parent FROM dirs WHERE id = ?1", [id], |r| r.get(0))?;
                tx.execute_batch(
                    "DELETE FROM files WHERE dir IN forget_ids; DELETE FROM dirs WHERE id IN forget_ids; DELETE FROM forget_ids;",
                )?;
                (removed, parent.unwrap_or(-1))
            }
            Located::File(id, dir) => {
                let (bytes, category): (u64, u8) = tx.query_row(
                    "SELECT f.bytes, d.category FROM files f JOIN dirs d ON d.id = f.dir WHERE f.id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                tx.execute("DELETE FROM files WHERE id = ?1", [id])?;
                tx.execute(
                    "UPDATE dirs SET own_bytes = MAX(own_bytes - ?2, 0), own_files = MAX(own_files - 1, 0) WHERE id = ?1",
                    params![dir, bytes],
                )?;
                (vec![(category, bytes, 1)], dir)
            }
        };
        let bytes: u64 = removed.iter().map(|r| r.1).sum();
        let files: u64 = removed.iter().map(|r| r.2).sum();
        tx.execute(
            "WITH RECURSIVE up(id) AS (SELECT ?1 UNION ALL SELECT d.parent FROM dirs d JOIN up ON d.id = up.id WHERE d.parent IS NOT NULL)
             UPDATE dirs SET total_bytes = MAX(total_bytes - ?2, 0), total_files = MAX(total_files - ?3, 0)
             WHERE id IN up",
            params![top, bytes, files],
        )?;
        if let Some(scan_id) = scan_id {
            for (category, b, f) in &removed {
                tx.execute(
                    "UPDATE scan_categories SET bytes = MAX(bytes - ?3, 0), files = MAX(files - ?4, 0)
                     WHERE scan_id = ?1 AND category = ?2",
                    params![scan_id, category, b, f],
                )?;
            }
            tx.execute(
                "UPDATE scans SET total_bytes = MAX(total_bytes - ?2, 0), files = MAX(files - ?3, 0) WHERE id = ?1",
                params![scan_id, bytes, files],
            )?;
        }
        tx.commit()
    }

    /// Moves each path to the Trash after the safety check, logs it for undo, and
    /// updates the index. Paths must be in the index: the UI can only remove what a
    /// scan found, never an arbitrary path.
    pub fn move_to_trash(&mut self, paths: &[String], home: &Path, platform: &dyn PlatformApi) -> rusqlite::Result<CleanupReport> {
        // If a folder and something inside it are both selected, the folder covers it.
        let set: HashSet<&Path> = paths.iter().map(Path::new).collect();
        let mut report = CleanupReport { cleanup_id: None, bytes: 0, moved: Vec::new(), failed: Vec::new() };
        let mut done: Vec<(String, String, u64)> = Vec::new();

        for p in paths {
            let path = Path::new(p);
            if path.ancestors().skip(1).any(|a| set.contains(a)) {
                continue;
            }
            let fail = |reason: String| Failed { path: p.clone(), reason };
            if let Err(reason) = check_removable(path, home, platform) {
                report.failed.push(fail(reason));
                continue;
            }
            let Some(item) = self.locate(path)? else {
                report.failed.push(fail("Not found in the last scan; rescan and try again".into()));
                continue;
            };
            let bytes = self.located_bytes(item)?;
            match platform.move_to_trash(path) {
                Ok(trashed) => {
                    self.forget(item)?;
                    report.bytes += bytes;
                    report.moved.push(Moved { path: p.clone(), bytes });
                    done.push((p.clone(), trashed.to_string_lossy().into_owned(), bytes));
                }
                Err(reason) => report.failed.push(fail(reason)),
            }
        }

        if !done.is_empty() {
            let tx = self.conn.transaction()?;
            tx.execute("INSERT INTO cleanups (created_at) VALUES (?1)", [now()])?;
            let id = tx.last_insert_rowid();
            {
                let mut ins = tx.prepare(
                    "INSERT INTO cleanup_items (cleanup_id, original_path, trashed_path, bytes) VALUES (?1, ?2, ?3, ?4)",
                )?;
                for (orig, trashed, bytes) in &done {
                    ins.execute(params![id, orig, trashed, bytes])?;
                }
            }
            tx.commit()?;
            report.cleanup_id = Some(id);
        }
        Ok(report)
    }

    pub fn cleanup_history(&self, limit: usize) -> rusqlite::Result<Vec<CleanupEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.created_at, c.undone_at, COALESCE(SUM(i.bytes), 0), COUNT(i.rowid),
                    COALESCE(SUM(i.restored = 0), 0)
             FROM cleanups c LEFT JOIN cleanup_items i ON i.cleanup_id = c.id
             GROUP BY c.id ORDER BY c.id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok(CleanupEntry {
                id: r.get(0)?,
                created_at: r.get(1)?,
                undone_at: r.get(2)?,
                bytes: r.get(3)?,
                items: r.get(4)?,
                in_trash: r.get(5)?,
            })
        })?;
        rows.collect()
    }

    /// Puts a cleanup's items back where they were. Items no longer in the Trash, or
    /// whose original location is taken again, are reported rather than overwritten.
    /// The index isn't updated: a rescan picks the restored items up.
    pub fn undo_cleanup(&mut self, cleanup_id: i64) -> rusqlite::Result<UndoReport> {
        let items: Vec<(i64, String, String, u64)> = self
            .conn
            .prepare("SELECT rowid, original_path, trashed_path, bytes FROM cleanup_items WHERE cleanup_id = ?1 AND restored = 0")?
            .query_map([cleanup_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;

        let mut report = UndoReport { restored: Vec::new(), failed: Vec::new() };
        for (rowid, original, trashed, bytes) in items {
            let (from, to) = (Path::new(&trashed), Path::new(&original));
            let result = if std::fs::symlink_metadata(to).is_ok() {
                Err("Something else is at the original location now".to_string())
            } else if std::fs::symlink_metadata(from).is_err() {
                Err("No longer in the Trash".to_string())
            } else {
                to.parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|_| std::fs::rename(from, to))
                    .map_err(|e| e.to_string())
            };
            match result {
                Ok(()) => {
                    self.conn.execute("UPDATE cleanup_items SET restored = 1 WHERE rowid = ?1", [rowid])?;
                    report.restored.push(Moved { path: original, bytes });
                }
                Err(reason) => report.failed.push(Failed { path: original, reason }),
            }
        }
        if report.failed.is_empty() {
            self.conn.execute("UPDATE cleanups SET undone_at = ?2 WHERE id = ?1", params![cleanup_id, now()])?;
        }
        Ok(report)
    }
}

fn group(rule: Rule, mut items: Vec<Candidate>) -> CandidateGroup {
    items.sort_by_key(|c| std::cmp::Reverse(c.bytes));
    let bytes = items.iter().map(|c| c.bytes).sum();
    let item_count = items.len();
    items.truncate(MAX_ITEMS);
    CandidateGroup { rule, bytes, items, item_count }
}

/// "6 months", "1 year", "30 days".
fn describe_age(secs: i64) -> String {
    let days = secs / DAY;
    match days {
        d if d >= 365 && d % 365 < 30 => plural(d / 365, "year"),
        d if d >= 60 => plural(d / 30, "month"),
        d => plural(d, "day"),
    }
}

fn plural(n: i64, unit: &str) -> String {
    if n == 1 { format!("1 {unit}") } else { format!("{n} {unit}s") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::category::Classifier;
    use crate::index::NodeKind;
    use crate::scanner::{Progress, ScanOptions};
    use crate::test_util::{set_times, write, TempDir};
    use std::sync::atomic::AtomicBool;

    const NOW: i64 = 1_800_000_000;
    const OLD: i64 = NOW - 400 * DAY;

    /// Trashes into a folder of its own instead of the real Trash.
    struct FakePlatform {
        trash: PathBuf,
    }
    impl PlatformApi for FakePlatform {
        fn volume_info(&self, _: &Path) -> crate::Result<crate::VolumeInfo> {
            Err(crate::Error::Unsupported)
        }
        fn move_to_trash(&self, path: &Path) -> Result<PathBuf, String> {
            let dest = self.trash.join(format!("{}-{}", path.file_name().unwrap().to_string_lossy(), now_nanos()));
            std::fs::rename(path, &dest).map_err(|e| e.to_string())?;
            Ok(dest)
        }
    }
    fn now_nanos() -> u128 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    }

    struct Fixture {
        _dir: TempDir,
        home: PathBuf,
        platform: FakePlatform,
        idx: Index,
    }

    fn fixture() -> Fixture {
        let dir = TempDir::new();
        let home = dir.0.join("home");
        let trash = dir.0.join("trash");
        std::fs::create_dir_all(&trash).unwrap();
        let k = 1_100_000;
        for (rel, used) in [
            ("Downloads/setup.dmg", NOW - 30 * DAY),
            ("Downloads/report.pdf", OLD),
            ("Downloads/new.pdf", NOW - DAY),
            ("Documents/huge.mov", OLD),
            ("Documents/fresh.mov", NOW - DAY),
            ("Applications/Old.app/Contents/MacOS/Old", OLD),
            ("Applications/New.app/Contents/MacOS/New", NOW - DAY),
            ("Library/Caches/com.x/blob", NOW - DAY),
            ("Projects/site/package.json", NOW - DAY),
            ("Projects/site/node_modules/react/index.js", NOW - DAY),
            (".nvm/versions/node/v20/lib/node_modules/npm/index.js", NOW - DAY),
            ("Downloads/Code.app/Contents/Frameworks/Big.framework/Big", OLD),
        ] {
            let p = home.join(rel);
            write(&p, k);
            set_times(&p, used, used);
        }
        let mut idx = Index::open_in_memory().unwrap();
        let opts = ScanOptions { roots: vec![home.clone()], file_record_min: 100_000 };
        idx.scan(&opts, &Classifier::new(&home), None, &Progress::default(), &AtomicBool::new(false)).unwrap().unwrap();
        Fixture { _dir: dir, home, platform: FakePlatform { trash }, idx }
    }

    fn suggestions(f: &Fixture) -> Vec<CandidateGroup> {
        let opts = SuggestOptions { large_file_min: 100_000, now: NOW, ..Default::default() };
        f.idx.suggestions(&crate::rules::builtin(), &f.home, &f.platform, opts).unwrap()
    }

    fn names(g: &CandidateGroup) -> Vec<String> {
        g.items.iter().map(|c| Path::new(&c.path).file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn suggestions_cover_each_kind_once() {
        let f = fixture();
        let groups = suggestions(&f);
        let get = |id: &str| groups.iter().find(|g| g.rule.id == id).unwrap_or_else(|| panic!("no {id} group"));

        assert_eq!(names(get("user-caches")), ["com.x"]);
        assert_eq!(names(get("old-installers")), ["setup.dmg"]);
        assert_eq!(names(get("old-downloads")), ["report.pdf"], "recent and installer files excluded");
        assert_eq!(names(get("stale-large-files")), ["huge.mov"]);
        assert_eq!(names(get("unused-apps")), ["Old.app"]);
        // Only project dependencies; the global install under ~/.nvm is left alone.
        let nm: Vec<_> = get("node-modules").items.iter().map(|c| c.path.clone()).collect();
        assert_eq!(nm.len(), 1);
        assert!(nm[0].ends_with("Projects/site/node_modules"), "{nm:?}");
        // Files inside an app bundle in Downloads are never suggested piecemeal.
        assert!(groups.iter().flat_map(|g| &g.items).all(|c| !c.path.contains(".app/")));
        assert!(get("unused-apps").items[0].is_dir);
        assert!(!get("stale-large-files").items[0].is_dir);
    }

    #[test]
    fn trash_updates_index_and_undo_restores() {
        let mut f = fixture();
        let before = f.idx.latest_summary().unwrap().unwrap();
        let report_pdf = f.home.join("Downloads/report.pdf");
        let cache = f.home.join("Library/Caches/com.x");

        let report = f.idx.move_to_trash(&[s(&report_pdf), s(&cache)], &f.home, &f.platform).unwrap();
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(report.moved.len(), 2);
        assert!(report.bytes >= 400_000);
        assert!(!report_pdf.exists() && !cache.exists());

        // The index reflects the removal without a rescan.
        let after = f.idx.latest_summary().unwrap().unwrap();
        assert_eq!(after.total_bytes, before.total_bytes - report.bytes);
        assert_eq!(after.files, before.files - 2);
        assert_eq!(f.idx.locate(&report_pdf).unwrap(), None);
        assert_eq!(f.idx.locate(&cache).unwrap(), None);
        let top = f.idx.children(None, 10).unwrap();
        assert_eq!(top.children[0].bytes, after.total_bytes, "root total follows");
        let downloads = f.idx.locate(&f.home.join("Downloads")).unwrap().unwrap();
        let Located::Dir(downloads) = downloads else { panic!() };
        let listing = f.idx.children(Some(downloads), 10).unwrap();
        assert!(listing.children.iter().all(|n| n.name != "report.pdf"));
        assert!(!listing.children.iter().any(|n| n.kind == NodeKind::SmallFiles && n.bytes > 0));

        let history = f.idx.cleanup_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!((history[0].items, history[0].in_trash, history[0].bytes), (2, 2, report.bytes));

        let undo = f.idx.undo_cleanup(report.cleanup_id.unwrap()).unwrap();
        assert!(undo.failed.is_empty(), "{:?}", undo.failed);
        assert_eq!(undo.restored.len(), 2);
        assert!(report_pdf.exists() && cache.join("blob").exists());
        let history = f.idx.cleanup_history(10).unwrap();
        assert_eq!(history[0].in_trash, 0);
        assert!(history[0].undone_at.is_some());
    }

    #[test]
    fn refuses_anything_not_scanned_or_protected() {
        let mut f = fixture();
        let late = f.home.join("Downloads/after-scan.txt");
        write(&late, 10);
        let paths = [
            "/etc/hosts".to_string(),
            s(&late),
            s(&f.home.join("Library")),
            s(&f.home.join("Downloads/../Documents/huge.mov")),
            "relative/path".to_string(),
        ];
        let report = f.idx.move_to_trash(&paths, &f.home, &f.platform).unwrap();
        assert!(report.moved.is_empty());
        assert_eq!(report.failed.len(), paths.len());
        assert_eq!(report.cleanup_id, None);
        assert!(late.exists() && f.home.join("Documents/huge.mov").exists());
        assert!(f.idx.cleanup_history(10).unwrap().is_empty());
    }

    #[test]
    fn folder_covers_selected_items_inside_it() {
        let mut f = fixture();
        let cache = f.home.join("Library/Caches/com.x");
        let report = f.idx.move_to_trash(&[s(&cache.join("blob")), s(&cache)], &f.home, &f.platform).unwrap();
        assert_eq!(report.moved.len(), 1);
        assert!(report.failed.is_empty());
    }

    #[test]
    fn undo_never_overwrites() {
        let mut f = fixture();
        let pdf = f.home.join("Downloads/report.pdf");
        let report = f.idx.move_to_trash(&[s(&pdf)], &f.home, &f.platform).unwrap();
        write(&pdf, 5); // a new file took its place
        let undo = f.idx.undo_cleanup(report.cleanup_id.unwrap()).unwrap();
        assert!(undo.restored.is_empty());
        assert_eq!(undo.failed.len(), 1);
        assert_eq!(std::fs::metadata(&pdf).unwrap().len(), 5, "new file untouched");
        let h = f.idx.cleanup_history(10).unwrap();
        assert_eq!((h[0].in_trash, h[0].undone_at), (1, None));
    }
}

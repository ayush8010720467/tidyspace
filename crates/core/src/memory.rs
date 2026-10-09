//! RAM analysis: system memory the way Activity Monitor reports it, and the user's
//! processes grouped by the app they belong to.

use crate::platform::{PlatformApi, ProcessInfo, RunningApp};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
}

/// System-wide memory, in bytes.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMemory {
    pub total: u64,
    /// App memory + wired + compressed: Activity Monitor's "Memory Used".
    pub used: u64,
    pub app: u64,
    pub wired: u64,
    pub compressed: u64,
    /// File cache macOS hands back instantly when apps need it.
    pub cached: u64,
    pub swap_used: u64,
    pub pressure: Pressure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AppKind {
    /// Has a Dock icon and windows.
    App,
    /// Lives in the menu bar.
    MenuBar,
    Background,
    /// macOS's own processes.
    System,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUsage {
    /// Stable identity: the bundle path, or the executable path for bare processes.
    pub key: String,
    pub name: String,
    pub bundle_id: Option<String>,
    pub kind: AppKind,
    /// Real memory footprint, summed over every process of the app.
    pub memory: u64,
    /// CPU since the previous sample, in percent of one core.
    pub cpu: f32,
    pub processes: usize,
    /// Seconds since the epoch.
    pub started: i64,
    /// Last time it was the frontmost app while TidySpace was watching.
    pub last_active: Option<i64>,
    pub is_active: bool,
    /// Why it can't be quit from TidySpace, if it can't.
    pub protected: Option<String>,
    /// Suggested for quitting: uses a lot of memory and hasn't been used lately.
    pub idle_heavy: bool,
    /// (pid, start time) of every process, for a precise quit.
    pub pids: Vec<(i32, i64)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySnapshot {
    pub system: SystemMemory,
    pub apps: Vec<AppUsage>,
    /// When TidySpace started tracking which app is in front.
    pub tracking_since: i64,
}

/// An app counts as idle after this long in the background.
pub const IDLE_SECS: i64 = 30 * 60;
/// …and as heavy above this footprint.
pub const HEAVY_BYTES: u64 = 400 * 1_000_000;

/// Paths of macOS's own executables.
const SYSTEM_PREFIXES: &[&str] = &["/System/", "/usr/libexec/", "/usr/sbin/", "/usr/bin/", "/sbin/", "/bin/", "/Library/Apple/"];

pub fn is_system_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    SYSTEM_PREFIXES.iter().any(|p| s.starts_with(p))
}

/// The outermost `.app` bundle containing `exe` (helpers nest apps inside apps).
pub fn owning_bundle(exe: &Path) -> Option<PathBuf> {
    let mut out = None;
    for a in exe.ancestors() {
        if a.extension().is_some_and(|e| e == "app") {
            out = Some(a.to_path_buf());
        }
    }
    out
}

/// Tracks CPU between samples and builds snapshots.
pub struct MemorySampler {
    prev_cpu: HashMap<(i32, i64), u64>,
    prev_at: Option<std::time::Instant>,
    pub tracking_since: i64,
    /// Group key → last time it was frontmost.
    pub last_active: HashMap<String, i64>,
}

impl Default for MemorySampler {
    fn default() -> Self {
        MemorySampler { prev_cpu: HashMap::new(), prev_at: None, tracking_since: crate::index::now(), last_active: HashMap::new() }
    }
}

impl MemorySampler {
    /// Records which app is in front right now. Call every few seconds.
    pub fn note_frontmost(&mut self, platform: &dyn PlatformApi, now: i64) {
        if let Some(pid) = platform.frontmost_pid() {
            if let Some(p) = platform.process_info(pid) {
                self.last_active.insert(group_key(&p), now);
            }
        }
    }

    pub fn sample(&mut self, platform: &dyn PlatformApi, own_pid: i32, now: i64) -> Option<MemorySnapshot> {
        let system = platform.system_memory()?;
        let uid = platform.current_uid();
        let procs: Vec<ProcessInfo> = platform.list_processes().into_iter().filter(|p| p.uid == uid).collect();

        let elapsed_ns = self.prev_at.map(|t| t.elapsed().as_nanos() as f64);
        self.prev_at = Some(std::time::Instant::now());
        let mut cpu_now = HashMap::with_capacity(procs.len());
        let mut groups: HashMap<String, Vec<(ProcessInfo, f32)>> = HashMap::new();
        for p in procs {
            let id = (p.pid, p.started);
            let cpu = match (elapsed_ns, self.prev_cpu.get(&id)) {
                (Some(ns), Some(prev)) if ns > 0.0 => (p.cpu_ns.saturating_sub(*prev) as f64 / ns * 100.0) as f32,
                _ => 0.0,
            };
            cpu_now.insert(id, p.cpu_ns);
            groups.entry(group_key(&p)).or_default().push((p, cpu));
        }
        self.prev_cpu = cpu_now;
        merge_into_launching_app(&mut groups, platform);

        let own_key = platform.process_info(own_pid).map(|p| group_key(&p));
        let frontmost = platform.frontmost_pid();
        let mut apps: Vec<AppUsage> = groups
            .into_iter()
            .map(|(key, members)| {
                let usage = build_usage(&key, &members, platform, frontmost, own_key.as_deref() == Some(key.as_str()));
                let last_active = if usage.is_active { Some(now) } else { self.last_active.get(&key).copied() };
                let quiet_since = last_active.unwrap_or(self.tracking_since.max(usage.started));
                let idle_heavy = usage.protected.is_none()
                    && usage.memory >= HEAVY_BYTES
                    && !usage.is_active
                    && now - quiet_since >= IDLE_SECS;
                AppUsage { last_active, idle_heavy, ..usage }
            })
            .collect();
        apps.sort_by_key(|a| std::cmp::Reverse(a.memory));

        Some(MemorySnapshot {
            system,
            apps,
            tracking_since: self.tracking_since,
        })
    }
}

/// Folds a helper app into the app that launched it (Chrome's helpers into Chrome, whose
/// main process may run from a temporary copy at another path). Only app bundles
/// without a Dock app of their own, launched by a Dock app, are folded: command-line
/// tools stay separate even when a terminal launched them.
fn merge_into_launching_app(groups: &mut HashMap<String, Vec<(ProcessInfo, f32)>>, platform: &dyn PlatformApi) {
    let is_dock_app = |pid: i32| platform.running_app(pid).is_some_and(|a| a.policy == 0);
    let owner: HashMap<i32, String> =
        groups.iter().flat_map(|(k, ps)| ps.iter().map(move |(p, _)| (p.pid, k.clone()))).collect();
    let mut moves: Vec<(String, String)> = Vec::new();
    for (key, members) in groups.iter() {
        let is_bundle = Path::new(key).extension().is_some_and(|e| e == "app" || e == "bundle");
        if !is_bundle || members.iter().any(|(p, _)| is_dock_app(p.pid)) {
            continue;
        }
        let pids: Vec<i32> = members.iter().map(|(p, _)| p.pid).collect();
        let parent = members.iter().map(|(p, _)| p.ppid).find(|pp| !pids.contains(pp));
        if let Some(target) = parent.filter(|pp| is_dock_app(*pp)).and_then(|pp| owner.get(&pp)) {
            if target != key && target != "system:macOS" {
                moves.push((key.clone(), target.clone()));
            }
        }
    }
    for (from, to) in moves {
        if let Some(members) = groups.remove(&from) {
            groups.entry(to).or_default().extend(members);
        }
    }
}

fn group_key(p: &ProcessInfo) -> String {
    let path = owning_bundle(&p.path).unwrap_or_else(|| p.path.clone());
    if is_system_path(&path) {
        // All of macOS's own helpers form one row.
        "system:macOS".into()
    } else {
        path.to_string_lossy().into_owned()
    }
}

fn build_usage(
    key: &str,
    members: &[(ProcessInfo, f32)],
    platform: &dyn PlatformApi,
    frontmost: Option<i32>,
    is_self: bool,
) -> AppUsage {
    let pids: Vec<i32> = members.iter().map(|(p, _)| p.pid).collect();
    // The app's main process: the one whose parent isn't part of the same app.
    let main = members
        .iter()
        .filter(|(p, _)| !pids.contains(&p.ppid))
        .min_by_key(|(p, _)| p.started)
        .map(|(p, _)| p)
        .unwrap_or(&members[0].0);
    // Prefer the main process's identity over a helper's.
    let app: Option<RunningApp> =
        platform.running_app(main.pid).or_else(|| members.iter().find_map(|(p, _)| platform.running_app(p.pid)));
    let system = key == "system:macOS";
    let kind = if system {
        AppKind::System
    } else {
        match app.as_ref().map(|a| a.policy) {
            Some(0) => AppKind::App,
            Some(1) => AppKind::MenuBar,
            _ => AppKind::Background,
        }
    };
    let name = if system {
        "macOS system processes".into()
    } else {
        // A GUI app's own name, else the bundle it lives in, else what it was started as.
        let bundle = Path::new(key).extension().is_some_and(|e| e == "app" || e == "bundle");
        let stem = || Path::new(key).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        app.as_ref().and_then(|a| a.name.clone()).unwrap_or_else(|| {
            if bundle { stem() } else { platform.process_name(main.pid).unwrap_or_else(stem) }
        })
    };
    let protected = if system {
        Some("Part of macOS".into())
    } else if is_self {
        Some("This is TidySpace".into())
    } else {
        None
    };
    AppUsage {
        key: key.into(),
        name,
        bundle_id: app.as_ref().and_then(|a| a.bundle_id.clone()),
        kind,
        memory: members.iter().map(|(p, _)| p.footprint).sum(),
        cpu: members.iter().map(|(_, c)| c).sum(),
        processes: members.len(),
        started: main.started,
        last_active: None,
        is_active: frontmost.is_some_and(|f| pids.contains(&f)),
        protected,
        idle_heavy: false,
        pids: members.iter().map(|(p, _)| (p.pid, p.started)).collect(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuitResult {
    /// Processes asked to quit.
    pub signalled: usize,
    pub refused: Vec<String>,
}

/// Asks an app (or bare process group) to quit. Every pid is re-checked first: still
/// alive, same start time (pids get reused), owned by this user, not part of macOS.
pub fn quit(platform: &dyn PlatformApi, own_pid: i32, pids: &[(i32, i64)], force: bool) -> QuitResult {
    let uid = platform.current_uid();
    let mut result = QuitResult { signalled: 0, refused: Vec::new() };
    let valid: Vec<ProcessInfo> = pids
        .iter()
        .filter_map(|(pid, started)| {
            let p = platform.process_info(*pid)?;
            let reason = if p.started != *started {
                Some("It already quit")
            } else if p.uid != uid {
                Some("Belongs to another user")
            } else if is_system_path(&p.path) {
                Some("Part of macOS")
            } else if *pid == own_pid || *pid <= 1 {
                Some("Can't quit TidySpace from itself")
            } else {
                None
            };
            match reason {
                Some(r) => {
                    result.refused.push(format!("{}: {r}", p.path.file_name().unwrap_or_default().to_string_lossy()));
                    None
                }
                None => Some(p),
            }
        })
        .collect();

    // A GUI app quits through AppKit (it can ask to save documents); its helpers follow.
    if let Some(app_pid) = valid.iter().find(|p| platform.running_app(p.pid).is_some()).map(|p| p.pid) {
        if platform.terminate_app(app_pid, force) {
            result.signalled += 1;
        }
        if !force {
            return result;
        }
    }
    for p in &valid {
        if platform.signal(p.pid, force) {
            result.signalled += 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A scripted process table that records what it was asked to do.
    #[derive(Default)]
    struct Fake {
        procs: Vec<ProcessInfo>,
        gui: Vec<(i32, isize, &'static str)>,
        front: Option<i32>,
        calls: Mutex<Vec<String>>,
    }
    impl PlatformApi for Fake {
        fn volume_info(&self, _: &Path) -> crate::Result<crate::VolumeInfo> {
            Err(crate::Error::Unsupported)
        }
        fn system_memory(&self) -> Option<SystemMemory> {
            Some(SystemMemory { total: 16 << 30, used: 8 << 30, app: 6 << 30, wired: 1 << 30, compressed: 1 << 30, cached: 2 << 30, swap_used: 0, pressure: Pressure::Normal })
        }
        fn current_uid(&self) -> u32 {
            501
        }
        fn list_processes(&self) -> Vec<ProcessInfo> {
            self.procs.clone()
        }
        fn process_info(&self, pid: i32) -> Option<ProcessInfo> {
            self.procs.iter().find(|p| p.pid == pid).cloned()
        }
        fn running_app(&self, pid: i32) -> Option<RunningApp> {
            self.gui.iter().find(|g| g.0 == pid).map(|g| RunningApp { name: Some(g.2.into()), bundle_id: None, policy: g.1 })
        }
        fn frontmost_pid(&self) -> Option<i32> {
            self.front
        }
        fn terminate_app(&self, pid: i32, force: bool) -> bool {
            self.calls.lock().unwrap().push(format!("terminate {pid} {force}"));
            true
        }
        fn signal(&self, pid: i32, force: bool) -> bool {
            self.calls.lock().unwrap().push(format!("signal {pid} {force}"));
            true
        }
    }

    fn proc(pid: i32, ppid: i32, uid: u32, path: &str, mb: u64) -> ProcessInfo {
        ProcessInfo { pid, ppid, uid, path: path.into(), footprint: mb * 1_000_000, cpu_ns: 0, started: 1000 + pid as i64 }
    }

    fn fake() -> Fake {
        Fake {
            procs: vec![
                proc(100, 1, 501, "/Applications/Slack.app/Contents/MacOS/Slack", 300),
                proc(101, 100, 501, "/Applications/Slack.app/Contents/Frameworks/Slack Helper.app/Contents/MacOS/Slack Helper", 400),
                proc(200, 1, 501, "/private/var/folders/x/clone/Google Chrome.app.bundle/Contents/MacOS/Google Chrome", 100),
                proc(201, 200, 501, "/Applications/Google Chrome.app/Contents/Frameworks/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper", 900),
                proc(300, 1, 501, "/Applications/iTerm.app/Contents/MacOS/iTerm2", 50),
                proc(301, 300, 501, "/Users/me/.nvm/versions/node/v22/bin/node", 700),
                proc(400, 1, 501, "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder", 80),
                proc(500, 1, 0, "/usr/sbin/someroot", 10),
                proc(600, 1, 501, "/Applications/TidySpace.app/Contents/MacOS/tidyspace", 30),
            ],
            gui: vec![(100, 0, "Slack"), (101, 1, "Slack Helper"), (200, 0, "Google Chrome"), (201, 1, "Google Chrome Helper"), (300, 0, "iTerm2"), (600, 0, "TidySpace")],
            front: Some(300),
            ..Default::default()
        }
    }

    #[test]
    fn groups_apps_helpers_and_system() {
        let f = fake();
        let mut s = MemorySampler { tracking_since: 0, ..Default::default() };
        let snap = s.sample(&f, 600, 10_000).unwrap();
        let get = |name: &str| snap.apps.iter().find(|a| a.name == name).unwrap_or_else(|| panic!("{name}"));

        assert_eq!(get("Slack").processes, 2);
        assert_eq!(get("Slack").memory, 700_000_000);
        let chrome = get("Google Chrome");
        assert_eq!(chrome.processes, 2, "helpers fold into Chrome even though it runs from a clone");
        assert_eq!(chrome.kind, AppKind::App);
        assert_eq!(get("iTerm2").processes, 1, "a terminal's tools stay separate");
        assert_eq!(get("macOS system processes").protected.as_deref(), Some("Part of macOS"));
        assert_eq!(get("TidySpace").protected.as_deref(), Some("This is TidySpace"));
        assert!(snap.apps.iter().all(|a| !a.key.contains("someroot")), "other users' processes aren't listed");

        // Heavy and not in front for 30+ minutes: suggested. In front: not.
        assert!(chrome.idle_heavy && get("Slack").idle_heavy);
        assert!(!get("iTerm2").idle_heavy);
        assert!(get("iTerm2").is_active);
    }

    #[test]
    fn recently_used_apps_are_not_idle() {
        let f = fake();
        let mut s = MemorySampler { tracking_since: 0, ..Default::default() };
        s.last_active.insert("/Applications/Slack.app".into(), 10_000 - 60);
        let snap = s.sample(&f, 600, 10_000).unwrap();
        assert!(!snap.apps.iter().find(|a| a.name == "Slack").unwrap().idle_heavy);
    }

    #[test]
    fn quit_checks_every_pid() {
        let f = fake();
        // A stale start time means the pid was reused by another process.
        let r = quit(&f, 600, &[(100, 999), (400, 1400), (500, 1500), (600, 1600)], false);
        assert_eq!(r.signalled, 0);
        assert_eq!(r.refused.len(), 4, "{:?}", r.refused);
        assert!(f.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn quit_uses_appkit_for_apps_and_signals_for_tools() {
        let f = fake();
        let r = quit(&f, 600, &[(100, 1100), (101, 1101)], false);
        assert_eq!(r.signalled, 1);
        assert_eq!(*f.calls.lock().unwrap(), ["terminate 100 false"], "helpers follow their app");

        let f = fake();
        quit(&f, 600, &[(301, 1301)], false);
        assert_eq!(*f.calls.lock().unwrap(), ["signal 301 false"]);

        let f = fake();
        quit(&f, 600, &[(100, 1100), (101, 1101)], true);
        assert_eq!(*f.calls.lock().unwrap(), ["terminate 100 true", "signal 100 true", "signal 101 true"]);
    }

    #[test]
    fn helpers_belong_to_their_outer_app() {
        let p = Path::new("/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)");
        assert_eq!(owning_bundle(p).unwrap(), Path::new("/Applications/Google Chrome.app"));
        assert_eq!(owning_bundle(Path::new("/usr/local/bin/node")), None);
    }

    #[test]
    fn system_paths() {
        assert!(is_system_path(Path::new("/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder")));
        assert!(is_system_path(Path::new("/usr/libexec/trustd")));
        assert!(!is_system_path(Path::new("/usr/local/bin/node")));
        assert!(!is_system_path(Path::new("/Applications/Slack.app/Contents/MacOS/Slack")));
    }
}

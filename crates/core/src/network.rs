//! Network traffic: live interface rates, per-app usage over time, and connections.
//!
//! Per-app numbers come from `nettop`, which reports cumulative bytes per process.
//! Samplers turn those into deltas; the background one stores them in hourly buckets.

use crate::index::Index;
use crate::memory::{is_system_path, owning_bundle};
use crate::platform::PlatformApi;
use rusqlite::params;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

pub(crate) const TRAFFIC_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS traffic (
    hour INTEGER NOT NULL,
    app_key TEXT NOT NULL,
    app_name TEXT NOT NULL,
    system INTEGER NOT NULL,
    bytes_in INTEGER NOT NULL,
    bytes_out INTEGER NOT NULL,
    PRIMARY KEY (hour, app_key)
) WITHOUT ROWID;
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceCounters {
    pub name: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub up: bool,
}

/// What kind of link an interface is, from its BSD name.
pub fn interface_kind(name: &str) -> Option<&'static str> {
    match name {
        n if n.starts_with("lo") => None,
        n if n.starts_with("utun") || n.starts_with("ipsec") || n.starts_with("ppp") => Some("vpn"),
        n if n.starts_with("en") => Some("ethernet-or-wifi"),
        n if n.starts_with("bridge") || n.starts_with("awdl") || n.starts_with("llw") || n.starts_with("anpi") || n.starts_with("ap") || n.starts_with("gif") || n.starts_with("stf") => None,
        _ => Some("other"),
    }
}

/// One `nettop -P` row: a process and its cumulative bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NettopRow {
    pub name: String,
    pub pid: i32,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Parses `nettop -P -L 1 -x -J bytes_in,bytes_out` (rows `name.pid,in,out,`).
/// Process names can contain dots and spaces; the pid is after the last dot.
pub fn parse_nettop_apps(csv: &str) -> Vec<NettopRow> {
    csv.lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split(',');
            let id = f.next()?;
            let (name, pid) = id.rsplit_once('.')?;
            Some(NettopRow {
                name: name.to_string(),
                pid: pid.parse().ok()?,
                bytes_in: f.next()?.parse().unwrap_or(0),
                bytes_out: f.next()?.parse().unwrap_or(0),
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub protocol: String,
    pub local: String,
    pub remote: String,
    pub state: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Parses `nettop -L 1 -x -J state,bytes_in,bytes_out`: a process line, then its
/// connections. Listening sockets and loopback traffic are dropped.
pub fn parse_nettop_connections(text: &str) -> Vec<(i32, String, Connection)> {
    let mut out = Vec::new();
    let mut current: Option<(i32, String)> = None;
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split(',').collect();
        let Some(first) = fields.first() else { continue };
        let proto = first.split(' ').next().unwrap_or("");
        if matches!(proto, "tcp4" | "tcp6" | "udp4" | "udp6") {
            let Some((pid, name)) = current.clone() else { continue };
            let Some((local, remote)) = first[proto.len()..].trim().split_once("<->") else { continue };
            let state = fields.get(1).copied().unwrap_or("").to_string();
            // Loopback and link-local (e.g. the Mac talking to its own T2 chip) aren't internet traffic.
            let loopback = |a: &str| a.starts_with("127.") || a.starts_with("::1") || a.starts_with("lo0") || a.starts_with("fe80:");
            if state == "Listen" || remote.starts_with("*.") || remote.starts_with('*') || loopback(remote) || loopback(local) {
                continue;
            }
            out.push((
                pid,
                name,
                Connection {
                    protocol: proto.trim_end_matches(['4', '6']).to_uppercase(),
                    local: local.to_string(),
                    remote: remote.to_string(),
                    state,
                    bytes_in: fields.get(2).and_then(|v| v.parse().ok()).unwrap_or(0),
                    bytes_out: fields.get(3).and_then(|v| v.parse().ok()).unwrap_or(0),
                },
            ));
        } else if let Some((name, pid)) = first.rsplit_once('.') {
            current = pid.parse().ok().map(|p| (p, name.to_string()));
        }
    }
    out
}

/// Who a process "is" from the user's point of view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppIdentity {
    /// Stable: canonical bundle path, `system:<name>`, or an executable path.
    pub key: String,
    pub name: String,
    pub system: bool,
}

/// Friendlier names for the macOS services that use the network most.
fn system_label(name: &str) -> String {
    let label = match name {
        "mDNSResponder" => "DNS lookups",
        "nsurlsessiond" => "Background downloads",
        "cloudd" | "bird" | "cloudphotod" => "iCloud",
        "softwareupdated" | "SoftwareUpdateNotificationManager" => "Software Update",
        "apsd" => "Push notifications",
        "trustd" => "Certificate checks",
        "com.apple.WebKit.Networking" => "Web content",
        "mobileassetd" => "System downloads",
        "rapportd" | "sharingd" => "Handoff & AirDrop",
        "timed" => "Clock sync",
        "parsecd" => "Siri & Spotlight suggestions",
        _ => return name.to_string(),
    };
    format!("{label} ({name})")
}

/// Resolves pids to apps, so traffic from an app's helpers counts as the app's.
#[derive(Default)]
pub struct AppResolver {
    cache: HashMap<(i32, String), AppIdentity>,
}

impl AppResolver {
    pub fn resolve(&mut self, platform: &dyn PlatformApi, pid: i32, name: &str) -> AppIdentity {
        if let Some(id) = self.cache.get(&(pid, name.to_string())) {
            return id.clone();
        }
        let id = identify(platform, pid, name);
        self.cache.insert((pid, name.to_string()), id.clone());
        id
    }

    /// Forget pids that are gone (call after each sample).
    pub fn retain(&mut self, alive: &std::collections::HashSet<(i32, String)>) {
        self.cache.retain(|k, _| alive.contains(k));
    }
}

/// Identity of a process, following macOS's "responsible process" first: an XPC helper
/// (like WebKit's networking process) belongs to the app that started it.
pub fn identify(platform: &dyn PlatformApi, pid: i32, fallback_name: &str) -> AppIdentity {
    let owner = platform.responsible_pid(pid).unwrap_or(pid);
    // A GUI app can run from a temporary copy (Chrome updates that way): use where its
    // bundle id is installed.
    if let Some(app) = platform.running_app(owner) {
        if let Some(path) = app.bundle_id.as_deref().and_then(|b| platform.app_path_for_bundle_id(b)) {
            if !is_system_path(&path) || path.starts_with("/System/Applications") || path.starts_with("/Applications") {
                let name = app.name.unwrap_or_else(|| stem(&path));
                return AppIdentity { key: path.to_string_lossy().into_owned(), name, system: false };
            }
        }
    }
    let Some(path) = platform.process_path(owner) else {
        return AppIdentity { key: format!("process:{fallback_name}"), name: fallback_name.to_string(), system: false };
    };
    if let Some(bundle) = owning_bundle(&path).filter(|b| !is_system_path(b) || b.starts_with("/System/Applications")) {
        return AppIdentity { key: bundle.to_string_lossy().into_owned(), name: stem(&bundle), system: false };
    }
    if is_system_path(&path) {
        let exe = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| fallback_name.to_string());
        return AppIdentity { key: format!("system:{exe}"), name: system_label(&exe), system: true };
    }
    let name = platform.process_name(owner).unwrap_or_else(|| stem(&path));
    AppIdentity { key: path.to_string_lossy().into_owned(), name, system: false }
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppTraffic {
    pub key: String,
    pub name: String,
    pub system: bool,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Turns cumulative per-process counters into per-app deltas between samples.
#[derive(Default)]
pub struct TrafficSampler {
    prev: HashMap<(i32, String), (u64, u64)>,
    /// Pids alive at the previous sample: a process nettop didn't list last time but
    /// that already existed must not have its lifetime bytes counted as new.
    prev_pids: std::collections::HashSet<i32>,
    resolver: AppResolver,
}

impl TrafficSampler {
    /// Bytes per app since the previous call. The first call only sets the baseline
    /// (otherwise a process's whole lifetime would land in one sample).
    pub fn sample(&mut self, platform: &dyn PlatformApi, rows: &[NettopRow]) -> Vec<AppTraffic> {
        let first = self.prev_pids.is_empty();
        let alive = platform.all_pids();
        let mut by_app: HashMap<String, AppTraffic> = HashMap::new();
        // Keep readings of processes that are alive but absent from this sample.
        let mut next: HashMap<(i32, String), (u64, u64)> =
            self.prev.iter().filter(|((pid, _), _)| alive.contains(pid)).map(|(k, v)| (k.clone(), *v)).collect();
        for r in rows {
            let id = (r.pid, r.name.clone());
            let (din, dout) = match self.prev.get(&id) {
                // A counter going down means the pid now belongs to a new process.
                Some(&(pi, po)) => (r.bytes_in.checked_sub(pi).unwrap_or(r.bytes_in), r.bytes_out.checked_sub(po).unwrap_or(r.bytes_out)),
                // Already running last time but not listed: baseline only.
                None if first || self.prev_pids.contains(&r.pid) => (0, 0),
                // Started since the last sample: all of its traffic is new.
                None => (r.bytes_in, r.bytes_out),
            };
            next.insert(id, (r.bytes_in, r.bytes_out));
            if din == 0 && dout == 0 {
                continue;
            }
            let who = self.resolver.resolve(platform, r.pid, &r.name);
            let e = by_app.entry(who.key.clone()).or_insert(AppTraffic { key: who.key, name: who.name, system: who.system, bytes_in: 0, bytes_out: 0 });
            e.bytes_in += din;
            e.bytes_out += dout;
        }
        self.resolver.retain(&next.keys().cloned().collect());
        self.prev = next;
        self.prev_pids = alive;
        let mut out: Vec<_> = by_app.into_values().collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.bytes_in + a.bytes_out));
        out
    }
}

/// Download/upload rates from two interface readings.
#[derive(Default)]
pub struct RateMeter {
    prev: Option<(std::time::Instant, u64, u64)>,
}

impl RateMeter {
    /// Bytes per second in and out across real interfaces (no loopback, no VPN double count).
    pub fn rate(&mut self, counters: &[InterfaceCounters]) -> (f64, f64) {
        let (inn, out) = counters
            .iter()
            .filter(|c| c.up && interface_kind(&c.name).is_some_and(|k| k != "vpn"))
            .fold((0u64, 0u64), |(a, b), c| (a + c.bytes_in, b + c.bytes_out));
        let now = std::time::Instant::now();
        let r = match self.prev {
            Some((t, pi, po)) if inn >= pi && out >= po => {
                let s = now.duration_since(t).as_secs_f64().max(1e-3);
                ((inn - pi) as f64 / s, (out - po) as f64 / s)
            }
            _ => (0.0, 0.0),
        };
        self.prev = Some((now, inn, out));
        r
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TrafficPoint {
    /// Start of the bucket, seconds since the epoch.
    pub t: i64,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

impl Index {
    /// Adds one sample's per-app bytes to the hourly bucket containing `at`.
    pub fn add_traffic(&self, at: i64, apps: &[AppTraffic]) -> rusqlite::Result<()> {
        let hour = at - at.rem_euclid(3600);
        let mut stmt = self.conn.prepare(
            "INSERT INTO traffic (hour, app_key, app_name, system, bytes_in, bytes_out) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (hour, app_key) DO UPDATE SET app_name = excluded.app_name,
                 bytes_in = bytes_in + excluded.bytes_in, bytes_out = bytes_out + excluded.bytes_out",
        )?;
        for a in apps {
            stmt.execute(params![hour, a.key, a.name, a.system, a.bytes_in, a.bytes_out])?;
        }
        Ok(())
    }

    /// Totals per bucket (`bucket` seconds, aligned to `from`) between `from` and `to`.
    pub fn traffic_series(&self, from: i64, to: i64, bucket: i64) -> rusqlite::Result<Vec<TrafficPoint>> {
        let bucket = bucket.max(3600);
        let mut stmt = self.conn.prepare(
            "SELECT ?1 + ((hour - ?1) / ?3) * ?3 AS b, SUM(bytes_in), SUM(bytes_out) FROM traffic
             WHERE hour >= ?1 AND hour < ?2 GROUP BY b ORDER BY b",
        )?;
        let found: HashMap<i64, (u64, u64)> = stmt
            .query_map(params![from, to, bucket], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<rusqlite::Result<_>>()?;
        // Every bucket, including empty ones, so charts don't skip time.
        Ok((0..)
            .map(|i| from + i * bucket)
            .take_while(|t| *t < to)
            .map(|t| {
                let (bytes_in, bytes_out) = found.get(&t).copied().unwrap_or((0, 0));
                TrafficPoint { t, bytes_in, bytes_out }
            })
            .collect())
    }

    pub fn top_traffic_apps(&self, from: i64, to: i64, limit: usize) -> rusqlite::Result<Vec<AppTraffic>> {
        let mut stmt = self.conn.prepare(
            "SELECT app_key, MAX(app_name), MAX(system), SUM(bytes_in), SUM(bytes_out) FROM traffic
             WHERE hour >= ?1 AND hour < ?2 GROUP BY app_key ORDER BY SUM(bytes_in + bytes_out) DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![from, to, limit], |r| {
            Ok(AppTraffic { key: r.get(0)?, name: r.get(1)?, system: r.get(2)?, bytes_in: r.get(3)?, bytes_out: r.get(4)? })
        })?;
        rows.collect()
    }

    /// Deletes history older than `before` (traffic, and later sensors and devices).
    pub fn prune_traffic(&self, before: i64) -> rusqlite::Result<usize> {
        self.conn.execute("DELETE FROM traffic WHERE hour < ?1", [before])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::RunningApp;
    use std::path::PathBuf;

    #[test]
    fn parses_app_rows_with_dotted_names() {
        let csv = ",bytes_in,bytes_out,\nmDNSResponder.223,22636564,13310320,\nGoogle Chrome He.4521,100,20,\ncom.apple.WebKit.Networking.88,5,6,\nbroken line\n";
        let rows = parse_nettop_apps(csv);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], NettopRow { name: "mDNSResponder".into(), pid: 223, bytes_in: 22636564, bytes_out: 13310320 });
        assert_eq!((rows[1].name.as_str(), rows[1].pid), ("Google Chrome He", 4521));
        assert_eq!((rows[2].name.as_str(), rows[2].pid), ("com.apple.WebKit.Networking", 88));
    }

    #[test]
    fn parses_connections_and_skips_listeners_and_loopback() {
        let text = ",state,bytes_in,bytes_out,
Google Chrome He.4521,,1000,200,
tcp4 192.168.1.5:54321<->140.82.112.3:443,Established,900,150,
tcp6 fe80::1%en0.49154<->*.*,Listen,,,
tcp6 fe80::aede:1%en7.51914<->fe80::aede:2%en7.59602,Established,5,5,
tcp4 127.0.0.1:5000<->127.0.0.1:61000,Established,1,1,
udp4 192.168.1.5:5353<->*:*,,0,0,
postgres.700,,0,0,
tcp4 192.168.1.5:61002<->52.1.2.3:5432,SynSent,0,0,
";
        let c = parse_nettop_connections(text);
        assert_eq!(c.len(), 2, "{c:?}");
        assert_eq!(c[0].0, 4521);
        assert_eq!(c[0].2.remote, "140.82.112.3:443");
        assert_eq!(c[0].2.protocol, "TCP");
        assert_eq!((c[0].2.bytes_in, c[0].2.bytes_out), (900, 150));
        assert_eq!((c[1].1.as_str(), c[1].2.state.as_str()), ("postgres", "SynSent"));
    }

    /// Chrome: main process from a temporary copy, helper inside the real bundle,
    /// WebKit networking attributed to Safari, plus a system daemon and a CLI tool.
    struct Fake;
    impl PlatformApi for Fake {
        fn volume_info(&self, _: &Path) -> crate::Result<crate::VolumeInfo> {
            Err(crate::Error::Unsupported)
        }
        fn process_path(&self, pid: i32) -> Option<PathBuf> {
            Some(PathBuf::from(match pid {
                10 => "/private/var/folders/x/clone/Google Chrome.app.bundle/Contents/MacOS/Google Chrome",
                11 => "/Applications/Google Chrome.app/Contents/Frameworks/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper",
                20 => "/Applications/Safari.app/Contents/MacOS/Safari",
                21 => "/System/Library/Frameworks/WebKit.framework/XPCServices/com.apple.WebKit.Networking.xpc/Contents/MacOS/com.apple.WebKit.Networking",
                30 => "/usr/sbin/mDNSResponder",
                40 => "/opt/homebrew/bin/curl",
                _ => return None,
            }))
        }
        fn responsible_pid(&self, pid: i32) -> Option<i32> {
            match pid {
                11 => Some(10),
                21 => Some(20),
                _ => None,
            }
        }
        fn running_app(&self, pid: i32) -> Option<RunningApp> {
            match pid {
                10 => Some(RunningApp { name: Some("Google Chrome".into()), bundle_id: Some("com.google.Chrome".into()), policy: 0 }),
                20 => Some(RunningApp { name: Some("Safari".into()), bundle_id: Some("com.apple.Safari".into()), policy: 0 }),
                _ => None,
            }
        }
        fn app_path_for_bundle_id(&self, id: &str) -> Option<PathBuf> {
            match id {
                "com.google.Chrome" => Some("/Applications/Google Chrome.app".into()),
                "com.apple.Safari" => Some("/Applications/Safari.app".into()),
                _ => None,
            }
        }
        fn process_name(&self, pid: i32) -> Option<String> {
            (pid == 40).then(|| "curl".into())
        }
        fn all_pids(&self) -> std::collections::HashSet<i32> {
            [10, 11, 20, 21, 30, 40].into_iter().collect()
        }
    }

    #[test]
    fn identifies_apps_through_helpers_and_clones() {
        let f = Fake;
        let chrome = identify(&f, 10, "Google Chrome");
        assert_eq!(chrome, identify(&f, 11, "Google Chrome He"));
        assert_eq!((chrome.key.as_str(), chrome.name.as_str()), ("/Applications/Google Chrome.app", "Google Chrome"));
        assert_eq!(identify(&f, 21, "com.apple.WebKit.Networking").name, "Safari");
        let dns = identify(&f, 30, "mDNSResponder");
        assert!(dns.system);
        assert_eq!(dns.name, "DNS lookups (mDNSResponder)");
        assert_eq!(identify(&f, 40, "curl").name, "curl");
        assert_eq!(identify(&f, 99, "ghost").key, "process:ghost");
    }

    #[test]
    fn sampler_reports_deltas_per_app() {
        let f = Fake;
        let mut s = TrafficSampler::default();
        let row = |pid, name: &str, i, o| NettopRow { name: name.into(), pid, bytes_in: i, bytes_out: o };
        // Baseline: lifetime totals are not counted.
        assert!(s.sample(&f, &[row(10, "Google Chrome", 1_000_000, 50_000), row(11, "Google Chrome He", 500, 5)]).is_empty());

        // pid 40 isn't in the fake's previous pid set on the first call either, but it is
        // alive throughout; give it a fresh pid set to model "started since".
        let d = s.sample(&f, &[row(10, "Google Chrome", 1_000_900, 50_100), row(11, "Google Chrome He", 600, 5)]);
        let chrome = d.iter().find(|a| a.name == "Google Chrome").unwrap();
        assert_eq!((chrome.bytes_in, chrome.bytes_out), (1000, 100), "main + helper");
        // mDNSResponder (pid 30) was alive but unlisted before: baseline, not lifetime.
        assert!(s.sample(&f, &[row(30, "mDNSResponder", 22_000_000, 13_000_000)]).is_empty());
        let d = s.sample(&f, &[row(30, "mDNSResponder", 22_000_500, 13_000_000)]);
        assert_eq!(d[0].bytes_in, 500);
        // A process that wasn't alive at the previous sample counts from zero.
        s.prev_pids.remove(&40);
        let d = s.sample(&f, &[row(40, "curl", 70, 7)]);
        let curl = d.iter().find(|a| a.name == "curl").unwrap();
        assert_eq!((curl.bytes_in, curl.bytes_out), (70, 7), "a new process counts from zero");

        // pid 40 reused by a new process: counters went down.
        let d = s.sample(&f, &[row(40, "curl", 10, 1)]);
        assert_eq!((d[0].bytes_in, d[0].bytes_out), (10, 1));
    }

    #[test]
    fn rate_meter_ignores_loopback_vpn_and_counter_resets() {
        let c = |n: &str, i, o| InterfaceCounters { name: n.into(), bytes_in: i, bytes_out: o, up: true };
        let mut m = RateMeter::default();
        assert_eq!(m.rate(&[c("en0", 1000, 100), c("lo0", 9999, 9999), c("utun3", 500, 50)]), (0.0, 0.0));
        std::thread::sleep(std::time::Duration::from_millis(50));
        let (d, u) = m.rate(&[c("en0", 6000, 600), c("lo0", 99_999, 99_999), c("utun3", 5500, 550)]);
        assert!(d > 50_000.0 && d < 120_000.0, "{d}");
        assert!(u > 5_000.0 && u < 12_000.0, "{u}");
        assert_eq!(m.rate(&[c("en0", 10, 10)]), (0.0, 0.0), "interface reset");
    }

    #[test]
    fn hourly_buckets_and_ranges() {
        let idx = Index::open_in_memory().unwrap();
        let a = |k: &str, i, o| AppTraffic { key: k.into(), name: k.into(), system: false, bytes_in: i, bytes_out: o };
        let day = 1_800_000_000 - 1_800_000_000 % 86_400;
        idx.add_traffic(day + 60, &[a("chrome", 100, 10)]).unwrap();
        idx.add_traffic(day + 1800, &[a("chrome", 50, 5), a("slack", 7, 1)]).unwrap();
        idx.add_traffic(day + 3 * 3600 + 5, &[a("slack", 3, 3)]).unwrap();

        let hours = idx.traffic_series(day, day + 4 * 3600, 3600).unwrap();
        assert_eq!(hours.len(), 4, "empty hours included");
        assert_eq!((hours[0].bytes_in, hours[0].bytes_out), (157, 16));
        assert_eq!(hours[1].bytes_in, 0);
        assert_eq!(hours[3].bytes_in, 3);
        let daily = idx.traffic_series(day, day + 86_400, 86_400).unwrap();
        assert_eq!((daily.len(), daily[0].bytes_in), (1, 160));

        let top = idx.top_traffic_apps(day, day + 86_400, 10).unwrap();
        assert_eq!(top[0].key, "chrome");
        assert_eq!((top[0].bytes_in, top[0].bytes_out), (150, 15));
        assert_eq!(idx.prune_traffic(day + 3600).unwrap(), 2);
    }
}

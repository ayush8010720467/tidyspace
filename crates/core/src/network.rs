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
    /// 4 or 6. IPv6 addresses carry their port after a `.`, IPv4 after a `:`.
    #[serde(skip)]
    pub family: u8,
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
                    family: if proto.ends_with('6') { 6 } else { 4 },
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

pub(crate) const ENDPOINTS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS endpoints (
    app_key TEXT NOT NULL,
    app_name TEXT NOT NULL,
    system INTEGER NOT NULL,
    ip TEXT NOT NULL,
    port INTEGER NOT NULL,
    protocol TEXT NOT NULL,
    first_seen INTEGER NOT NULL,
    last_seen INTEGER NOT NULL,
    bytes_in INTEGER NOT NULL,
    bytes_out INTEGER NOT NULL,
    PRIMARY KEY (app_key, ip, port, protocol)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS endpoints_seen ON endpoints (last_seen);
CREATE TABLE IF NOT EXISTS hostnames (
    ip TEXT PRIMARY KEY,
    host TEXT,
    resolved_at INTEGER NOT NULL
) WITHOUT ROWID;
";

pub(crate) const CONNECTION_LOG_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS connection_log (
    id INTEGER PRIMARY KEY,
    app_key TEXT NOT NULL,
    app_name TEXT NOT NULL,
    system INTEGER NOT NULL,
    protocol TEXT NOT NULL,
    local TEXT NOT NULL,
    ip TEXT NOT NULL,
    port INTEGER NOT NULL,
    state TEXT NOT NULL,
    opened_at INTEGER NOT NULL,
    last_seen INTEGER NOT NULL,
    closed_at INTEGER,
    bytes_in INTEGER NOT NULL,
    bytes_out INTEGER NOT NULL,
    -- Already open when recording started: its real open time is unknown.
    preexisting INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS connection_log_seen ON connection_log (last_seen);
";

/// Splits `nettop`'s `address:port` (IPv4) or `address.port` (IPv6, which may carry a
/// `%interface` scope) into the address and port.
pub fn split_endpoint(addr: &str, family: u8) -> Option<(String, u16)> {
    let (host, port) = if family == 6 { addr.rsplit_once('.')? } else { addr.rsplit_once(':')? };
    let host = host.split('%').next()?.to_string();
    Some((host, port.parse().ok()?))
}

/// Private, link-local and loopback addresses: your own network, never looked up.
pub fn is_local_address(ip: &str) -> bool {
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified(),
        Ok(std::net::IpAddr::V6(v6)) => {
            let seg = v6.segments()[0];
            v6.is_loopback() || v6.is_unspecified() || (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80
        }
        Err(_) => true,
    }
}

/// Who runs a server, from its reverse-DNS name.
pub fn provider_for(host: &str) -> Option<&'static str> {
    const KNOWN: &[(&str, &str)] = &[
        ("1e100.net", "Google"),
        ("googleusercontent.com", "Google Cloud"),
        ("cloudfront.net", "Amazon CloudFront"),
        ("amazonaws.com", "Amazon Web Services"),
        ("awsglobalaccelerator.com", "Amazon Web Services"),
        ("akamaitechnologies.com", "Akamai"),
        ("akamaiedge.net", "Akamai"),
        ("akamai.net", "Akamai"),
        ("fastly.net", "Fastly"),
        ("cloudflare.com", "Cloudflare"),
        ("cloudflare.net", "Cloudflare"),
        ("apple.com", "Apple"),
        ("aaplimg.com", "Apple"),
        ("icloud.com", "Apple iCloud"),
        ("msedge.net", "Microsoft"),
        ("azure.com", "Microsoft Azure"),
        ("cloudapp.net", "Microsoft Azure"),
        ("githubusercontent.com", "GitHub"),
        ("github.com", "GitHub"),
        ("facebook.com", "Meta"),
        ("fbcdn.net", "Meta"),
        ("zoom.us", "Zoom"),
        ("slack-edge.com", "Slack"),
        ("notion.so", "Notion"),
        ("notion.com", "Notion"),
    ];
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    KNOWN.iter().find(|(suffix, _)| h == *suffix || h.ends_with(&format!(".{suffix}"))).map(|(_, p)| *p)
}

/// "HTTPS", "DNS"… for well-known ports.
pub fn service_for(port: u16, protocol: &str) -> &'static str {
    match (port, protocol) {
        (443, "UDP") => "HTTPS (QUIC)",
        (443, _) => "HTTPS",
        (80, _) => "HTTP",
        (53, _) => "DNS",
        (853, _) => "DNS over TLS",
        (5223, _) => "Apple push",
        (993, _) => "Mail (IMAP)",
        (587 | 465, _) => "Mail (SMTP)",
        (22, _) => "SSH",
        (123, _) => "Time sync",
        (3478..=3481, _) | (8801..=8810, _) => "Calls / video",
        (5432, _) => "PostgreSQL",
        (3306, _) => "MySQL",
        _ => "",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointDelta {
    pub app_key: String,
    pub app_name: String,
    pub system: bool,
    pub ip: String,
    pub port: u16,
    pub protocol: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Per-connection counters into per-(app, server) deltas, like [`TrafficSampler`].
#[derive(Default)]
pub struct EndpointSampler {
    prev: HashMap<(i32, String, String), (u64, u64)>,
    prev_pids: std::collections::HashSet<i32>,
    resolver: AppResolver,
}

impl EndpointSampler {
    pub fn sample(&mut self, platform: &dyn PlatformApi, conns: &[(i32, String, Connection)]) -> Vec<EndpointDelta> {
        let first = self.prev_pids.is_empty();
        let alive = platform.all_pids();
        let mut next: HashMap<(i32, String, String), (u64, u64)> =
            self.prev.iter().filter(|((pid, _, _), _)| alive.contains(pid)).map(|(k, v)| (k.clone(), *v)).collect();
        let mut out: HashMap<(String, String, u16, String), EndpointDelta> = HashMap::new();
        for (pid, name, c) in conns {
            let Some((ip, port)) = split_endpoint(&c.remote, c.family) else { continue };
            if is_local_address(&ip) {
                continue;
            }
            let id = (*pid, c.local.clone(), c.remote.clone());
            let (din, dout) = match self.prev.get(&id) {
                Some(&(pi, po)) => (c.bytes_in.saturating_sub(pi), c.bytes_out.saturating_sub(po)),
                // The connection list is complete each time, so an unseen connection is new.
                None if first => (0, 0),
                None => (c.bytes_in, c.bytes_out),
            };
            next.insert(id, (c.bytes_in, c.bytes_out));
            let who = self.resolver.resolve(platform, *pid, name);
            let e = out.entry((who.key.clone(), ip.clone(), port, c.protocol.clone())).or_insert(EndpointDelta {
                app_key: who.key,
                app_name: who.name,
                system: who.system,
                ip,
                port,
                protocol: c.protocol.clone(),
                bytes_in: 0,
                bytes_out: 0,
            });
            e.bytes_in += din;
            e.bytes_out += dout;
        }
        self.prev = next;
        self.prev_pids = alive;
        out.into_values().collect()
    }
}

/// Turns repeated connection listings into a log: a row per connection with when it
/// opened, its latest state and byte totals, and when it closed.
#[derive(Default)]
pub struct ConnectionTracker {
    /// Open connections: (pid, protocol, local, remote) -> log row id.
    open: HashMap<(i32, String, String, String), i64>,
    started: bool,
    resolver: AppResolver,
}

impl ConnectionTracker {
    /// Applies one listing. Returns how many rows were opened, updated and closed.
    pub fn record(
        &mut self,
        idx: &Index,
        platform: &dyn PlatformApi,
        conns: &[(i32, String, Connection)],
        now: i64,
    ) -> rusqlite::Result<(usize, usize, usize)> {
        let preexisting = !self.started;
        self.started = true;
        let tx = idx.conn.unchecked_transaction()?;
        let mut seen = std::collections::HashSet::new();
        let (mut opened, mut updated) = (0, 0);
        {
            let mut insert = tx.prepare(
                "INSERT INTO connection_log (app_key, app_name, system, protocol, local, ip, port, state, opened_at, last_seen,
                     bytes_in, bytes_out, preexisting) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12)",
            )?;
            let mut update = tx.prepare(
                "UPDATE connection_log SET state = ?2, last_seen = ?3, bytes_in = MAX(bytes_in, ?4), bytes_out = MAX(bytes_out, ?5)
                 WHERE id = ?1",
            )?;
            for (pid, name, c) in conns {
                let Some((ip, port)) = split_endpoint(&c.remote, c.family) else { continue };
                if is_local_address(&ip) {
                    continue;
                }
                let key = (*pid, c.protocol.clone(), c.local.clone(), c.remote.clone());
                seen.insert(key.clone());
                match self.open.get(&key) {
                    Some(id) => {
                        update.execute(params![id, c.state, now, c.bytes_in, c.bytes_out])?;
                        updated += 1;
                    }
                    None => {
                        let who = self.resolver.resolve(platform, *pid, name);
                        insert.execute(params![
                            who.key, who.name, who.system, c.protocol, c.local, ip, port, c.state, now, c.bytes_in, c.bytes_out,
                            preexisting
                        ])?;
                        self.open.insert(key, tx.last_insert_rowid());
                        opened += 1;
                    }
                }
            }
        }
        let gone: Vec<i64> = self.open.iter().filter(|(k, _)| !seen.contains(*k)).map(|(_, id)| *id).collect();
        {
            let mut close = tx.prepare("UPDATE connection_log SET closed_at = ?2 WHERE id = ?1")?;
            for id in &gone {
                close.execute(params![id, now])?;
            }
        }
        self.open.retain(|k, _| seen.contains(k));
        tx.commit()?;
        Ok((opened, updated, gone.len()))
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogRow {
    pub id: i64,
    pub app_key: String,
    pub app_name: String,
    pub system: bool,
    pub protocol: String,
    pub local: String,
    pub ip: String,
    pub port: u16,
    pub host: Option<String>,
    pub provider: Option<String>,
    pub service: String,
    pub state: String,
    pub opened_at: i64,
    pub last_seen: i64,
    pub closed_at: Option<i64>,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub preexisting: bool,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LogFilter {
    pub from: i64,
    pub to: i64,
    pub query: String,
    pub app_key: Option<String>,
    /// "https", "quic", "dns", "other".
    pub service: Option<String>,
    pub open_only: bool,
    pub limit: usize,
}

/// Reverse DNS for one address (blocking; call off the UI and monitor threads).
pub fn reverse_dns(ip: &str) -> Option<String> {
    let addr: std::net::IpAddr = ip.parse().ok()?;
    let sock = std::net::SocketAddr::new(addr, 0);
    let (storage, len) = socket_addr_raw(&sock);
    let mut host = [0 as libc::c_char; 1025];
    // SAFETY: storage holds a valid sockaddr of `len` bytes; host is a writable buffer.
    let rc = unsafe {
        libc::getnameinfo(
            (&storage as *const libc::sockaddr_storage).cast(),
            len,
            host.as_mut_ptr(),
            host.len() as libc::socklen_t,
            std::ptr::null_mut(),
            0,
            libc::NI_NAMEREQD,
        )
    };
    (rc == 0).then(|| unsafe { std::ffi::CStr::from_ptr(host.as_ptr()) }.to_string_lossy().into_owned())
}

fn socket_addr_raw(addr: &std::net::SocketAddr) -> (libc::sockaddr_storage, libc::socklen_t) {
    // SAFETY: an all-zero sockaddr_storage is valid; we fill in one variant.
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let len = match addr {
        std::net::SocketAddr::V4(a) => {
            let sin = libc::sockaddr_in {
                sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: a.port().to_be(),
                sin_addr: libc::in_addr { s_addr: u32::from_ne_bytes(a.ip().octets()) },
                sin_zero: [0; 8],
            };
            unsafe { std::ptr::write((&mut storage as *mut libc::sockaddr_storage).cast(), sin) };
            std::mem::size_of::<libc::sockaddr_in>()
        }
        std::net::SocketAddr::V6(a) => {
            let sin6 = libc::sockaddr_in6 {
                sin6_len: std::mem::size_of::<libc::sockaddr_in6>() as u8,
                sin6_family: libc::AF_INET6 as libc::sa_family_t,
                sin6_port: a.port().to_be(),
                sin6_flowinfo: 0,
                sin6_addr: libc::in6_addr { s6_addr: a.ip().octets() },
                sin6_scope_id: 0,
            };
            unsafe { std::ptr::write((&mut storage as *mut libc::sockaddr_storage).cast(), sin6) };
            std::mem::size_of::<libc::sockaddr_in6>()
        }
    };
    (storage, len as libc::socklen_t)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EndpointRow {
    pub app_key: String,
    pub app_name: String,
    pub system: bool,
    pub ip: String,
    pub port: u16,
    pub protocol: String,
    /// Reverse-DNS name, when the server has one.
    pub host: Option<String>,
    pub provider: Option<String>,
    pub service: String,
    pub first_seen: i64,
    pub last_seen: i64,
    pub bytes_in: u64,
    pub bytes_out: u64,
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

    /// Deletes history older than `before`.
    pub fn prune_traffic(&self, before: i64) -> rusqlite::Result<usize> {
        let a = self.conn.execute("DELETE FROM traffic WHERE hour < ?1", [before])?;
        let b = self.conn.execute("DELETE FROM endpoints WHERE last_seen < ?1", [before])?;
        let c = self.conn.execute("DELETE FROM hostnames WHERE resolved_at < ?1", [before])?;
        let d = self.conn.execute("DELETE FROM connection_log WHERE last_seen < ?1", [before])?;
        // Busy machines open many short connections: keep the log to its newest 200k rows.
        let e = self.conn.execute(
            "DELETE FROM connection_log WHERE id < (SELECT id FROM connection_log ORDER BY id DESC LIMIT 1 OFFSET 200000)",
            [],
        )?;
        Ok(a + b + c + d + e)
    }

    /// The connection log, newest first, filtered like a browser's network panel.
    pub fn connection_log(&self, f: &LogFilter) -> rusqlite::Result<Vec<LogRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.app_key, c.app_name, c.system, c.protocol, c.local, c.ip, c.port, h.host, c.state, c.opened_at,
                    c.last_seen, c.closed_at, c.bytes_in, c.bytes_out, c.preexisting
             FROM connection_log c LEFT JOIN hostnames h ON h.ip = c.ip
             WHERE c.last_seen >= ?1 AND c.opened_at < ?2 AND (?3 IS NULL OR c.app_key = ?3) AND (?4 = 0 OR c.closed_at IS NULL)
             ORDER BY c.opened_at DESC, c.id DESC",
        )?;
        let q = f.query.trim().to_lowercase();
        let limit = if f.limit == 0 { 1000 } else { f.limit.min(5000) };
        let rows = stmt.query_map(params![f.from, f.to, f.app_key, f.open_only], |r| {
            let host: Option<String> = r.get(8)?;
            let port: u16 = r.get(7)?;
            let protocol: String = r.get(4)?;
            Ok(LogRow {
                id: r.get(0)?,
                app_key: r.get(1)?,
                app_name: r.get(2)?,
                system: r.get(3)?,
                service: service_for(port, &protocol).to_string(),
                provider: host.as_deref().and_then(provider_for).map(String::from),
                protocol,
                local: r.get(5)?,
                ip: r.get(6)?,
                port,
                host,
                state: r.get(9)?,
                opened_at: r.get(10)?,
                last_seen: r.get(11)?,
                closed_at: r.get(12)?,
                bytes_in: r.get(13)?,
                bytes_out: r.get(14)?,
                preexisting: r.get(15)?,
            })
        })?;
        let service_ok = |r: &LogRow| match f.service.as_deref() {
            None | Some("") | Some("all") => true,
            Some("https") => r.service == "HTTPS",
            Some("quic") => r.service == "HTTPS (QUIC)",
            Some("dns") => r.service.starts_with("DNS"),
            Some("other") => !(r.service.starts_with("HTTPS") || r.service.starts_with("DNS")),
            Some(_) => true,
        };
        let mut out = Vec::new();
        for r in rows {
            let r = r?;
            let text_ok = q.is_empty()
                || [Some(&r.app_name), r.host.as_ref(), r.provider.as_ref(), Some(&r.ip), Some(&r.service), Some(&r.state)]
                    .into_iter()
                    .flatten()
                    .any(|v| v.to_lowercase().contains(&q))
                || r.port.to_string() == q;
            if text_ok && service_ok(&r) {
                out.push(r);
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Removes closed connections from the log (open ones keep being tracked).
    pub fn clear_connection_log(&self) -> rusqlite::Result<usize> {
        self.conn.execute("DELETE FROM connection_log WHERE closed_at IS NOT NULL", [])
    }

    /// Records servers apps talked to since the previous sample.
    pub fn add_endpoints(&self, at: i64, deltas: &[EndpointDelta]) -> rusqlite::Result<()> {
        let mut stmt = self.conn.prepare(
            "INSERT INTO endpoints (app_key, app_name, system, ip, port, protocol, first_seen, last_seen, bytes_in, bytes_out)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9)
             ON CONFLICT (app_key, ip, port, protocol) DO UPDATE SET app_name = excluded.app_name,
                 last_seen = excluded.last_seen, bytes_in = bytes_in + excluded.bytes_in, bytes_out = bytes_out + excluded.bytes_out",
        )?;
        for d in deltas {
            stmt.execute(params![d.app_key, d.app_name, d.system, d.ip, d.port, d.protocol, at, d.bytes_in, d.bytes_out])?;
        }
        Ok(())
    }

    /// Server addresses not looked up yet, most recently seen first.
    pub fn unresolved_ips(&self, limit: usize) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT ip FROM endpoints WHERE ip NOT IN (SELECT ip FROM hostnames) GROUP BY ip ORDER BY MAX(last_seen) DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| r.get(0))?;
        rows.collect()
    }

    pub fn set_hostname(&self, ip: &str, host: Option<&str>, at: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO hostnames (ip, host, resolved_at) VALUES (?1, ?2, ?3)",
            params![ip, host, at],
        )?;
        Ok(())
    }

    /// Servers seen between `from` and `to`, optionally filtered by `query` (matches app,
    /// host, provider-bearing host, IP or port), biggest traffic first.
    pub fn endpoints(&self, from: i64, to: i64, query: &str, limit: usize) -> rusqlite::Result<Vec<EndpointRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.app_key, e.app_name, e.system, e.ip, e.port, e.protocol, h.host, e.first_seen, e.last_seen,
                    e.bytes_in, e.bytes_out
             FROM endpoints e LEFT JOIN hostnames h ON h.ip = e.ip
             WHERE e.last_seen >= ?1 AND e.first_seen < ?2",
        )?;
        let q = query.trim().to_lowercase();
        let rows = stmt.query_map(params![from, to], |r| {
            let host: Option<String> = r.get(6)?;
            let port: u16 = r.get(4)?;
            let protocol: String = r.get(5)?;
            Ok(EndpointRow {
                app_key: r.get(0)?,
                app_name: r.get(1)?,
                system: r.get(2)?,
                ip: r.get(3)?,
                provider: host.as_deref().and_then(provider_for).map(String::from),
                service: service_for(port, &protocol).to_string(),
                port,
                protocol,
                host,
                first_seen: r.get(7)?,
                last_seen: r.get(8)?,
                bytes_in: r.get(9)?,
                bytes_out: r.get(10)?,
            })
        })?;
        let mut out: Vec<EndpointRow> = rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|e| {
                q.is_empty()
                    || [Some(&e.app_name), e.host.as_ref(), e.provider.as_ref(), Some(&e.ip), Some(&e.service)]
                        .into_iter()
                        .flatten()
                        .any(|f| f.to_lowercase().contains(&q))
                    || e.port.to_string() == q
            })
            .collect();
        out.sort_by_key(|e| std::cmp::Reverse(e.bytes_in + e.bytes_out));
        out.truncate(limit);
        Ok(out)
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
    fn endpoint_helpers() {
        assert_eq!(split_endpoint("140.82.112.3:443", 4), Some(("140.82.112.3".into(), 443)));
        assert_eq!(split_endpoint("2606:4700::6810:84e5.443", 6), Some(("2606:4700::6810:84e5".into(), 443)));
        assert_eq!(split_endpoint("fe80::1%en0.5353", 6), Some(("fe80::1".into(), 5353)));
        for local in ["192.168.1.5", "10.0.0.1", "172.20.1.1", "127.0.0.1", "169.254.3.4", "fe80::1", "fd00::5", "::1", "garbage"] {
            assert!(is_local_address(local), "{local}");
        }
        assert!(!is_local_address("142.250.183.14") && !is_local_address("2606:4700::1"));
        assert_eq!(provider_for("lhr25s34-in-f14.1e100.net"), Some("Google"));
        assert_eq!(provider_for("server-13-224-1-2.bom50.r.cloudfront.net."), Some("Amazon CloudFront"));
        assert_eq!(provider_for("notion.so"), Some("Notion"));
        assert_eq!(provider_for("example.org"), None);
        assert_eq!(provider_for("not1e100.net"), None, "suffix must be a whole label");
        assert_eq!(service_for(443, "UDP"), "HTTPS (QUIC)");
        assert_eq!(service_for(53, "UDP"), "DNS");
    }

    #[test]
    fn reverse_dns_of_a_public_resolver() {
        // Network-dependent: only asserts shape when a name comes back.
        if let Some(h) = reverse_dns("8.8.8.8") {
            assert!(h.contains("google"), "{h}");
        }
        assert_eq!(reverse_dns("not an ip"), None);
    }

    #[test]
    fn endpoint_sampler_and_search() {
        let f = Fake;
        let mut s = EndpointSampler::default();
        let conn = |remote: &str, family, i, o| Connection {
            protocol: "TCP".into(),
            family,
            local: "192.168.1.5:50000".into(),
            remote: remote.into(),
            state: "Established".into(),
            bytes_in: i,
            bytes_out: o,
        };
        let c1 = vec![(10, "Google Chrome".to_string(), conn("142.250.1.1:443", 4, 5000, 100)), (11, "Google Chrome He".to_string(), conn("192.168.1.1:53", 4, 9, 9))];
        assert!(s.sample(&f, &c1).iter().all(|d| d.bytes_in == 0), "baseline");
        let c2 = vec![(10, "Google Chrome".to_string(), conn("142.250.1.1:443", 4, 8000, 300))];
        let d = s.sample(&f, &c2);
        assert_eq!(d.len(), 1, "local DNS server skipped");
        assert_eq!((d[0].app_name.as_str(), d[0].bytes_in, d[0].bytes_out, d[0].port), ("Google Chrome", 3000, 200, 443));

        let idx = Index::open_in_memory().unwrap();
        idx.add_endpoints(1000, &d).unwrap();
        idx.add_endpoints(1060, &d).unwrap();
        assert_eq!(idx.unresolved_ips(10).unwrap(), ["142.250.1.1"]);
        idx.set_hostname("142.250.1.1", Some("lhr25s34-in-f14.1e100.net"), 1070).unwrap();
        assert!(idx.unresolved_ips(10).unwrap().is_empty());
        let rows = idx.endpoints(0, 2000, "", 10).unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!((r.bytes_in, r.first_seen, r.last_seen), (6000, 1000, 1060));
        assert_eq!((r.provider.as_deref(), r.service.as_str()), (Some("Google"), "HTTPS"));
        assert_eq!(idx.endpoints(0, 2000, "google", 10).unwrap().len(), 1, "matches provider");
        assert_eq!(idx.endpoints(0, 2000, "1e100", 10).unwrap().len(), 1, "matches host");
        assert_eq!(idx.endpoints(0, 2000, "chrome", 10).unwrap().len(), 1, "matches app");
        assert_eq!(idx.endpoints(0, 2000, "443", 10).unwrap().len(), 1, "matches port");
        assert!(idx.endpoints(0, 2000, "slack", 10).unwrap().is_empty());
        assert!(idx.endpoints(1100, 2000, "", 10).unwrap().is_empty(), "outside the period");
    }

    #[test]
    fn connection_log_opens_updates_and_closes() {
        let f = Fake;
        let idx = Index::open_in_memory().unwrap();
        let mut t = ConnectionTracker::default();
        let conn = |local: &str, remote: &str, state: &str, i, o| Connection {
            protocol: "TCP".into(),
            family: 4,
            local: local.into(),
            remote: remote.into(),
            state: state.into(),
            bytes_in: i,
            bytes_out: o,
        };
        let chrome = |c: Connection| (10, "Google Chrome".to_string(), c);

        // Already open when recording starts.
        t.record(&idx, &f, &[chrome(conn("192.168.1.5:50000", "142.250.1.1:443", "Established", 100, 10))], 1000).unwrap();
        // A new one opens, the first grows; a local one is ignored.
        let (o, u, c) = t
            .record(
                &idx,
                &f,
                &[
                    chrome(conn("192.168.1.5:50000", "142.250.1.1:443", "Established", 900, 40)),
                    chrome(conn("192.168.1.5:50001", "104.18.22.110:443", "SynSent", 0, 0)),
                    chrome(conn("192.168.1.5:50002", "192.168.1.1:53", "", 5, 5)),
                ],
                1002,
            )
            .unwrap();
        assert_eq!((o, u, c), (1, 1, 0));
        // The first closes.
        let (_, _, c) =
            t.record(&idx, &f, &[chrome(conn("192.168.1.5:50001", "104.18.22.110:443", "Established", 3000, 200))], 1004).unwrap();
        assert_eq!(c, 1);

        let all = idx.connection_log(&LogFilter { from: 0, to: 2000, ..Default::default() }).unwrap();
        assert_eq!(all.len(), 2);
        let first = all.iter().find(|r| r.ip == "142.250.1.1").unwrap();
        assert!(first.preexisting);
        assert_eq!((first.bytes_in, first.closed_at), (900, Some(1004)));
        let second = all.iter().find(|r| r.ip == "104.18.22.110").unwrap();
        assert!(!second.preexisting);
        assert_eq!((second.opened_at, second.state.as_str(), second.bytes_in, second.closed_at), (1002, "Established", 3000, None));
        assert_eq!(all[0].id, second.id, "newest first");

        let open = idx.connection_log(&LogFilter { from: 0, to: 2000, open_only: true, ..Default::default() }).unwrap();
        assert_eq!(open.len(), 1);
        let found = idx.connection_log(&LogFilter { from: 0, to: 2000, query: "104.18".into(), ..Default::default() }).unwrap();
        assert_eq!(found.len(), 1);
        let dns = idx.connection_log(&LogFilter { from: 0, to: 2000, service: Some("dns".into()), ..Default::default() }).unwrap();
        assert!(dns.is_empty());
        assert_eq!(idx.clear_connection_log().unwrap(), 1, "closed rows only");
        assert_eq!(idx.connection_log(&LogFilter { from: 0, to: 2000, ..Default::default() }).unwrap().len(), 1);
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

//! Privacy permissions: who holds which (from macOS's TCC databases), revoking them,
//! and when the camera and microphone were actually in use.
//!
//! TCC databases are read-only to us and need Full Disk Access to read. Revoking goes
//! through Apple's `tccutil`; granting is reserved to the user in System Settings.

use crate::index::Index;
use crate::network::identify;
use crate::platform::PlatformApi;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(crate) const PRIVACY_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS permission_snapshot (
    service TEXT NOT NULL,
    client TEXT NOT NULL,
    auth_value INTEGER NOT NULL,
    last_modified INTEGER NOT NULL,
    PRIMARY KEY (service, client)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS permission_events (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    service TEXT NOT NULL,
    client TEXT NOT NULL,
    change TEXT NOT NULL,
    -- Imported from the grant date already in TCC on first run, not seen live.
    imported INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sensor_sessions (
    id INTEGER PRIMARY KEY,
    sensor TEXT NOT NULL,
    app_key TEXT NOT NULL,
    app_name TEXT NOT NULL,
    exact INTEGER NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER
);
CREATE INDEX IF NOT EXISTS sensor_sessions_started ON sensor_sessions (started_at);
";

/// A TCC service we know how to present.
pub struct ServiceInfo {
    pub id: &'static str,
    pub label: &'static str,
    /// `x-apple.systempreferences:com.apple.preference.security?<anchor>`
    pub anchor: &'static str,
}

pub const SERVICES: &[ServiceInfo] = &[
    ServiceInfo { id: "kTCCServiceCamera", label: "Camera", anchor: "Privacy_Camera" },
    ServiceInfo { id: "kTCCServiceMicrophone", label: "Microphone", anchor: "Privacy_Microphone" },
    ServiceInfo { id: "kTCCServiceScreenCapture", label: "Screen & system audio recording", anchor: "Privacy_ScreenCapture" },
    ServiceInfo { id: "kTCCServiceAccessibility", label: "Accessibility (control your Mac)", anchor: "Privacy_Accessibility" },
    ServiceInfo { id: "kTCCServicePostEvent", label: "Accessibility (send keystrokes)", anchor: "Privacy_Accessibility" },
    ServiceInfo { id: "kTCCServiceListenEvent", label: "Input Monitoring", anchor: "Privacy_ListenEvent" },
    ServiceInfo { id: "kTCCServiceSystemPolicyAllFiles", label: "Full Disk Access", anchor: "Privacy_AllFiles" },
    ServiceInfo { id: "kTCCServiceAppleEvents", label: "Automation", anchor: "Privacy_Automation" },
    ServiceInfo { id: "kTCCServiceAddressBook", label: "Contacts", anchor: "Privacy_Contacts" },
    ServiceInfo { id: "kTCCServiceCalendar", label: "Calendars", anchor: "Privacy_Calendars" },
    ServiceInfo { id: "kTCCServiceReminders", label: "Reminders", anchor: "Privacy_Reminders" },
    ServiceInfo { id: "kTCCServicePhotos", label: "Photos", anchor: "Privacy_Photos" },
    ServiceInfo { id: "kTCCServiceSystemPolicyDesktopFolder", label: "Desktop folder", anchor: "Privacy_FilesAndFolders" },
    ServiceInfo { id: "kTCCServiceSystemPolicyDocumentsFolder", label: "Documents folder", anchor: "Privacy_FilesAndFolders" },
    ServiceInfo { id: "kTCCServiceSystemPolicyDownloadsFolder", label: "Downloads folder", anchor: "Privacy_FilesAndFolders" },
    ServiceInfo { id: "kTCCServiceSystemPolicyNetworkVolumes", label: "Network volumes", anchor: "Privacy_FilesAndFolders" },
    ServiceInfo { id: "kTCCServiceSystemPolicyRemovableVolumes", label: "Removable volumes", anchor: "Privacy_FilesAndFolders" },
    ServiceInfo { id: "kTCCServiceSystemPolicyAppBundles", label: "App Management", anchor: "Privacy_AppBundles" },
    ServiceInfo { id: "kTCCServiceBluetoothAlways", label: "Bluetooth", anchor: "Privacy_Bluetooth" },
    ServiceInfo { id: "kTCCServiceSpeechRecognition", label: "Speech Recognition", anchor: "Privacy_SpeechRecognition" },
    ServiceInfo { id: "kTCCServiceMediaLibrary", label: "Media & Apple Music", anchor: "Privacy_Media" },
    ServiceInfo { id: "kTCCServiceDeveloperTool", label: "Developer Tools", anchor: "Privacy_DevTools" },
];

pub fn service_info(id: &str) -> Option<&'static ServiceInfo> {
    SERVICES.iter().find(|s| s.id == id)
}

/// One row of a TCC `access` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawGrant {
    pub service: String,
    pub client: String,
    /// 0 = bundle identifier, 1 = absolute path.
    pub client_type: i64,
    /// 0 denied, 1 unknown, 2 allowed, 3 limited.
    pub auth_value: i64,
    pub last_modified: i64,
    pub system_db: bool,
}

/// Reads one TCC database. Fails without Full Disk Access.
pub fn read_tcc(path: &Path, system_db: bool) -> rusqlite::Result<Vec<RawGrant>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    let mut stmt = conn.prepare("SELECT service, client, client_type, auth_value, last_modified FROM access")?;
    let rows = stmt.query_map([], |r| {
        Ok(RawGrant {
            service: r.get(0)?,
            client: r.get(1)?,
            client_type: r.get(2)?,
            auth_value: r.get(3)?,
            last_modified: r.get(4)?,
            system_db,
        })
    })?;
    rows.collect()
}

pub fn tcc_paths(home: &Path) -> [(PathBuf, bool); 2] {
    [
        (home.join("Library/Application Support/com.apple.TCC/TCC.db"), false),
        (PathBuf::from("/Library/Application Support/com.apple.TCC/TCC.db"), true),
    ]
}

/// Both databases. `None` when they can't be read (no Full Disk Access).
pub fn read_all_grants(home: &Path) -> Option<Vec<RawGrant>> {
    let [(user, _), (system, _)] = tcc_paths(home);
    let mut all = read_tcc(&user, false).ok()?;
    // The system database exists on every Mac; if only it fails, show what we have.
    all.extend(read_tcc(&system, true).unwrap_or_default());
    Some(all)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Allowed,
    Denied,
    Limited,
    Unknown,
}

fn status(auth_value: i64) -> Status {
    match auth_value {
        2 => Status::Allowed,
        3 => Status::Limited,
        0 => Status::Denied,
        _ => Status::Unknown,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub service: String,
    pub service_label: String,
    pub anchor: String,
    pub client: String,
    pub app_name: String,
    pub status: Status,
    /// When it was last granted or changed, seconds since the epoch.
    pub changed_at: i64,
    /// TidySpace can revoke it via tccutil (bundle-id clients only).
    pub can_revoke: bool,
}

/// Turns raw rows into what the UI shows. Unknown services keep their raw name.
pub fn present(raw: &[RawGrant], platform: &dyn PlatformApi) -> Vec<Grant> {
    let mut names: HashMap<String, String> = HashMap::new();
    let mut out: Vec<Grant> = raw
        .iter()
        .map(|g| {
            let info = service_info(&g.service);
            let app_name = names.entry(g.client.clone()).or_insert_with(|| client_name(&g.client, g.client_type, platform)).clone();
            Grant {
                service: g.service.clone(),
                service_label: info.map_or_else(|| g.service.trim_start_matches("kTCCService").to_string(), |i| i.label.to_string()),
                anchor: info.map_or("", |i| i.anchor).to_string(),
                client: g.client.clone(),
                app_name,
                status: status(g.auth_value),
                changed_at: g.last_modified,
                can_revoke: g.client_type == 0 && tccutil_service(&g.service).is_some(),
            }
        })
        .collect();
    out.sort_by(|a, b| (&a.service_label, &a.app_name).cmp(&(&b.service_label, &b.app_name)));
    out
}

fn client_name(client: &str, client_type: i64, platform: &dyn PlatformApi) -> String {
    let path = if client_type == 0 { platform.app_path_for_bundle_id(client) } else { Some(PathBuf::from(client)) };
    path.and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_else(|| client.to_string())
}

/// `tccutil`'s name for a service ("kTCCServiceCamera" → "Camera").
pub fn tccutil_service(service: &str) -> Option<&str> {
    let name = service.strip_prefix("kTCCService")?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())).then_some(name)
}

/// Arguments for revoking one app's permission: `tccutil reset <Service> <bundle-id>`.
/// Validated so nothing but a service name and a bundle id ever reach the command.
pub fn revoke_args(service: &str, bundle_id: &str) -> Option<[String; 3]> {
    let svc = tccutil_service(service)?;
    let valid_id = !bundle_id.is_empty()
        && bundle_id.len() < 256
        && bundle_id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !bundle_id.starts_with(['-', '.']);
    valid_id.then(|| ["reset".to_string(), svc.to_string(), bundle_id.to_string()])
}

/// Revokes an app's permission, then confirms by re-reading TCC. Returns whether the
/// grant is gone (macOS sometimes needs the app to quit before it stops using it).
pub fn revoke(service: &str, bundle_id: &str, home: &Path) -> Result<bool, String> {
    let args = revoke_args(service, bundle_id).ok_or("This permission can't be revoked from TidySpace; use System Settings")?;
    let out = std::process::Command::new("/usr/bin/tccutil").args(&args).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("tccutil: ").to_string());
    }
    let still = read_all_grants(home)
        .unwrap_or_default()
        .iter()
        .any(|g| g.service == service && g.client == bundle_id && g.auth_value == 2);
    Ok(!still)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionEvent {
    pub at: i64,
    pub service: String,
    pub client: String,
    /// "granted", "revoked", "denied", "limited".
    pub change: String,
    pub imported: bool,
}

/// What changed between two snapshots, keyed by (service, client).
pub fn diff(old: &HashMap<(String, String), i64>, new: &[RawGrant], now: i64) -> Vec<PermissionEvent> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for g in new {
        let key = (g.service.clone(), g.client.clone());
        seen.insert(key.clone());
        let before = old.get(&key).copied();
        let change = match (before, g.auth_value) {
            (Some(b), a) if b == a => None,
            (_, 2) => Some("granted"),
            (_, 3) => Some("limited"),
            (Some(2) | Some(3), 0) => Some("revoked"),
            (None, 0) => Some("denied"),
            _ => None,
        };
        if let Some(c) = change {
            out.push(PermissionEvent { at: now, service: g.service.clone(), client: g.client.clone(), change: c.into(), imported: false });
        }
    }
    for ((service, client), value) in old {
        if !seen.contains(&(service.clone(), client.clone())) && matches!(value, 2 | 3) {
            out.push(PermissionEvent { at: now, service: service.clone(), client: client.clone(), change: "revoked".into(), imported: false });
        }
    }
    out
}

impl Index {
    /// Records permission changes since the last call and stores the new snapshot.
    /// On the very first call, current grants are imported with TCC's own dates.
    pub fn sync_permissions(&mut self, raw: &[RawGrant], now: i64) -> rusqlite::Result<Vec<PermissionEvent>> {
        let tx = self.conn.transaction()?;
        let old: HashMap<(String, String), i64> = tx
            .prepare("SELECT service, client, auth_value FROM permission_snapshot")?
            .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let first = old.is_empty() && tx.query_row("SELECT COUNT(*) FROM permission_events", [], |r| r.get::<_, i64>(0))? == 0;
        let events: Vec<PermissionEvent> = if first {
            raw.iter()
                .filter(|g| matches!(g.auth_value, 2 | 3))
                .map(|g| PermissionEvent { at: g.last_modified, service: g.service.clone(), client: g.client.clone(), change: "granted".into(), imported: true })
                .collect()
        } else {
            diff(&old, raw, now)
        };
        {
            let mut ins = tx.prepare("INSERT INTO permission_events (at, service, client, change, imported) VALUES (?1, ?2, ?3, ?4, ?5)")?;
            for e in &events {
                ins.execute(params![e.at, e.service, e.client, e.change, e.imported])?;
            }
            tx.execute("DELETE FROM permission_snapshot", [])?;
            let mut snap = tx.prepare(
                "INSERT OR REPLACE INTO permission_snapshot (service, client, auth_value, last_modified) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for g in raw {
                snap.execute(params![g.service, g.client, g.auth_value, g.last_modified])?;
            }
        }
        tx.commit()?;
        Ok(events)
    }

    pub fn permission_events(&self, limit: usize) -> rusqlite::Result<Vec<PermissionEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT at, service, client, change, imported FROM permission_events ORDER BY at DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok(PermissionEvent { at: r.get(0)?, service: r.get(1)?, client: r.get(2)?, change: r.get(3)?, imported: r.get(4)? })
        })?;
        rows.collect()
    }
}

// ---------------------------------------------------------------- sensors

/// What the camera and microphone are doing right now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SensorReading {
    /// Camera devices TidySpace can see (macOS hides them without camera access).
    pub cameras_visible: usize,
    pub camera_on: bool,
    pub mic_on: bool,
    /// Processes recording audio; `None` when only "something is" is known.
    pub mic_pids: Option<Vec<i32>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Sensor {
    Camera,
    Microphone,
}

impl Sensor {
    fn as_str(self) -> &'static str {
        match self {
            Sensor::Camera => "camera",
            Sensor::Microphone => "microphone",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorUse {
    pub sensor: Sensor,
    pub app_key: String,
    pub app_name: String,
    /// The app is known for sure (microphone) rather than inferred (camera).
    pub exact: bool,
}

/// Turns 2-second readings into usage sessions.
#[derive(Default)]
pub struct SensorWatcher {
    active: HashMap<(Sensor, String), (SensorUse, i64)>,
}

impl SensorWatcher {
    /// Who's using what now. `camera_candidates`: apps allowed to use the camera, most
    /// likely first (frontmost first). Returns (started, ended) uses.
    pub fn update(
        &mut self,
        reading: &SensorReading,
        platform: &dyn PlatformApi,
        camera_candidates: &[(String, String)],
        now: i64,
    ) -> (Vec<SensorUse>, Vec<(SensorUse, i64)>) {
        let mut current: Vec<SensorUse> = Vec::new();
        if reading.mic_on {
            match &reading.mic_pids {
                Some(pids) if !pids.is_empty() => {
                    let mut seen = HashSet::new();
                    for pid in pids {
                        let who = identify(platform, *pid, &format!("process {pid}"));
                        if seen.insert(who.key.clone()) {
                            current.push(SensorUse { sensor: Sensor::Microphone, app_key: who.key, app_name: who.name, exact: true });
                        }
                    }
                }
                _ => current.push(unknown_or_likely(Sensor::Microphone, camera_candidates)),
            }
        }
        if reading.camera_on {
            current.push(unknown_or_likely(Sensor::Camera, camera_candidates));
        }

        let now_keys: HashSet<(Sensor, String)> = current.iter().map(|u| (u.sensor, u.app_key.clone())).collect();
        let ended: Vec<(SensorUse, i64)> =
            self.active.iter().filter(|(k, _)| !now_keys.contains(k)).map(|(_, (u, started))| (u.clone(), *started)).collect();
        self.active.retain(|k, _| now_keys.contains(k));
        let mut started = Vec::new();
        for u in current {
            let key = (u.sensor, u.app_key.clone());
            if let std::collections::hash_map::Entry::Vacant(e) = self.active.entry(key) {
                e.insert((u.clone(), now));
                started.push(u);
            }
        }
        (started, ended)
    }
}

fn unknown_or_likely(sensor: Sensor, candidates: &[(String, String)]) -> SensorUse {
    match candidates.first() {
        Some((key, name)) => SensorUse { sensor, app_key: key.clone(), app_name: name.clone(), exact: false },
        None => SensorUse { sensor, app_key: "unknown".into(), app_name: "An app".into(), exact: false },
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SensorSession {
    pub sensor: Sensor,
    pub app_key: String,
    pub app_name: String,
    pub exact: bool,
    pub started_at: i64,
    /// `None` while still in use.
    pub ended_at: Option<i64>,
}

impl Index {
    pub fn sensor_started(&self, u: &SensorUse, at: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO sensor_sessions (sensor, app_key, app_name, exact, started_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![u.sensor.as_str(), u.app_key, u.app_name, u.exact, at],
        )?;
        Ok(())
    }

    pub fn sensor_ended(&self, u: &SensorUse, at: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE sensor_sessions SET ended_at = ?3
             WHERE id = (SELECT id FROM sensor_sessions WHERE sensor = ?1 AND app_key = ?2 AND ended_at IS NULL
                         ORDER BY started_at DESC LIMIT 1)",
            params![u.sensor.as_str(), u.app_key, at],
        )?;
        Ok(())
    }

    /// Closes sessions left open by a previous run (TidySpace quit while a camera was on).
    pub fn close_stale_sessions(&self, at: i64) -> rusqlite::Result<usize> {
        self.conn.execute("UPDATE sensor_sessions SET ended_at = MAX(started_at, ?1) WHERE ended_at IS NULL", [at])
    }

    pub fn sensor_sessions(&self, from: i64, to: i64) -> rusqlite::Result<Vec<SensorSession>> {
        let mut stmt = self.conn.prepare(
            "SELECT sensor, app_key, app_name, exact, started_at, ended_at FROM sensor_sessions
             WHERE started_at < ?2 AND COALESCE(ended_at, ?2) >= ?1 ORDER BY started_at",
        )?;
        let rows = stmt.query_map(params![from, to], |r| {
            let sensor: String = r.get(0)?;
            Ok(SensorSession {
                sensor: if sensor == "camera" { Sensor::Camera } else { Sensor::Microphone },
                app_key: r.get(1)?,
                app_name: r.get(2)?,
                exact: r.get(3)?,
                started_at: r.get(4)?,
                ended_at: r.get(5)?,
            })
        })?;
        rows.collect()
    }

    pub fn last_sensor_use(&self, app_key: &str, sensor: Sensor) -> rusqlite::Result<Option<i64>> {
        self.conn
            .query_row(
                "SELECT MAX(COALESCE(ended_at, started_at)) FROM sensor_sessions WHERE app_key = ?1 AND sensor = ?2",
                params![app_key, sensor.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
    }

    pub fn prune_privacy(&self, before: i64) -> rusqlite::Result<usize> {
        let a = self.conn.execute("DELETE FROM sensor_sessions WHERE COALESCE(ended_at, started_at) < ?1", [before])?;
        let b = self.conn.execute("DELETE FROM permission_events WHERE at < ?1 AND imported = 0", [before])?;
        Ok(a + b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::RunningApp;
    use crate::test_util::TempDir;

    /// The real TCC `access` schema (macOS 14/15), with a few rows.
    fn fake_tcc(dir: &Path) -> PathBuf {
        let p = dir.join("TCC.db");
        let c = Connection::open(&p).unwrap();
        c.execute_batch(
            "CREATE TABLE access (service TEXT NOT NULL, client TEXT NOT NULL, client_type INTEGER NOT NULL,
               auth_value INTEGER NOT NULL, auth_reason INTEGER NOT NULL, auth_version INTEGER NOT NULL,
               csreq BLOB, policy_id INTEGER, indirect_object_identifier_type INTEGER,
               indirect_object_identifier TEXT NOT NULL DEFAULT 'UNUSED', indirect_object_code_identity BLOB,
               flags INTEGER, last_modified INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER)),
               pid INTEGER, pid_version INTEGER, boot_uuid TEXT NOT NULL DEFAULT 'UNUSED', last_reminded INTEGER NOT NULL DEFAULT 0,
               PRIMARY KEY (service, client, client_type, indirect_object_identifier));
             INSERT INTO access (service, client, client_type, auth_value, auth_reason, auth_version, last_modified) VALUES
               ('kTCCServiceCamera', 'us.zoom.xos', 0, 2, 2, 1, 1700000000),
               ('kTCCServiceMicrophone', 'us.zoom.xos', 0, 2, 2, 1, 1700000000),
               ('kTCCServiceCamera', 'com.example.denied', 0, 0, 2, 1, 1700000500),
               ('kTCCServiceSystemPolicyAllFiles', '/usr/local/bin/backup', 1, 2, 4, 1, 1700001000),
               ('kTCCServiceFutureThing', 'com.example.app', 0, 2, 2, 1, 1700002000);",
        )
        .unwrap();
        p
    }

    struct Fake;
    impl PlatformApi for Fake {
        fn volume_info(&self, _: &Path) -> crate::Result<crate::VolumeInfo> {
            Err(crate::Error::Unsupported)
        }
        fn app_path_for_bundle_id(&self, id: &str) -> Option<PathBuf> {
            (id == "us.zoom.xos").then(|| "/Applications/zoom.us.app".into())
        }
        fn process_path(&self, pid: i32) -> Option<PathBuf> {
            match pid {
                7 => Some("/Applications/zoom.us.app/Contents/MacOS/zoom.us".into()),
                8 => Some("/Applications/Voice Memos.app/Contents/MacOS/VoiceMemos".into()),
                _ => None,
            }
        }
        fn running_app(&self, pid: i32) -> Option<RunningApp> {
            (pid == 7).then(|| RunningApp { name: Some("zoom.us".into()), bundle_id: Some("us.zoom.xos".into()), policy: 0 })
        }
    }

    #[test]
    fn reads_and_presents_tcc() {
        let d = TempDir::new();
        let raw = read_tcc(&fake_tcc(&d.0), false).unwrap();
        assert_eq!(raw.len(), 5);
        let grants = present(&raw, &Fake);
        let cam = grants.iter().find(|g| g.client == "us.zoom.xos" && g.service == "kTCCServiceCamera").unwrap();
        assert_eq!((cam.app_name.as_str(), cam.service_label.as_str(), cam.status), ("zoom.us", "Camera", Status::Allowed));
        assert_eq!(cam.anchor, "Privacy_Camera");
        assert!(cam.can_revoke);
        let fda = grants.iter().find(|g| g.service == "kTCCServiceSystemPolicyAllFiles").unwrap();
        assert_eq!(fda.app_name, "backup");
        assert!(!fda.can_revoke, "path clients go through System Settings");
        assert_eq!(grants.iter().find(|g| g.service == "kTCCServiceFutureThing").unwrap().service_label, "FutureThing");
    }

    #[test]
    fn revoke_arguments_are_strictly_validated() {
        assert_eq!(revoke_args("kTCCServiceCamera", "us.zoom.xos").unwrap(), ["reset", "Camera", "us.zoom.xos"]);
        assert_eq!(revoke_args("kTCCServiceScreenCapture", "com.a-b_c.d").unwrap()[1], "ScreenCapture");
        for bad in ["", "-rf", ".hidden", "a b", "a;rm", "x/../y", "All"] {
            assert!(revoke_args("kTCCServiceCamera", bad).is_none() || bad == "All", "{bad}");
        }
        assert!(revoke_args("Camera", "us.zoom.xos").is_none(), "only known kTCCService ids");
        assert!(revoke_args("kTCCService", "us.zoom.xos").is_none());
        assert!(revoke_args("kTCCServiceCam era", "us.zoom.xos").is_none());
    }

    #[test]
    fn first_sync_imports_grants_then_diffs() {
        let d = TempDir::new();
        let mut raw = read_tcc(&fake_tcc(&d.0), false).unwrap();
        let mut idx = Index::open_in_memory().unwrap();

        let first = idx.sync_permissions(&raw, 1_800_000_000).unwrap();
        assert_eq!(first.len(), 4, "allowed grants imported with TCC's dates");
        assert!(first.iter().all(|e| e.imported && e.change == "granted" && e.at < 1_800_000_000));

        assert!(idx.sync_permissions(&raw, 1_800_000_060).unwrap().is_empty(), "nothing changed");

        raw.retain(|g| !(g.service == "kTCCServiceCamera" && g.client == "us.zoom.xos")); // revoked
        raw.push(RawGrant { service: "kTCCServiceScreenCapture".into(), client: "com.new.app".into(), client_type: 0, auth_value: 2, last_modified: 1_800_000_100, system_db: true });
        let ev = idx.sync_permissions(&raw, 1_800_000_120).unwrap();
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert!(ev.iter().any(|e| e.change == "revoked" && e.client == "us.zoom.xos"));
        assert!(ev.iter().any(|e| e.change == "granted" && e.client == "com.new.app" && !e.imported));
        assert_eq!(idx.permission_events(10).unwrap()[0].at, 1_800_000_120);
    }

    #[test]
    fn sensor_sessions_start_and_end() {
        let mut w = SensorWatcher::default();
        let idx = Index::open_in_memory().unwrap();
        let zoom = [("/Applications/zoom.us.app".to_string(), "zoom.us".to_string())];

        // Call starts: camera (likely zoom) and mic (exact, from pid 7).
        let r = SensorReading { cameras_visible: 1, camera_on: true, mic_on: true, mic_pids: Some(vec![7]) };
        let (started, ended) = w.update(&r, &Fake, &zoom, 100);
        assert_eq!(started.len(), 2);
        assert!(ended.is_empty());
        let mic = started.iter().find(|u| u.sensor == Sensor::Microphone).unwrap();
        assert!(mic.exact && mic.app_name == "zoom.us");
        let cam = started.iter().find(|u| u.sensor == Sensor::Camera).unwrap();
        assert!(!cam.exact && cam.app_key == "/Applications/zoom.us.app");
        for u in &started {
            idx.sensor_started(u, 100).unwrap();
        }

        // Still on: nothing new. Then Voice Memos joins the mic, camera turns off.
        assert_eq!(w.update(&r, &Fake, &zoom, 102), (vec![], vec![]));
        let r2 = SensorReading { cameras_visible: 1, camera_on: false, mic_on: true, mic_pids: Some(vec![7, 8]) };
        let (started, ended) = w.update(&r2, &Fake, &zoom, 160);
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].app_name, "Voice Memos");
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].0.sensor, Sensor::Camera);
        assert_eq!(ended[0].1, 100, "reports when it started");
        idx.sensor_ended(&ended[0].0, 160).unwrap();

        let sessions = idx.sensor_sessions(0, 1000).unwrap();
        let cam = sessions.iter().find(|s| s.sensor == Sensor::Camera).unwrap();
        assert_eq!((cam.started_at, cam.ended_at), (100, Some(160)));
        assert_eq!(idx.last_sensor_use("/Applications/zoom.us.app", Sensor::Camera).unwrap(), Some(160));
        assert_eq!(idx.close_stale_sessions(500).unwrap(), 1, "the zoom mic session was still open");
    }

    #[test]
    fn camera_without_candidates_is_an_unknown_app() {
        let mut w = SensorWatcher::default();
        let r = SensorReading { cameras_visible: 1, camera_on: true, ..Default::default() };
        let (started, _) = w.update(&r, &Fake, &[], 1);
        assert_eq!((started[0].app_name.as_str(), started[0].exact), ("An app", false));
    }
}

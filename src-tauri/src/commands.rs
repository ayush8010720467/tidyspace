//! The command surface exposed to the UI. Keep these thin: real logic lives in `tidyspace-core`.

use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tidyspace_core::memory::{MemorySampler, MemorySnapshot, QuitResult};
use tidyspace_core::network::{
    interface_kind, parse_nettop_apps, parse_nettop_connections, AppResolver, AppTraffic, Connection, EndpointRow, LogFilter, LogRow, RateMeter,
    TrafficPoint, TrafficSampler,
};
use tidyspace_core::devices::{DeviceEvent, DeviceRow};
use tidyspace_core::privacy::{self as privacy, Grant, PermissionEvent, RawGrant, SensorReading, SensorSession, SensorUse};
use tidyspace_core::rules::Rule;
use tidyspace_core::startup::LaunchItem;
use tidyspace_core::Settings;
use tidyspace_core::{
    scanner, CandidateGroup, Classifier, CleanupEntry, CleanupReport, CloneReport, DirListing, DupeProgress,
    DupeReport, Index, Progress, ScanOptions, ScanSummary, SuggestOptions, UndoReport, VolumeInfo,
};

/// Files at least this large are listed individually in the explorer.
const FILE_RECORD_MIN: u64 = 1 << 20;
/// Most rectangles the explorer draws at one level; the rest fold into one.
const LISTING_LIMIT: usize = 80;

pub struct AppState {
    pub db_path: PathBuf,
    /// Read connection for the UI. The scan writes through its own connection.
    pub reader: Mutex<Index>,
    /// Set while a scan is running; storing `true` cancels it.
    pub scan_cancel: Mutex<Option<Arc<AtomicBool>>>,
    pub rules: Vec<Rule>,
    /// Set while a duplicate search is running; storing `true` cancels it.
    pub dupe_cancel: Mutex<Option<Arc<AtomicBool>>>,
    pub sampler: Mutex<MemorySampler>,
    /// "Scan Now" was chosen from the menu bar before the window could react.
    pub pending_scan: AtomicBool,
    /// Live network view (only sampled while the Network page asks).
    pub net_live: Mutex<LiveNet>,
    /// Latest TCC grants (refreshed every minute when Full Disk Access is on).
    pub grants: Mutex<Option<Vec<RawGrant>>>,
    /// Latest camera/microphone reading and who's using them.
    pub sensors_now: Mutex<(SensorReading, Vec<SensorUse>)>,
    /// Readings taken so far (the Privacy page shows monitoring is alive).
    pub sensor_ticks: std::sync::atomic::AtomicU64,
    /// Until when (seconds) connections are sampled every 2 s: someone is watching the log.
    pub net_fast_until: std::sync::atomic::AtomicI64,
}

#[derive(Default)]
pub struct LiveNet {
    meter: RateMeter,
    apps: TrafficSampler,
    last_apps: Option<std::time::Instant>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Capacity of the volume holding the user's home folder (the APFS Data volume on macOS).
#[tauri::command]
pub fn volume_info() -> Result<VolumeInfo, String> {
    tidyspace_core::current().volume_info(&scanner::home_dir()).map_err(err)
}

#[tauri::command(async)]
pub fn latest_scan(state: State<AppState>) -> Result<Option<ScanSummary>, String> {
    state.reader.lock().unwrap().latest_summary().map_err(err)
}

#[tauri::command(async)]
pub fn dir_children(state: State<AppState>, dir: Option<i64>) -> Result<DirListing, String> {
    state.reader.lock().unwrap().children(dir, LISTING_LIMIT).map_err(err)
}

/// Known caches and leftovers found by the last scan, grouped by rule.
#[tauri::command(async)]
pub fn cleanup_candidates(state: State<AppState>) -> Result<Vec<CandidateGroup>, String> {
    state.reader.lock().unwrap().cleanup_candidates(&state.rules, &scanner::home_dir()).map_err(err)
}

/// Everything worth considering removing. `stale_days` is the "not used in" threshold.
#[tauri::command(async)]
pub fn suggestions(state: State<AppState>, stale_days: Option<i64>) -> Result<Vec<CandidateGroup>, String> {
    let opts = SuggestOptions { stale_days: stale_days.unwrap_or(180).clamp(30, 3650), ..Default::default() };
    state
        .reader
        .lock()
        .unwrap()
        .suggestions(&state.rules, &scanner::home_dir(), tidyspace_core::current(), opts)
        .map_err(err)
}

/// Moves items to the Trash. Every path is re-checked against the safety rules and
/// must exist in the last scan, whatever the UI sent.
#[tauri::command(async)]
pub fn move_to_trash(state: State<AppState>, paths: Vec<String>) -> Result<CleanupReport, String> {
    if state.scan_cancel.lock().unwrap().is_some() {
        return Err("Wait for the scan to finish before cleaning up".into());
    }
    state.reader.lock().unwrap().move_to_trash(&paths, &scanner::home_dir(), tidyspace_core::current()).map_err(err)
}

#[tauri::command(async)]
pub fn cleanup_history(state: State<AppState>) -> Result<Vec<CleanupEntry>, String> {
    state.reader.lock().unwrap().cleanup_history(20).map_err(err)
}

#[tauri::command(async)]
pub fn undo_cleanup(state: State<AppState>, id: i64) -> Result<UndoReport, String> {
    state.reader.lock().unwrap().undo_cleanup(id).map_err(err)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum DupeEvent {
    Progress { stage: u64, done: u64, total: u64, bytes_read: u64 },
    Done { report: DupeReport },
    Cancelled,
    Failed { message: String },
}

/// Searches the last scan for exact duplicates in the background.
#[tauri::command]
pub fn find_duplicates(app: AppHandle, state: State<AppState>, on_event: Channel<DupeEvent>) -> Result<(), String> {
    if state.scan_cancel.lock().unwrap().is_some() {
        return Err("Wait for the scan to finish first".into());
    }
    let cancel = {
        let mut slot = state.dupe_cancel.lock().unwrap();
        if slot.is_some() {
            return Err("Already looking for duplicates".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *slot = Some(cancel.clone());
        cancel
    };
    let db_path = state.db_path.clone();

    std::thread::Builder::new()
        .name("dupes".into())
        .spawn(move || {
            let progress = DupeProgress::default();
            let done = AtomicBool::new(false);
            let result = std::thread::scope(|s| {
                s.spawn(|| {
                    while !done.load(Relaxed) {
                        let _ = on_event.send(DupeEvent::Progress {
                            stage: progress.stage.load(Relaxed),
                            done: progress.done.load(Relaxed),
                            total: progress.total.load(Relaxed),
                            bytes_read: progress.bytes_read.load(Relaxed),
                        });
                        std::thread::sleep(Duration::from_millis(250));
                    }
                });
                let result = Index::open(&db_path).map_err(err).and_then(|mut idx| {
                    idx.find_duplicates(&scanner::home_dir(), tidyspace_core::current(), 1 << 20, &progress, &cancel)
                        .map_err(err)
                });
                done.store(true, Relaxed);
                result
            });
            let event = match result {
                Ok(Some(report)) => DupeEvent::Done { report },
                Ok(None) => DupeEvent::Cancelled,
                Err(message) => DupeEvent::Failed { message },
            };
            *app.state::<AppState>().dupe_cancel.lock().unwrap() = None;
            let _ = on_event.send(event);
        })
        .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn cancel_duplicates(state: State<AppState>) {
    if let Some(cancel) = state.dupe_cancel.lock().unwrap().as_ref() {
        cancel.store(true, Relaxed);
    }
}

/// Turns each extra into an APFS clone of `keep`: frees the space, keeps every path.
#[tauri::command(async)]
pub fn replace_with_clones(state: State<AppState>, keep: String, extras: Vec<String>) -> Result<CloneReport, String> {
    state
        .reader
        .lock()
        .unwrap()
        .replace_with_clones(&keep, &extras, &scanner::home_dir(), tidyspace_core::current())
        .map_err(err)
}

/// Memory pressure plus the user's apps ranked by real memory use.
#[tauri::command(async)]
pub fn memory_snapshot(state: State<AppState>) -> Result<MemorySnapshot, String> {
    state
        .sampler
        .lock()
        .unwrap()
        .sample(tidyspace_core::current(), std::process::id() as i32, tidyspace_core::index_now())
        .ok_or_else(|| "Couldn't read memory statistics".into())
}

/// Quits an app (or its processes). Each (pid, start time) is re-verified first.
#[tauri::command]
pub fn quit_app(pids: Vec<(i32, i64)>, force: bool) -> QuitResult {
    tidyspace_core::memory::quit(tidyspace_core::current(), std::process::id() as i32, &pids, force)
}

#[tauri::command(async)]
pub fn launch_items() -> Vec<LaunchItem> {
    let running = tidyspace_core::current().running_executables();
    tidyspace_core::startup::launch_items(&scanner::home_dir(), &running)
}

/// System Settings → Privacy & Security → a pane. Only known panes are accepted.
#[tauri::command]
pub fn open_privacy_settings(pane: String) -> Result<(), String> {
    let anchor = match pane.as_str() {
        "camera" => "Privacy_Camera",
        "microphone" => "Privacy_Microphone",
        "location" => "Privacy_LocationServices",
        other => privacy::SERVICES.iter().map(|s| s.anchor).find(|a| *a == other).ok_or("Unknown settings pane")?,
    };
    std::process::Command::new("/usr/bin/open")
        .arg(format!("x-apple.systempreferences:com.apple.preference.security?{anchor}"))
        .spawn()
        .map_err(err)?;
    Ok(())
}

/// System Settings → General → Login Items.
#[tauri::command]
pub fn open_login_items() -> Result<(), String> {
    std::process::Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")
        .spawn()
        .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> Result<Settings, String> {
    state.reader.lock().unwrap().settings().map_err(err)
}

#[tauri::command]
pub fn set_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> Result<(), String> {
    let s = Settings { stale_days: settings.stale_days.clamp(30, 3650), ..settings };
    state.reader.lock().unwrap().save_settings(&s).map_err(err)?;
    crate::shell::refresh_tray(&app);
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkLive {
    /// Bytes per second across real interfaces.
    pub down: f64,
    pub up: f64,
    pub interfaces: Vec<String>,
    /// Per-app bytes per second since the previous call that included apps.
    pub apps: Option<Vec<AppTraffic>>,
}

/// Current download/upload speed; with `with_apps`, also per-app rates (one nettop run).
#[tauri::command(async)]
pub fn network_live(state: State<AppState>, with_apps: bool) -> NetworkLive {
    let platform = tidyspace_core::current();
    let counters = platform.interface_counters();
    let mut live = state.net_live.lock().unwrap();
    let (down, up) = live.meter.rate(&counters);
    let interfaces = counters
        .iter()
        .filter(|c| c.up && interface_kind(&c.name).is_some_and(|k| k != "vpn") && (c.bytes_in + c.bytes_out) > 0)
        .map(|c| c.name.clone())
        .collect();
    let apps = with_apps.then(|| {
        let rows = platform.nettop(false).map(|c| parse_nettop_apps(&c)).unwrap_or_default();
        let elapsed = live.last_apps.map_or(1.0, |t| t.elapsed().as_secs_f64().max(0.5));
        live.last_apps = Some(std::time::Instant::now());
        live.apps
            .sample(platform, &rows)
            .into_iter()
            .map(|a| AppTraffic { bytes_in: (a.bytes_in as f64 / elapsed) as u64, bytes_out: (a.bytes_out as f64 / elapsed) as u64, ..a })
            .collect()
    });
    NetworkLive { down, up, interfaces, apps }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkHistory {
    pub series: Vec<TrafficPoint>,
    pub apps: Vec<AppTraffic>,
}

/// Recorded traffic between `from` and `to` (seconds), bucketed by `bucket` seconds.
#[tauri::command(async)]
pub fn network_history(state: State<AppState>, from: i64, to: i64, bucket: i64) -> Result<NetworkHistory, String> {
    let idx = state.reader.lock().unwrap();
    Ok(NetworkHistory {
        series: idx.traffic_series(from, to, bucket).map_err(err)?,
        apps: idx.top_traffic_apps(from, to, 20).map_err(err)?,
    })
}

/// Servers apps talked to in a period, searchable by app, host, provider, IP or port.
#[tauri::command(async)]
pub fn network_endpoints(state: State<AppState>, from: i64, to: i64, query: String) -> Result<Vec<EndpointRow>, String> {
    state.reader.lock().unwrap().endpoints(from, to, &query, 500).map_err(err)
}

/// The connection log. Each call also keeps 2-second sampling on for a few seconds.
#[tauri::command(async)]
pub fn network_log(state: State<AppState>, filter: LogFilter) -> Result<Vec<LogRow>, String> {
    state.net_fast_until.store(tidyspace_core::index_now() + 6, Relaxed);
    state.reader.lock().unwrap().connection_log(&filter).map_err(err)
}

#[tauri::command(async)]
pub fn clear_network_log(state: State<AppState>) -> Result<usize, String> {
    state.reader.lock().unwrap().clear_connection_log().map_err(err)
}

/// Open connections of one app (by its key), excluding listeners and local traffic.
#[tauri::command(async)]
pub fn network_connections(app_key: String) -> Vec<Connection> {
    let platform = tidyspace_core::current();
    let mut resolver = AppResolver::default();
    let text = platform.nettop(true).unwrap_or_default();
    parse_nettop_connections(&text)
        .into_iter()
        .filter(|(pid, name, _)| resolver.resolve(platform, *pid, name).key == app_key)
        .map(|(_, _, c)| c)
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantRow {
    #[serde(flatten)]
    pub grant: Grant,
    /// Last time this app used the camera/microphone, when this is one of those.
    pub last_used: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRow {
    #[serde(flatten)]
    pub event: PermissionEvent,
    pub service_label: String,
    pub app_name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyOverview {
    /// TCC can be read (Full Disk Access granted).
    pub full_access: bool,
    pub grants: Vec<GrantRow>,
    pub events: Vec<EventRow>,
    pub camera_on: bool,
    pub mic_on: bool,
    /// macOS lets TidySpace see the cameras (needs camera access).
    pub cameras_visible: bool,
    pub in_use: Vec<SensorUse>,
    /// Where this running copy of TidySpace lives: macOS grants access per copy.
    pub app_path: String,
    /// The background monitor has taken at least one camera/mic reading.
    pub monitoring: bool,
    /// Why the permission list can't be read, when it can't.
    pub access_error: Option<String>,
}

#[tauri::command(async)]
pub fn privacy_overview(state: State<AppState>) -> Result<PrivacyOverview, String> {
    let platform = tidyspace_core::current();
    let home = scanner::home_dir();
    let raw = privacy::read_all_grants(&home);
    let full_access = raw.is_some();
    let access_error = if full_access {
        None
    } else {
        Some(match privacy::read_tcc(&privacy::tcc_paths(&home)[0].0, false) {
            Err(e) => e.to_string(),
            Ok(_) => "unknown".into(),
        })
    };
    let raw = raw.unwrap_or_default();
    let grants = privacy::present(&raw, platform);
    let idx = state.reader.lock().unwrap();
    let key_for = |client: &str| platform.app_path_for_bundle_id(client).map(|p| p.to_string_lossy().into_owned());
    let rows = grants
        .into_iter()
        .map(|g| {
            let sensor = match g.service.as_str() {
                "kTCCServiceCamera" => Some(privacy::Sensor::Camera),
                "kTCCServiceMicrophone" => Some(privacy::Sensor::Microphone),
                _ => None,
            };
            let last_used = sensor.and_then(|s| key_for(&g.client).and_then(|k| idx.last_sensor_use(&k, s).ok().flatten()));
            GrantRow { grant: g, last_used }
        })
        .collect();
    let names: std::collections::HashMap<&str, String> =
        raw.iter().map(|g| (g.client.as_str(), privacy::present(std::slice::from_ref(g), platform)[0].app_name.clone())).collect();
    let events = idx
        .permission_events(50)
        .map_err(err)?
        .into_iter()
        .map(|e| EventRow {
            service_label: privacy::service_info(&e.service).map_or_else(|| e.service.trim_start_matches("kTCCService").to_string(), |s| s.label.to_string()),
            app_name: names.get(e.client.as_str()).cloned().unwrap_or_else(|| e.client.clone()),
            event: e,
        })
        .collect();
    let (reading, in_use) = state.sensors_now.lock().unwrap().clone();
    let app_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.ancestors().find(|a| a.extension().is_some_and(|e| e == "app")).map(|a| a.to_path_buf()))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(PrivacyOverview {
        app_path,
        monitoring: state.sensor_ticks.load(Relaxed) > 0,
        access_error,
        full_access,
        grants: rows,
        events,
        camera_on: reading.camera_on,
        mic_on: reading.mic_on,
        cameras_visible: reading.cameras_visible > 0,
        in_use,
    })
}

#[tauri::command(async)]
pub fn sensor_history(state: State<AppState>, from: i64, to: i64) -> Result<Vec<SensorSession>, String> {
    state.reader.lock().unwrap().sensor_sessions(from, to).map_err(err)
}

/// Revokes one app's permission with `tccutil`. Returns whether it's confirmed gone.
#[tauri::command(async)]
pub fn revoke_permission(service: String, client: String) -> Result<bool, String> {
    privacy::revoke(&service, &client, &scanner::home_dir())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicesOverview {
    pub devices: Vec<DeviceRow>,
    pub events: Vec<DeviceEvent>,
}

/// Every device ever seen, plus attach/detach events between `from` and `to`.
#[tauri::command(async)]
pub fn devices_overview(state: State<AppState>, from: i64, to: i64) -> Result<DevicesOverview, String> {
    let idx = state.reader.lock().unwrap();
    Ok(DevicesOverview { devices: idx.devices().map_err(err)?, events: idx.device_events(from, to, 2000).map_err(err)? })
}

/// Deletes recorded network, privacy-usage and device history (not scans or cleanups).
#[tauri::command(async)]
pub fn clear_history(state: State<AppState>) -> Result<(), String> {
    state.reader.lock().unwrap().clear_history().map_err(err)
}

/// Sends a sample notification so the user can see (and allow) them.
#[tauri::command]
pub fn test_notification(app: AppHandle) {
    crate::shell::notify(&app, |_| true, "TidySpace notifications are on", "You'll see alerts like this one.");
}

/// The camera found on the USB bus, if any: lets the camera test tell "no camera" apart
/// from "camera present but macOS isn't providing it".
#[tauri::command(async)]
pub fn camera_hardware() -> Option<String> {
    tidyspace_core::current()
        .devices(tidyspace_core::devices::DeviceKind::Usb)?
        .into_iter()
        .find(|d| {
            let n = d.name.to_lowercase();
            n.contains("camera") || n.contains("facetime") || n.contains("webcam")
        })
        .map(|d| d.name)
}

/// Restarts macOS's camera services (they relaunch on demand). macOS asks the user for an
/// administrator password in its own dialog; nothing else is run.
#[tauri::command(async)]
pub fn restart_camera_service() -> Result<(), String> {
    let script = r#"do shell script "/usr/bin/killall VDCAssistant AppleCameraAssistant 2>/dev/null; exit 0" with administrator privileges"#;
    let out = std::process::Command::new("/usr/bin/osascript").args(["-e", script]).output().map_err(err)?;
    if out.status.success() {
        Ok(())
    } else if String::from_utf8_lossy(&out.stderr).contains("-128") {
        Err("Cancelled".into())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Battery, startup disk and display readings (takes about half a second).
#[tauri::command(async)]
pub fn hardware_report() -> tidyspace_core::hardware::HardwareReport {
    tidyspace_core::current().hardware_report()
}

#[tauri::command]
pub fn full_disk_access() -> bool {
    tidyspace_core::current().has_full_disk_access()
}

/// True once if "Scan Now" was chosen in the menu bar since the last call.
#[tauri::command]
pub fn take_pending_scan(state: State<AppState>) -> bool {
    state.pending_scan.swap(false, Relaxed)
}

/// Opens the Trash in Finder (emptying it is left to the user).
#[tauri::command]
pub fn open_trash() -> Result<(), String> {
    std::process::Command::new("/usr/bin/open").arg(scanner::home_dir().join(".Trash")).spawn().map_err(err)?;
    Ok(())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ScanEvent {
    Progress { files: u64, dirs: u64, bytes: u64, current: String },
    Done { summary: Option<ScanSummary> },
    Cancelled,
    Failed { message: String },
}

/// Starts a background scan and streams progress to `on_event` every 250 ms.
#[tauri::command]
pub fn start_scan(app: AppHandle, state: State<AppState>, on_event: Channel<ScanEvent>) -> Result<(), String> {
    let cancel = {
        let mut slot = state.scan_cancel.lock().unwrap();
        if slot.is_some() {
            return Err("A scan is already running".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *slot = Some(cancel.clone());
        cancel
    };
    let db_path = state.db_path.clone();

    std::thread::Builder::new()
        .name("scan".into())
        .spawn(move || {
            let progress = Progress::default();
            let done = AtomicBool::new(false);
            let result = std::thread::scope(|s| {
                s.spawn(|| {
                    while !done.load(Relaxed) {
                        let current = progress.current.lock().unwrap().to_string_lossy().into_owned();
                        let _ = on_event.send(ScanEvent::Progress {
                            files: progress.files.load(Relaxed),
                            dirs: progress.dirs.load(Relaxed),
                            bytes: progress.bytes.load(Relaxed),
                            current,
                        });
                        std::thread::sleep(Duration::from_millis(250));
                    }
                });
                let result = run_scan(&db_path, &progress, &cancel);
                done.store(true, Relaxed);
                result
            });
            let event = match result {
                Ok(Some(summary)) => ScanEvent::Done { summary: Some(summary) },
                Ok(None) => ScanEvent::Cancelled,
                Err(message) => ScanEvent::Failed { message },
            };
            *app.state::<AppState>().scan_cancel.lock().unwrap() = None;
            let _ = on_event.send(event);
        })
        .map_err(err)?;
    Ok(())
}

fn run_scan(db_path: &std::path::Path, progress: &Progress, cancel: &AtomicBool) -> Result<Option<ScanSummary>, String> {
    let home = scanner::home_dir();
    let opts = ScanOptions { roots: scanner::default_roots(&home), file_record_min: FILE_RECORD_MIN };
    let volume = tidyspace_core::current().volume_info(&home).ok();
    let mut writer = Index::open(db_path).map_err(err)?;
    writer.scan(&opts, &Classifier::new(&home), volume, progress, cancel).map_err(err)
}

#[tauri::command]
pub fn cancel_scan(state: State<AppState>) {
    if let Some(cancel) = state.scan_cancel.lock().unwrap().as_ref() {
        cancel.store(true, Relaxed);
    }
}

/// Opens a Finder window with the item selected.
#[tauri::command]
pub fn reveal_in_finder(path: String) -> Result<(), String> {
    std::process::Command::new("/usr/bin/open").arg("-R").arg(&path).spawn().map_err(err)?;
    Ok(())
}

/// Opens System Settings at Privacy & Security → Full Disk Access.
#[tauri::command]
pub fn open_full_disk_access() -> Result<(), String> {
    std::process::Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
        .spawn()
        .map_err(err)?;
    Ok(())
}

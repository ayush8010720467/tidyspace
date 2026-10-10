//! The app around the window: menu bar item, window lifecycle, background monitor.
//!
//! Closing the window destroys it (unloading WebKit) while TidySpace keeps running in
//! the menu bar, which is what keeps idle memory low.

use crate::commands::AppState;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, WebviewWindowBuilder, Wry};
use tidyspace_core::memory::Pressure;
use tidyspace_core::network::{
    identify, parse_nettop_apps, parse_nettop_connections, reverse_dns, AppTraffic, ConnectionTracker, EndpointSampler,
    TrafficSampler,
};
use tidyspace_core::privacy::{self, SensorUse, SensorWatcher};

const TRAY_ID: &str = "main";

pub struct TrayState {
    status: MenuItem<Wry>,
}

/// Shows the main window, creating it if it was closed, and brings back the Dock icon.
pub fn show_main(app: &AppHandle) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Regular)?;
    if let Some(w) = app.get_webview_window("main") {
        w.show()?;
        w.unminimize()?;
        w.set_focus()?;
    } else {
        let config = app.config().app.windows.first().cloned().expect("a window is configured");
        WebviewWindowBuilder::from_config(app, &config)?.build()?.set_focus()?;
    }
    Ok(())
}

/// No window left: live in the menu bar only (no Dock icon).
pub fn on_last_window_closed(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

pub fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", "TidySpace", false, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "open", "Open TidySpace", true, None::<&str>)?,
            &MenuItem::with_id(app, "scan", "Scan Now", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit TidySpace", true, Some("CmdOrCtrl+Q"))?,
        ],
    )?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template@2x.png"))?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .icon_as_template(true)
        .tooltip("TidySpace")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => {
                let _ = show_main(app);
            }
            "scan" => {
                // The window picks this up when it loads (or right away if it's open).
                app.state::<AppState>().pending_scan.store(true, Relaxed);
                let _ = show_main(app);
                let _ = tauri::Emitter::emit(app, "pending-scan", ());
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    app.manage(TrayState { status });
    refresh_tray(app);
    Ok(())
}

/// Updates the menu bar text and the status line: free space and memory pressure.
pub fn refresh_tray(app: &AppHandle) {
    let platform = tidyspace_core::current();
    let free = platform
        .volume_info(&tidyspace_core::scanner::home_dir())
        .ok()
        .map(|v| format_gb(v.available + v.purgeable));
    let pressure = platform.system_memory().map(|m| match m.pressure {
        Pressure::Normal => "Memory: normal",
        Pressure::Warning => "Memory: under pressure",
        Pressure::Critical => "Memory: critically low",
    });
    let show_title = app.state::<AppState>().reader.lock().unwrap().settings().is_ok_and(|s| s.menu_bar_free_space);

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_title(if show_title { free.as_deref() } else { None });
    }
    if let Some(t) = app.try_state::<TrayState>() {
        let line = match (&free, pressure) {
            (Some(f), Some(p)) => format!("{f} free · {p}"),
            (Some(f), None) => format!("{f} free"),
            _ => "TidySpace".into(),
        };
        let _ = t.status.set_text(line);
    }
}

fn format_gb(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 100.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

/// Background work on a 1 s tick. Every job is cheap; the expensive ones run rarely:
/// - 2 s: camera/microphone sessions
/// - 3 s: which app is in front (for "not used lately")
/// - 30 s: menu bar text
/// - 60 s: per-app network traffic into hourly history (one `nettop`, ~70 ms);
///   permission changes from TCC (needs Full Disk Access)
/// - daily: prune history past the retention setting
pub fn spawn_monitor(app: AppHandle) {
    std::thread::Builder::new()
        .name("monitor".into())
        .spawn(move || {
            let platform = tidyspace_core::current();
            let mut traffic = TrafficSampler::default();
            let mut endpoints = EndpointSampler::default();
            let mut log = ConnectionTracker::default();
            spawn_name_resolver(app.clone());
            let mut sensors = SensorWatcher::default();
            if let Ok(idx) = app.state::<AppState>().reader.lock() {
                let _ = idx.close_stale_sessions(tidyspace_core::index_now());
            }
            // Deltas that couldn't be saved (database busy during a scan) wait for the next try.
            let mut unsaved: Vec<AppTraffic> = Vec::new();
            let mut tick: u64 = 0;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                tick += 1;
                let now = tidyspace_core::index_now();
                let state = app.state::<AppState>();

                if tick.is_multiple_of(2) {
                    let reading = platform.sensors();
                    state.sensor_ticks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let candidates = if reading.camera_on { camera_candidates(platform, &state) } else { Vec::new() };
                    let (started, ended) = sensors.update(&reading, platform, &candidates, now);
                    if !started.is_empty() || !ended.is_empty() {
                        if let Ok(idx) = state.reader.lock() {
                            for u in &started {
                                let _ = idx.sensor_started(u, now);
                            }
                            for (u, _) in &ended {
                                let _ = idx.sensor_ended(u, now);
                            }
                        }
                    }
                    let mut slot = state.sensors_now.lock().unwrap();
                    let mut in_use: Vec<SensorUse> = slot.1.iter().filter(|u| !ended.iter().any(|(e, _)| e == *u)).cloned().collect();
                    in_use.extend(started);
                    *slot = (reading, in_use);
                }
                if tick.is_multiple_of(3) {
                    state.sampler.lock().unwrap().note_frontmost(platform, now);
                }
                if tick == 3 || tick.is_multiple_of(60) {
                    if let Some(raw) = privacy::read_all_grants(&tidyspace_core::scanner::home_dir()) {
                        if let Ok(mut idx) = state.reader.lock() {
                            let _ = idx.sync_permissions(&raw, now);
                        }
                        *state.grants.lock().unwrap() = Some(raw);
                    }
                }
                if tick.is_multiple_of(30) {
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || refresh_tray(&handle));
                }
                // Connections: every 2 s while someone is looking at the log, else every minute.
                let watching = now < state.net_fast_until.load(std::sync::atomic::Ordering::Relaxed);
                if tick == 2 || tick.is_multiple_of(60) || (watching && tick.is_multiple_of(2)) {
                    if let Some(text) = platform.nettop(true) {
                        let conns = parse_nettop_connections(&text);
                        let deltas = endpoints.sample(platform, &conns);
                        if let Ok(idx) = state.reader.lock() {
                            let _ = log.record(&idx, platform, &conns, now);
                            if !deltas.is_empty() {
                                let _ = idx.add_endpoints(now, &deltas);
                            }
                        }
                    }
                }
                if tick == 2 || tick.is_multiple_of(60) {
                    if let Some(csv) = platform.nettop(false) {
                        unsaved = merge_traffic(unsaved, traffic.sample(platform, &parse_nettop_apps(&csv)));
                        if !unsaved.is_empty() {
                            let saved = state.reader.try_lock().ok().and_then(|idx| idx.add_traffic(now, &unsaved).ok());
                            if saved.is_some() {
                                unsaved.clear();
                            }
                        }
                    }
                }
                if tick.is_multiple_of(86_400) || tick == 120 {
                    if let Ok(idx) = state.reader.lock() {
                        let days = idx.settings().map_or(90, |s| s.history_days);
                        let _ = idx.prune_traffic(now - days * 86_400);
                        let _ = idx.prune_privacy(now - days * 86_400);
                    }
                }
            }
        })
        .expect("spawn monitor thread");
}

/// Names server addresses with reverse DNS, slowly (10 every 15 s) and off the monitor
/// thread, since a lookup can block for seconds. Results are cached in the database.
fn spawn_name_resolver(app: AppHandle) {
    std::thread::Builder::new()
        .name("resolver".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(15));
            let state = app.state::<AppState>();
            let ips = state.reader.lock().ok().and_then(|idx| idx.unresolved_ips(10).ok()).unwrap_or_default();
            for ip in ips {
                let host = reverse_dns(&ip);
                if let Ok(idx) = state.reader.lock() {
                    let _ = idx.set_hostname(&ip, host.as_deref(), tidyspace_core::index_now());
                }
            }
        })
        .expect("spawn resolver thread");
}

/// Apps allowed to use the camera, the frontmost one first: who probably turned it on.
fn camera_candidates(platform: &dyn tidyspace_core::PlatformApi, state: &AppState) -> Vec<(String, String)> {
    let grants = state.grants.lock().unwrap().clone().unwrap_or_default();
    let allowed: Vec<(String, String)> = grants
        .iter()
        .filter(|g| g.service == "kTCCServiceCamera" && g.auth_value == 2 && g.client_type == 0)
        .filter_map(|g| {
            let path = platform.app_path_for_bundle_id(&g.client)?;
            let name = path.file_stem()?.to_string_lossy().into_owned();
            Some((path.to_string_lossy().into_owned(), name))
        })
        .collect();
    let front = platform.frontmost_pid().map(|pid| identify(platform, pid, "").key);
    // Only apps that are running can be using it.
    let running: std::collections::HashSet<String> = platform
        .all_pids()
        .into_iter()
        .filter_map(|pid| platform.process_path(pid))
        .filter_map(|p| tidyspace_core::memory::owning_bundle(&p))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let mut out: Vec<(String, String)> = allowed.into_iter().filter(|(k, _)| running.contains(k)).collect();
    out.sort_by_key(|(k, _)| Some(k) != front.as_ref());
    out
}

fn merge_traffic(mut into: Vec<AppTraffic>, add: Vec<AppTraffic>) -> Vec<AppTraffic> {
    for a in add {
        match into.iter_mut().find(|x| x.key == a.key) {
            Some(x) => {
                x.bytes_in += a.bytes_in;
                x.bytes_out += a.bytes_out;
            }
            None => into.push(a),
        }
    }
    into
}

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

/// Every 3 s, notes which app is in front (for "not used lately"); every 30 s,
/// refreshes the menu bar. Cheap: one AppKit call, then a statfs and a sysctl.
pub fn spawn_monitor(app: AppHandle) {
    std::thread::Builder::new()
        .name("monitor".into())
        .spawn(move || {
            let mut tick = 0u32;
            loop {
                std::thread::sleep(Duration::from_secs(3));
                let now = tidyspace_core::index_now();
                app.state::<AppState>().sampler.lock().unwrap().note_frontmost(tidyspace_core::current(), now);
                tick += 1;
                if tick.is_multiple_of(10) {
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || refresh_tray(&handle));
                }
            }
        })
        .expect("spawn monitor thread");
}

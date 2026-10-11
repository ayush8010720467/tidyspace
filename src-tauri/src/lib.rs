mod commands;
mod shell;

use commands::AppState;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use tauri::{Manager, RunEvent, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // `--background`: start in the menu bar only (used for login launches and measuring).
    let background = std::env::args().any(|a| a == "--background");

    let app = tauri::Builder::default()
        // A second launch (Dock, Spotlight, a newer build) hands over to the running app.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let _ = shell::show_main(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let db_path = dir.join("index.db");
            let reader = tidyspace_core::Index::open(&db_path)?;
            app.manage(AppState {
                db_path,
                reader: Mutex::new(reader),
                scan_cancel: Mutex::new(None),
                rules: tidyspace_core::rules::builtin(),
                dupe_cancel: Mutex::new(None),
                sampler: Mutex::new(Default::default()),
                pending_scan: AtomicBool::new(false),
                net_live: Mutex::new(Default::default()),
                grants: Mutex::new(None),
                sensors_now: Mutex::new(Default::default()),
                sensor_ticks: Default::default(),
                net_fast_until: Default::default(),
            });
            shell::create_tray(app.handle())?;
            if background {
                shell::on_last_window_closed(app.handle());
            } else {
                shell::show_main(app.handle())?;
            }
            shell::spawn_monitor(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                let app = window.app_handle();
                if app.webview_windows().is_empty() {
                    shell::on_last_window_closed(app);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::volume_info,
            commands::latest_scan,
            commands::dir_children,
            commands::cleanup_candidates,
            commands::suggestions,
            commands::move_to_trash,
            commands::cleanup_history,
            commands::undo_cleanup,
            commands::open_trash,
            commands::find_duplicates,
            commands::cancel_duplicates,
            commands::replace_with_clones,
            commands::start_scan,
            commands::cancel_scan,
            commands::reveal_in_finder,
            commands::open_full_disk_access,
            commands::memory_snapshot,
            commands::quit_app,
            commands::launch_items,
            commands::open_login_items,
            commands::get_settings,
            commands::set_settings,
            commands::full_disk_access,
            commands::take_pending_scan,
            commands::hardware_report,
            commands::open_privacy_settings,
            commands::network_live,
            commands::network_history,
            commands::network_connections,
            commands::network_endpoints,
            commands::network_log,
            commands::clear_network_log,
            commands::devices_overview,
            commands::clear_history,
            commands::test_notification,
            commands::camera_hardware,
            commands::restart_camera_service,
            commands::privacy_overview,
            commands::sensor_history,
            commands::revoke_permission,
        ])
        .build(tauri::generate_context!())
        .expect("error while building TidySpace");

    app.run(|app, event| match event {
        // Closing the last window: stay in the menu bar unless the user turned that off.
        RunEvent::ExitRequested { api, code: None, .. } => {
            let keep = app.state::<AppState>().reader.lock().unwrap().settings().map_or(true, |s| s.keep_in_menu_bar);
            if keep {
                api.prevent_exit();
            }
        }
        // Clicking the Dock icon with no window open.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { has_visible_windows: false, .. } => {
            let _ = shell::show_main(app);
        }
        _ => {}
    });
}

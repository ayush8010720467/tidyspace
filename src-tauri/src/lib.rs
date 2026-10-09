mod commands;

use commands::AppState;
use std::sync::Mutex;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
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
            });
            Ok(())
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running TidySpace");
}

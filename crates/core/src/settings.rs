//! User preferences, stored as one JSON row in the index database.

use crate::index::Index;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

pub(crate) const SETTINGS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Show free disk space next to the menu bar icon.
    pub menu_bar_free_space: bool,
    /// Closing the window keeps TidySpace running in the menu bar.
    pub keep_in_menu_bar: bool,
    /// Default "not used in" period for suggestions, in days.
    pub stale_days: i64,
    /// The welcome screen has been completed.
    pub onboarded: bool,
    /// How long network, privacy and device history is kept, in days.
    pub history_days: i64,
    /// Master switch for macOS notifications.
    pub notifications: bool,
    /// A device TidySpace has never seen is connected.
    pub notify_new_device: bool,
    /// An app gains a sensitive permission (camera, microphone, screen, accessibility…).
    pub notify_permission_granted: bool,
    /// The camera or microphone turns on.
    pub notify_sensor_on: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            menu_bar_free_space: true,
            keep_in_menu_bar: true,
            stale_days: 180,
            onboarded: false,
            history_days: 90,
            notifications: true,
            notify_new_device: true,
            notify_permission_granted: true,
            notify_sensor_on: true,
        }
    }
}

impl Index {
    pub fn settings(&self) -> rusqlite::Result<Settings> {
        let json: Option<String> =
            self.conn.query_row("SELECT value FROM settings WHERE key = 'settings'", [], |r| r.get(0)).optional()?;
        // Unknown or missing fields fall back to defaults, so old rows keep working.
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    pub fn save_settings(&self, s: &Settings) -> rusqlite::Result<()> {
        let json = serde_json::to_string(s).expect("settings serialize");
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('settings', ?1) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [json],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_defaults() {
        let idx = Index::open_in_memory().unwrap();
        assert_eq!(idx.settings().unwrap(), Settings::default());
        let s = Settings { stale_days: 90, onboarded: true, ..Default::default() };
        idx.save_settings(&s).unwrap();
        assert_eq!(idx.settings().unwrap(), s);
        // A row from an older version with fewer fields still loads.
        idx.conn.execute("UPDATE settings SET value = '{\"staleDays\":365}'", []).unwrap();
        assert_eq!(idx.settings().unwrap().stale_days, 365);
        assert!(idx.settings().unwrap().keep_in_menu_bar);
    }
}

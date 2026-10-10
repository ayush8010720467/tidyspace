//! Hardware attachment tracker: what's connected, and when it was attached or removed.
//!
//! Each kind of device is read by polling (cheap system calls). A tracker turns readings
//! into attach/detach events, ignoring momentary drop-outs, and stores them.

use crate::index::Index;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(crate) const DEVICES_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS devices (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    vendor TEXT,
    details TEXT NOT NULL,
    built_in INTEGER NOT NULL,
    first_seen INTEGER NOT NULL,
    last_seen INTEGER NOT NULL,
    times_connected INTEGER NOT NULL,
    connected INTEGER NOT NULL,
    -- Already connected the first time TidySpace looked: its attach time is unknown.
    initial INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS device_events (
    id INTEGER PRIMARY KEY,
    device_id INTEGER NOT NULL,
    at INTEGER NOT NULL,
    event TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS device_events_at ON device_events (at);
";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    Usb,
    Bluetooth,
    Display,
    Storage,
    Audio,
    Network,
    Power,
}

impl DeviceKind {
    pub const ALL: [DeviceKind; 7] = [
        DeviceKind::Usb,
        DeviceKind::Bluetooth,
        DeviceKind::Display,
        DeviceKind::Storage,
        DeviceKind::Audio,
        DeviceKind::Network,
        DeviceKind::Power,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            DeviceKind::Usb => "usb",
            DeviceKind::Bluetooth => "bluetooth",
            DeviceKind::Display => "display",
            DeviceKind::Storage => "storage",
            DeviceKind::Audio => "audio",
            DeviceKind::Network => "network",
            DeviceKind::Power => "power",
        }
    }

    fn parse(s: &str) -> DeviceKind {
        Self::ALL.into_iter().find(|k| k.as_str() == s).unwrap_or(DeviceKind::Usb)
    }

    /// Readings in a row a device must be missing before it counts as removed.
    /// Fast-polled kinds wait for two, so a wiggling cable isn't a removal.
    pub fn misses_to_detach(self) -> u32 {
        match self {
            DeviceKind::Bluetooth | DeviceKind::Power => 1,
            _ => 2,
        }
    }
}

/// One connected device, as a reading reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub kind: DeviceKind,
    /// Stable identity across connections, e.g. `usb:1452:33331:SERIAL`.
    pub key: String,
    pub name: String,
    pub vendor: Option<String>,
    /// Extra facts for the UI ("USB 3, 5 Gb/s", "exFAT, 64 GB", "Headphones").
    pub details: String,
    pub built_in: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Seen for the first time ever (worth a "new device" alert).
    New(Device),
    Attached(Device),
    Detached(Device),
}

/// Diffs successive readings of each kind.
#[derive(Default)]
pub struct DeviceTracker {
    present: HashMap<String, (Device, u32)>,
    initialized: std::collections::HashSet<DeviceKind>,
}

impl DeviceTracker {
    /// Applies one reading of `kind` and records it. The first reading of each kind
    /// only establishes what's already connected.
    pub fn update(&mut self, idx: &Index, kind: DeviceKind, reading: Vec<Device>, now: i64) -> rusqlite::Result<Vec<Change>> {
        let initial = self.initialized.insert(kind);
        let mut changes = Vec::new();
        let seen: std::collections::HashSet<String> = reading.iter().map(|d| d.key.clone()).collect();

        for d in reading {
            match self.present.get_mut(&d.key) {
                Some((_, misses)) => *misses = 0,
                None => {
                    let new_key = idx.device_connected(&d, now, initial)?;
                    if !initial {
                        changes.push(if new_key { Change::New(d.clone()) } else { Change::Attached(d.clone()) });
                    }
                    self.present.insert(d.key.clone(), (d, 0));
                }
            }
        }
        idx.devices_touch(seen.iter(), now)?;

        let mut gone = Vec::new();
        for (key, (d, misses)) in self.present.iter_mut() {
            if d.kind == kind && !seen.contains(key) {
                *misses += 1;
                if *misses >= kind.misses_to_detach() {
                    gone.push(key.clone());
                }
            }
        }
        for key in gone {
            if let Some((d, _)) = self.present.remove(&key) {
                idx.device_disconnected(&d.key, now)?;
                changes.push(Change::Detached(d));
            }
        }
        Ok(changes)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRow {
    pub id: i64,
    pub kind: DeviceKind,
    pub key: String,
    pub name: String,
    pub vendor: Option<String>,
    pub details: String,
    pub built_in: bool,
    pub first_seen: i64,
    pub last_seen: i64,
    pub times_connected: i64,
    pub connected: bool,
    pub initial: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEvent {
    pub id: i64,
    pub device_id: i64,
    pub at: i64,
    /// "attached", "detached", or "present" (already connected when tracking began).
    pub event: String,
    pub kind: DeviceKind,
    pub name: String,
    pub built_in: bool,
}

impl Index {
    /// Marks a device connected. Returns whether its key had never been seen before.
    fn device_connected(&self, d: &Device, now: i64, initial: bool) -> rusqlite::Result<bool> {
        let existing: Option<i64> = self.conn.query_row("SELECT id FROM devices WHERE key = ?1", [&d.key], |r| r.get(0)).optional()?;
        let id = match existing {
            Some(id) => {
                self.conn.execute(
                    "UPDATE devices SET name = ?2, vendor = ?3, details = ?4, built_in = ?5, last_seen = ?6, connected = 1,
                         times_connected = times_connected + ?7 WHERE id = ?1",
                    params![id, d.name, d.vendor, d.details, d.built_in, now, !initial as i64],
                )?;
                id
            }
            None => {
                self.conn.execute(
                    "INSERT INTO devices (kind, key, name, vendor, details, built_in, first_seen, last_seen, times_connected, connected, initial)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, 1, 1, ?8)",
                    params![d.kind.as_str(), d.key, d.name, d.vendor, d.details, d.built_in, now, initial],
                )?;
                self.conn.last_insert_rowid()
            }
        };
        self.conn.execute(
            "INSERT INTO device_events (device_id, at, event) VALUES (?1, ?2, ?3)",
            params![id, now, if initial { "present" } else { "attached" }],
        )?;
        Ok(existing.is_none())
    }

    fn devices_touch<'a>(&self, keys: impl Iterator<Item = &'a String>, now: i64) -> rusqlite::Result<()> {
        let mut stmt = self.conn.prepare("UPDATE devices SET last_seen = ?2 WHERE key = ?1")?;
        for k in keys {
            stmt.execute(params![k, now])?;
        }
        Ok(())
    }

    fn device_disconnected(&self, key: &str, now: i64) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE devices SET connected = 0 WHERE key = ?1", [key])?;
        self.conn.execute(
            "INSERT INTO device_events (device_id, at, event) SELECT id, ?2, 'detached' FROM devices WHERE key = ?1",
            params![key, now],
        )?;
        Ok(())
    }

    /// TidySpace restarted: nothing is known to be connected until the first readings.
    pub fn devices_reset_connected(&self) -> rusqlite::Result<usize> {
        self.conn.execute("UPDATE devices SET connected = 0", [])
    }

    pub fn devices(&self) -> rusqlite::Result<Vec<DeviceRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, key, name, vendor, details, built_in, first_seen, last_seen, times_connected, connected, initial
             FROM devices ORDER BY connected DESC, last_seen DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DeviceRow {
                id: r.get(0)?,
                kind: DeviceKind::parse(&r.get::<_, String>(1)?),
                key: r.get(2)?,
                name: r.get(3)?,
                vendor: r.get(4)?,
                details: r.get(5)?,
                built_in: r.get(6)?,
                first_seen: r.get(7)?,
                last_seen: r.get(8)?,
                times_connected: r.get(9)?,
                connected: r.get(10)?,
                initial: r.get(11)?,
            })
        })?;
        rows.collect()
    }

    pub fn device_events(&self, from: i64, to: i64, limit: usize) -> rusqlite::Result<Vec<DeviceEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.id, e.device_id, e.at, e.event, d.kind, d.name, d.built_in FROM device_events e
             JOIN devices d ON d.id = e.device_id WHERE e.at >= ?1 AND e.at < ?2 ORDER BY e.at DESC, e.id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![from, to, limit], |r| {
            Ok(DeviceEvent {
                id: r.get(0)?,
                device_id: r.get(1)?,
                at: r.get(2)?,
                event: r.get(3)?,
                kind: DeviceKind::parse(&r.get::<_, String>(4)?),
                name: r.get(5)?,
                built_in: r.get(6)?,
            })
        })?;
        rows.collect()
    }

    pub fn prune_devices(&self, before: i64) -> rusqlite::Result<usize> {
        self.conn.execute("DELETE FROM device_events WHERE at < ?1 AND event != 'present'", [before])
    }

    /// Clears all recorded history: network, privacy usage, devices (not cleanups or scans).
    pub fn clear_history(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "DELETE FROM traffic; DELETE FROM endpoints; DELETE FROM connection_log WHERE closed_at IS NOT NULL;
             DELETE FROM sensor_sessions WHERE ended_at IS NOT NULL; DELETE FROM permission_events WHERE imported = 0;
             DELETE FROM device_events; DELETE FROM devices WHERE connected = 0;",
        )
    }
}

/// Parses `system_profiler SPBluetoothDataType -json`: connected devices only.
pub fn parse_bluetooth(json: &str) -> Vec<Device> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let Some(list) = v["SPBluetoothDataType"][0]["device_connected"].as_array() else { return Vec::new() };
    list.iter()
        .filter_map(|entry| {
            let (name, info) = entry.as_object()?.iter().next()?;
            let address = info["device_address"].as_str().unwrap_or(name);
            let kind = info["device_minorType"].as_str().unwrap_or("");
            let battery = ["device_batteryLevelMain", "device_batteryLevelLeft", "device_batteryLevelRight", "device_batteryLevel"]
                .iter()
                .find_map(|k| info[*k].as_str());
            let details = match (kind.is_empty(), battery) {
                (false, Some(b)) => format!("{kind} · battery {b}"),
                (false, None) => kind.to_string(),
                (true, Some(b)) => format!("battery {b}"),
                (true, None) => String::new(),
            };
            Some(Device {
                kind: DeviceKind::Bluetooth,
                key: format!("bt:{}", address.to_lowercase()),
                name: name.clone(),
                vendor: None,
                details,
                built_in: false,
            })
        })
        .collect()
}

/// `networksetup -listallhardwareports` → device name ("en5") → port name ("iPhone USB").
pub fn parse_hardware_ports(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut port: Option<String> = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("Hardware Port: ") {
            port = Some(p.trim().to_string());
        } else if let (Some(dev), Some(p)) = (line.strip_prefix("Device: "), port.take()) {
            out.insert(dev.trim().to_string(), p);
        }
    }
    out
}

/// Ports that are part of the Mac itself rather than something plugged in.
pub fn is_builtin_port(port: &str) -> bool {
    // "Ethernet" alone is a desktop Mac's own port; adapters have longer names.
    matches!(port, "Wi-Fi" | "Bluetooth PAN" | "Ethernet") || port.starts_with("Thunderbolt")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(kind: DeviceKind, key: &str) -> Device {
        Device { kind, key: key.into(), name: key.into(), vendor: None, details: String::new(), built_in: false }
    }

    #[test]
    fn tracker_records_present_new_attach_and_debounced_detach() {
        let idx = Index::open_in_memory().unwrap();
        let mut t = DeviceTracker::default();
        let mouse = dev(DeviceKind::Usb, "usb:mouse");
        let stick = dev(DeviceKind::Usb, "usb:stick");

        // First reading: already connected, no alerts.
        assert!(t.update(&idx, DeviceKind::Usb, vec![mouse.clone()], 100).unwrap().is_empty());
        // A never-seen stick is plugged in.
        let c = t.update(&idx, DeviceKind::Usb, vec![mouse.clone(), stick.clone()], 105).unwrap();
        assert_eq!(c, vec![Change::New(stick.clone())]);
        // One missed reading is a wiggle, not a removal.
        assert!(t.update(&idx, DeviceKind::Usb, vec![mouse.clone()], 110).unwrap().is_empty());
        assert!(t.update(&idx, DeviceKind::Usb, vec![mouse.clone(), stick.clone()], 115).unwrap().is_empty());
        // Two in a row: removed.
        t.update(&idx, DeviceKind::Usb, vec![mouse.clone()], 120).unwrap();
        assert_eq!(t.update(&idx, DeviceKind::Usb, vec![mouse.clone()], 125).unwrap(), vec![Change::Detached(stick.clone())]);
        // Back again: a known device, so "attached" rather than "new".
        assert_eq!(t.update(&idx, DeviceKind::Usb, vec![mouse.clone(), stick.clone()], 200).unwrap(), vec![Change::Attached(stick.clone())]);

        let rows = idx.devices().unwrap();
        let s = rows.iter().find(|d| d.key == "usb:stick").unwrap();
        assert_eq!((s.times_connected, s.connected, s.first_seen, s.initial), (2, true, 105, false));
        let m = rows.iter().find(|d| d.key == "usb:mouse").unwrap();
        assert!(m.initial && m.connected);

        let events: Vec<_> = idx.device_events(0, 1000, 50).unwrap().into_iter().map(|e| (e.name, e.event, e.at)).collect();
        assert_eq!(
            events,
            [
                ("usb:stick".into(), "attached".into(), 200),
                ("usb:stick".into(), "detached".into(), 125),
                ("usb:stick".into(), "attached".into(), 105),
                ("usb:mouse".into(), "present".into(), 100),
            ]
        );
    }

    #[test]
    fn kinds_are_tracked_independently() {
        let idx = Index::open_in_memory().unwrap();
        let mut t = DeviceTracker::default();
        t.update(&idx, DeviceKind::Usb, vec![dev(DeviceKind::Usb, "usb:a")], 1).unwrap();
        // A Bluetooth reading doesn't count as the USB device going missing.
        t.update(&idx, DeviceKind::Bluetooth, vec![], 2).unwrap();
        t.update(&idx, DeviceKind::Bluetooth, vec![], 3).unwrap();
        assert!(idx.devices().unwrap()[0].connected);
        // Bluetooth detaches after a single missed (slow) reading.
        t.update(&idx, DeviceKind::Bluetooth, vec![dev(DeviceKind::Bluetooth, "bt:x")], 4).unwrap();
        let c = t.update(&idx, DeviceKind::Bluetooth, vec![], 64).unwrap();
        assert!(matches!(c.as_slice(), [Change::Detached(d)] if d.key == "bt:x"));
    }

    #[test]
    fn parses_bluetooth_and_ports() {
        let json = r#"{"SPBluetoothDataType":[{"device_connected":[
            {"AirPods Pro":{"device_address":"AA:BB:CC:DD:EE:FF","device_minorType":"Headphones","device_batteryLevelLeft":"80%"}},
            {"Keyboard":{"device_address":"11:22:33:44:55:66"}}],
          "device_not_connected":[{"Mouse":{"device_address":"99:88"}}]}]}"#;
        let d = parse_bluetooth(json);
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].key.as_str(), d[0].name.as_str(), d[0].details.as_str()), ("bt:aa:bb:cc:dd:ee:ff", "AirPods Pro", "Headphones · battery 80%"));
        assert_eq!(d[1].details, "");
        assert!(parse_bluetooth("not json").is_empty());

        let ports = parse_hardware_ports("\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: x\n\nHardware Port: iPhone USB\nDevice: en7\n");
        assert_eq!(ports.get("en7").map(String::as_str), Some("iPhone USB"));
        assert!(is_builtin_port("Wi-Fi") && is_builtin_port("Thunderbolt Bridge") && is_builtin_port("Ethernet"));
        assert!(!is_builtin_port("iPhone USB") && !is_builtin_port("USB 10/100/1000 LAN"));
    }
}

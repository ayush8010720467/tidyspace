//! Hardware health readings: battery, disk and displays.
//!
//! Interactive checks (camera, microphone, speakers, pointer, pixels, refresh rate) run
//! in the UI; this module provides what only the system can tell.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Battery {
    pub cycle_count: u32,
    /// Cycles the battery is designed for (Apple: 1000 on recent Macs).
    pub design_cycles: Option<u32>,
    /// Full-charge capacity now vs when new, in mAh.
    pub max_capacity_mah: u32,
    pub design_capacity_mah: u32,
    /// 0-100: how much of its original capacity the battery still holds.
    pub health_percent: f32,
    /// macOS's own verdict: "Good"/"Normal", "Check Battery", "Service Recommended"…
    pub condition: Option<String>,
    pub charge_percent: Option<u32>,
    pub temperature_c: Option<f32>,
    pub is_charging: bool,
    pub on_power: bool,
    pub adapter_watts: Option<u32>,
    pub permanent_failure: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub model: String,
    pub solid_state: bool,
    /// "Verified", "Failing", or "Not Supported".
    pub smart_status: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    pub id: u32,
    pub built_in: bool,
    pub main: bool,
    pub width_px: u32,
    pub height_px: u32,
    /// Current refresh rate in Hz.
    pub refresh_hz: f32,
    /// Highest refresh rate any of its modes offers (120 on ProMotion screens).
    pub max_refresh_hz: f32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareReport {
    pub battery: Option<Battery>,
    pub disk: Option<Disk>,
    pub displays: Vec<Display>,
}

/// Parses the top-level `"Key" = value` lines of `ioreg -rn AppleSmartBattery`.
pub fn parse_ioreg_battery(text: &str) -> Option<Battery> {
    let get = |key: &str| -> Option<&str> {
        text.lines().find_map(|l| {
            let l = l.trim_start_matches([' ', '|']);
            let rest = l.strip_prefix(&format!("\"{key}\" = "))?;
            Some(rest.trim())
        })
    };
    let num = |key: &str| get(key).and_then(|v| v.parse::<i64>().ok());
    let yes = |key: &str| get(key) == Some("Yes");

    let design = num("DesignCapacity")? as u32;
    // On Apple silicon "MaxCapacity" is a percentage; the raw value is always mAh.
    let max = num("AppleRawMaxCapacity").or_else(|| num("NominalChargeCapacity")).or_else(|| num("MaxCapacity"))? as u32;
    if design == 0 {
        return None;
    }
    let current = num("AppleRawCurrentCapacity").or_else(|| num("CurrentCapacity"));
    let watts = text.find("\"AdapterDetails\" = {").and_then(|i| {
        let block = &text[i..text[i..].find('}').map_or(text.len(), |e| i + e)];
        block.split(['{', ',']).find_map(|kv| kv.trim().strip_prefix("\"Watts\"=")?.parse().ok())
    });
    Some(Battery {
        cycle_count: num("CycleCount").unwrap_or(0) as u32,
        design_cycles: num("DesignCycleCount9C").map(|v| v as u32),
        max_capacity_mah: max,
        design_capacity_mah: design,
        health_percent: (max as f32 / design as f32 * 100.0).min(100.0),
        condition: None,
        charge_percent: current.map(|c| ((c as f32 / max.max(1) as f32) * 100.0).round().min(100.0) as u32),
        temperature_c: num("Temperature").map(|t| t as f32 / 100.0),
        is_charging: yes("IsCharging"),
        on_power: yes("ExternalConnected"),
        adapter_watts: watts,
        permanent_failure: num("PermanentFailureStatus").is_some_and(|v| v != 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTEL: &str = r#"+-o AppleSmartBattery  <class AppleSmartBattery>
    {
      "AppleRawCurrentCapacity" = 3994
      "AppleRawMaxCapacity" = 5206
      "MaxCapacity" = 5206
      "CycleCount" = 886
      "DesignCapacity" = 7336
      "Temperature" = 3105
      "IsCharging" = No
      "DesignCycleCount9C" = 1000
      "ExternalConnected" = Yes
      "PermanentFailureStatus" = 0
      "AdapterDetails" = {"Watts"=87,"FamilyCode"=0}
      "BatteryData" = {"CycleCount"=12,"DesignCapacity"=1}
    }"#;

    #[test]
    fn parses_intel_battery() {
        let b = parse_ioreg_battery(INTEL).unwrap();
        assert_eq!(b.cycle_count, 886, "top-level key, not the nested BatteryData one");
        assert_eq!((b.max_capacity_mah, b.design_capacity_mah), (5206, 7336));
        assert!((b.health_percent - 70.97).abs() < 0.05);
        assert_eq!(b.charge_percent, Some(77));
        assert_eq!(b.temperature_c, Some(31.05));
        assert!(b.on_power && !b.is_charging && !b.permanent_failure);
        assert_eq!(b.adapter_watts, Some(87));
        assert_eq!(b.design_cycles, Some(1000));
    }

    #[test]
    fn apple_silicon_uses_raw_capacity_not_percent() {
        let text = r#"      "MaxCapacity" = 100
      "AppleRawMaxCapacity" = 4382
      "DesignCapacity" = 4563
      "CycleCount" = 210"#;
        let b = parse_ioreg_battery(text).unwrap();
        assert_eq!(b.max_capacity_mah, 4382);
        assert!((b.health_percent - 96.03).abs() < 0.05);
    }

    #[test]
    fn desktops_have_no_battery() {
        assert_eq!(parse_ioreg_battery(""), None);
    }
}

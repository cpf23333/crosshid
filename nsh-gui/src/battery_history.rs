//! Small local battery history used for an optional hover estimate.
//!
//! Sampling follows the useful parts of BatteryHub/HaloBattery without copying
//! their code: at most one sample per 30 minutes per pack (charging transitions
//! can be recorded after 60 s), 30-day retention, JSON under the data dir.
//! No chart UI is implemented here; the taskbar only derives a conservative
//! time-left estimate from recent on-battery samples.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const SAMPLE_INTERVAL_SECS: u64 = 30 * 60;
pub const CHARGING_TRANSITION_SECS: u64 = 60;
pub const RETENTION_SECS: u64 = 30 * 24 * 60 * 60;
pub const ESTIMATE_WINDOW_SECS: u64 = 24 * 60 * 60;
pub const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistorySample {
    pub t: u64,
    pub pct: i64,
    #[serde(default)]
    pub charging: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeviceHistory {
    #[serde(default)]
    pub samples: Vec<HistorySample>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HistoryStore {
    #[serde(default = "history_version")]
    pub version: u32,
    #[serde(default)]
    pub devices: BTreeMap<String, DeviceHistory>,
}

fn history_version() -> u32 {
    1
}

pub fn history_path() -> std::path::PathBuf {
    crosshid::settings::data_dir().join("battery-history.json")
}

pub fn load() -> HistoryStore {
    let path = history_path();
    let Ok(bytes) = std::fs::read(&path) else {
        return HistoryStore::default();
    };
    if bytes.len() > MAX_BYTES {
        return HistoryStore::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save(store: &HistoryStore) -> Result<(), String> {
    let path = history_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建历史目录失败: {e}"))?;
    }
    let bytes = serde_json::to_vec(store).map_err(|e| format!("编码历史失败: {e}"))?;
    std::fs::write(&path, bytes).map_err(|e| format!("写入历史失败: {e}"))
}

/// Record a fresh reading. Returns true when a new sample was appended.
/// Invalid percentages and readings for disabled history are ignored.
pub fn record_sample(
    store: &mut HistoryStore,
    pack: &str,
    unix: u64,
    pct: i64,
    charging: bool,
) -> bool {
    if !(0..=100).contains(&pct) {
        return false;
    }
    let entry = store.devices.entry(pack.to_string()).or_default();
    let append = match entry.samples.last() {
        None => true,
        Some(last) => {
            if unix < last.t {
                false
            } else {
                let elapsed = unix - last.t;
                elapsed >= SAMPLE_INTERVAL_SECS
                    || (last.charging != charging && elapsed >= CHARGING_TRANSITION_SECS)
            }
        }
    };
    if append {
        entry.samples.push(HistorySample {
            t: unix,
            pct,
            charging,
        });
    }
    // Retention is always applied, even when no new point was appended.
    let cutoff = unix.saturating_sub(RETENTION_SECS);
    for device in store.devices.values_mut() {
        device.samples.retain(|s| s.t >= cutoff);
    }
    store.devices.retain(|_, device| !device.samples.is_empty());
    enforce_size_cap(store);
    append
}

fn enforce_size_cap(store: &mut HistoryStore) {
    loop {
        let Ok(bytes) = serde_json::to_vec(store) else {
            return;
        };
        if bytes.len() <= MAX_BYTES {
            return;
        }
        let Some((_, device)) = store
            .devices
            .iter_mut()
            .filter(|(_, d)| d.samples.len() > 1)
            .max_by_key(|(_, d)| d.samples.len())
        else {
            return;
        };
        device.samples.remove(0);
    }
}

/// Conservative remaining-time estimate: 4+ recent on-battery samples over at
/// least 2 h with at least a 3 percentage-point drop. Gaps/charging samples
/// are not interpolated. Returns minutes, capped at 7 days.
pub fn estimate_remaining_minutes(store: &HistoryStore, pack: &str, unix: u64) -> Option<i64> {
    let device = store.devices.get(pack)?;
    let recent: Vec<&HistorySample> = device
        .samples
        .iter()
        .filter(|s| !s.charging && s.t <= unix && unix.saturating_sub(s.t) <= ESTIMATE_WINDOW_SECS)
        .collect();
    if recent.len() < 4 {
        return None;
    }
    let first = recent.first()?;
    let last = recent.last()?;
    let span = last.t.checked_sub(first.t)?;
    if span < 2 * 60 * 60 {
        return None;
    }
    let drop = first.pct - last.pct;
    if drop < 3 || last.pct <= 0 {
        return None;
    }
    let rate_per_min = drop as f64 / (span as f64 / 60.0);
    let minutes = (last.pct as f64 / rate_per_min).round();
    if minutes.is_finite() && (1.0..=7.0 * 24.0 * 60.0).contains(&minutes) {
        Some(minutes as i64)
    } else {
        None
    }
}

pub fn eta_text(minutes: i64) -> String {
    if minutes < 60 {
        format!("约 {minutes} 分钟")
    } else if minutes < 24 * 60 {
        format!("约 {} 小时 {} 分钟", minutes / 60, minutes % 60)
    } else {
        let days = minutes / (24 * 60);
        let hours = (minutes % (24 * 60)) / 60;
        if hours > 0 {
            format!("约 {days} 天 {hours} 小时")
        } else {
            format!("约 {days} 天")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_are_throttled_and_charging_transitions_are_recorded() {
        let mut store = HistoryStore::default();
        let t = 1_000_000;
        assert!(record_sample(&mut store, "p", t, 80, false));
        assert!(!record_sample(&mut store, "p", t + 100, 79, false));
        assert!(!record_sample(&mut store, "p", t + 1799, 79, false));
        assert!(record_sample(&mut store, "p", t + 1800, 79, false));
        assert!(!record_sample(&mut store, "p", t + 1810, 79, true));
        assert!(record_sample(&mut store, "p", t + 1870, 79, true));
        assert!(!record_sample(&mut store, "p", t + 1875, 79, true));
        assert!(!record_sample(&mut store, "p", t + 1876, 101, true));
        assert_eq!(store.devices["p"].samples.len(), 3);
        assert!(!store.devices["p"].samples[1].charging);
        assert!(store.devices["p"].samples[2].charging);
    }

    #[test]
    fn retention_prunes_only_old_samples() {
        let mut store = HistoryStore::default();
        let t = 100_000_000;
        assert!(record_sample(&mut store, "p", t, 80, false));
        assert!(record_sample(&mut store, "p", t + 1800, 79, false));
        let fresh = t + 1800 + RETENTION_SECS + 1;
        assert!(record_sample(&mut store, "p", fresh, 78, false));
        assert_eq!(store.devices["p"].samples.len(), 1);
        assert_eq!(store.devices["p"].samples[0].t, fresh);
    }

    #[test]
    fn estimate_needs_enough_recent_on_battery_drop() {
        let mut store = HistoryStore::default();
        // Four samples across 1.5h: not enough span.
        for i in 0..4 {
            assert!(record_sample(
                &mut store,
                "p",
                1000 + i * 1800,
                80 - i as i64,
                false
            ));
        }
        assert_eq!(
            estimate_remaining_minutes(&store, "p", 1000 + 3 * 1800),
            None
        );
        // Five samples across 2h dropping 4 points: 76% at 2 points/hour -> 38h.
        assert!(record_sample(&mut store, "p", 1000 + 4 * 1800, 76, false));
        let estimate = estimate_remaining_minutes(&store, "p", 1000 + 4 * 1800).unwrap();
        assert!((2270..2290).contains(&estimate), "estimate={estimate}");
        assert_eq!(eta_text(2280), "约 1 天 14 小时");
        // Charging samples are excluded from the on-battery trend.
        assert!(record_sample(&mut store, "p", 1000 + 5 * 1800, 40, true));
        assert!(estimate_remaining_minutes(&store, "p", 1000 + 5 * 1800).is_some());
        // A stale old sample set falls out of the 24h window.
        assert_eq!(
            estimate_remaining_minutes(&store, "p", 1000 + 4 * 1800 + ESTIMATE_WINDOW_SECS + 1),
            None
        );
        // A small drop is not treated as a reliable estimate.
        let mut small = HistoryStore::default();
        for i in 0..5 {
            record_sample(
                &mut small,
                "p",
                10_000 + i * 1800,
                80 - (i as i64 / 2),
                false,
            );
        }
        assert_eq!(
            estimate_remaining_minutes(&small, "p", 10_000 + 4 * 1800),
            None
        );
    }

    #[test]
    fn history_json_roundtrips_and_invalid_input_is_ignored() {
        let mut store = HistoryStore::default();
        record_sample(&mut store, "p", 1000, 80, false);
        let bytes = serde_json::to_vec(&store).unwrap();
        let loaded: HistoryStore = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(loaded.devices["p"].samples[0].pct, 80);
        assert_eq!(loaded.version, 0); // serialize default kept; load accepts both
        assert!(!record_sample(&mut store, "p", 1000, -1, false));
        assert!(!record_sample(&mut store, "p", 1000, 150, false));
        assert!(!record_sample(&mut store, "p", 500, 70, false)); // clock rolled back
        assert_eq!(store.devices["p"].samples.len(), 1);
    }
}

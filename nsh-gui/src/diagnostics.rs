use super::*;

pub(crate) const HISTORY_FORECAST_HORIZON_SECS: u64 = 12 * 3600;

/// JSON payload for the device history chart (24h / 7d / 30d + optional
/// conservative 12h projection and ETA text).
pub(crate) fn history_chart_json(
    store: &battery_history::HistoryStore,
    pack: &str,
    range: &str,
    now: u64,
) -> Result<serde_json::Value, String> {
    let pack = pack.trim();
    if pack.is_empty() {
        return Err("缺少设备包 id".into());
    }
    let window_secs = match range.trim() {
        "24h" => battery_history::RANGE_24H_SECS,
        "7d" => battery_history::RANGE_7D_SECS,
        "30d" => battery_history::RANGE_30D_SECS,
        other => return Err(format!("未知历史范围: {other}")),
    };
    let points = battery_history::chart_points(store, pack, now, window_secs);
    let forecast =
        battery_history::forecast_points(store, pack, now, HISTORY_FORECAST_HORIZON_SECS);
    let eta = battery_history::estimate_remaining_minutes(store, pack, now);
    let eta_text = eta.map(battery_history::eta_text);
    let charging_count = points.iter().filter(|s| s.charging).count();
    let min_pct = points.iter().map(|s| s.pct).min();
    let max_pct = points.iter().map(|s| s.pct).max();
    Ok(serde_json::json!({
        "pack": pack,
        "range": range.trim(),
        "window_secs": window_secs,
        "now": now,
        "points": points,
        "forecast": forecast,
        "forecast_horizon_secs": HISTORY_FORECAST_HORIZON_SECS,
        "eta_minutes": eta,
        "eta_text": eta_text,
        "summary": {
            "count": points.len(),
            "charging_count": charging_count,
            "min_pct": min_pct,
            "max_pct": max_pct,
            "first_t": points.first().map(|s| s.t),
            "last_t": points.last().map(|s| s.t),
        },
    }))
}

/// Build a local, user-shareable diagnostics report (no automatic upload).
pub(crate) fn diagnostics_report_text(state: &State) -> String {
    let dir = settings::data_dir();
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut text = String::new();
    let _ = writeln!(text, "CrossHid NSH diagnostics");
    let _ = writeln!(text, "generated_unix: {unix}");
    let _ = writeln!(text, "app_version: {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(
        text,
        "os: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(text, "data_dir: {}", dir.display());
    let _ = writeln!(
        text,
        "privacy: local user-profile paths are replaced; device names/HID products and logs remain, review before sharing."
    );

    let _ = writeln!(text, "\n## Taskbar config (taskbar.toml)");
    let cfg = taskbar_strip::load_config();
    match toml::to_string_pretty(&cfg) {
        Ok(s) => text.push_str(&s),
        Err(e) => {
            let _ = writeln!(text, "(serialize failed: {e})");
        }
    }

    let _ = writeln!(text, "\n## HID interfaces (hidapi scan)");
    match crosshid::hid::scan(None, None) {
        Ok(interfaces) => {
            if interfaces.is_empty() {
                let _ = writeln!(text, "(no HID interfaces reported)");
            }
            for line in interfaces {
                let _ = writeln!(text, "- {line}");
            }
        }
        Err(e) => {
            let _ = writeln!(text, "(HID scan failed: {e})");
        }
    }

    let _ = writeln!(text, "\n## Device packs and current values");
    let values_arc = state.current_values();
    let values = values_arc.lock().unwrap().clone();
    let packs = state.packs.lock().unwrap();
    let history = crate::battery_history::load();
    if packs.is_empty() {
        let _ = writeln!(text, "(no device packs loaded)");
    }
    for loaded in packs.iter() {
        let p = &loaded.pack;
        let _ = writeln!(
            text,
            "- pack {} | {} | version={} | model={} | type={} | readable={} | dir={}",
            p.pack.id,
            p.pack.name,
            p.pack.version.as_deref().unwrap_or("?"),
            p.device.model,
            p.device.r#type.as_deref().unwrap_or("?"),
            p.device.readable,
            loaded.dir
        );
        for (key, cap) in &p.capabilities {
            let unit = cap
                .field
                .as_ref()
                .and_then(|f| f.unit.as_deref())
                .unwrap_or("");
            let value = values
                .get(&format!("{}:{}", p.pack.id, key))
                .map(|v| v.to_string())
                .unwrap_or_else(|| "—".into());
            let _ = writeln!(
                text,
                "  - capability {key}: kind={} channel={} unit={} value={value}",
                cap.kind,
                cap.channel.as_deref().unwrap_or("-"),
                unit
            );
        }
        let count_24h = crate::battery_history::chart_points(
            &history,
            &p.pack.id,
            unix,
            crate::battery_history::RANGE_24H_SECS,
        )
        .len();
        let count_7d = crate::battery_history::chart_points(
            &history,
            &p.pack.id,
            unix,
            crate::battery_history::RANGE_7D_SECS,
        )
        .len();
        let count_30d = crate::battery_history::chart_points(
            &history,
            &p.pack.id,
            unix,
            crate::battery_history::RANGE_30D_SECS,
        )
        .len();
        let eta = crate::battery_history::estimate_remaining_minutes(&history, &p.pack.id, unix);
        let forecast =
            crate::battery_history::forecast_points(&history, &p.pack.id, unix, 12 * 3600)
                .map(|points| {
                    points
                        .last()
                        .map(|p| format!("{} points, last {}% at t={}", points.len(), p.pct, p.t))
                        .unwrap_or_else(|| "empty".into())
                })
                .unwrap_or_else(|| "none".into());
        let _ = writeln!(
            text,
            "  - history: samples_24h={count_24h}, samples_7d={count_7d}, samples_30d={count_30d}, eta_minutes={eta:?}, forecast_12h={forecast}"
        );
    }
    drop(packs);
    drop(values);

    let _ = writeln!(text, "\n## taskbar.log tail (last 32 KiB)");
    match std::fs::read(taskbar_strip::log_path()) {
        Ok(bytes) => {
            let tail = &bytes[bytes.len().saturating_sub(32 * 1024)..];
            text.push_str(&String::from_utf8_lossy(tail));
        }
        Err(e) => {
            let _ = writeln!(text, "(taskbar.log unavailable: {e})");
        }
    }
    redact_diagnostics_text(&text)
}

/// Remove the current Windows user profile/name from the local report.
pub(crate) fn redact_diagnostics_text(input: &str) -> String {
    let mut out = input.to_string();
    if let Ok(profile) = std::env::var("USERPROFILE")
        && !profile.trim().is_empty()
    {
        out = out.replace(&profile, "%USERPROFILE%");
    }
    if let Ok(user) = std::env::var("USERNAME")
        && !user.trim().is_empty()
    {
        out = out.replace(&format!("\\Users\\{user}"), "\\Users\\<user>");
        out = out.replace(&format!("/Users/{user}"), "/Users/<user>");
    }
    out
}

/// Write a local, user-shareable diagnostics report (no automatic upload).
pub(crate) fn write_diagnostics_report(state: &State) -> Result<std::path::PathBuf, String> {
    let dir = settings::data_dir();
    let path = dir.join("diagnostics.txt");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
    std::fs::write(&path, diagnostics_report_text(state))
        .map_err(|e| format!("写入诊断报告失败: {e}"))?;
    Ok(path)
}

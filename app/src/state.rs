//! 小型状态存储：记住"上次手动设置过的可选参数"。
//!
//! 典型用途：T88 的亮度帧需要带**当前灯效编号**，但设备是只写的、
//! 读不到当前灯效，所以只能由我们自己记住上次设过什么。
//!
//! 局限（必须承认）：如果用户是在官方驱动里改的灯效，我们不知道，
//! 下次写亮度仍会覆盖。这一点要在 UI 上提示，不能装作没有。

use std::collections::BTreeMap;
use std::path::PathBuf;

/// 状态文件位置。
///
/// ★ 用 `%APPDATA%`（Roaming），**不能用 `%LOCALAPPDATA%\crosshid`**——
/// 打包安装后 Tauri 把程序装在同一路径（`%LOCALAPPDATA%\crosshid`），
/// 状态文件会和安装目录撞在一起（卸载时可能被一并删掉）。
fn state_path() -> PathBuf {
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("LOCALAPPDATA").map(PathBuf::from))
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join("crosshid").join("state.toml")
}

fn load_all() -> BTreeMap<String, i64> {
    let Ok(text) = std::fs::read_to_string(state_path()) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if let Ok(n) = v.trim().parse::<i64>() {
                out.insert(k.trim().to_string(), n);
            }
        }
    }
    out
}

fn save_all(map: &BTreeMap<String, i64>) {
    let path = state_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = map
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join("\n");
    let _ = std::fs::write(path, text + "\n");
}

/// 读一个记忆值，没有就返回 `default`。
pub fn get(key: &str, default: i64) -> i64 {
    load_all().get(key).copied().unwrap_or(default)
}

/// 读一个记忆值；没有记录时返回 None（用于"是否已经选过"的判断）。
pub fn peek(key: &str) -> Option<i64> {
    load_all().get(key).copied()
}

/// 写入一个记忆值。
pub fn set(key: &str, value: i64) {
    let mut map = load_all();
    map.insert(key.to_string(), value);
    save_all(&map);
}

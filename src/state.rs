//! 小型状态存储：记住"上次手动设置过的参数"和"某个状态槽的最后一帧"。
//!
//! 典型用途：T88 的亮度帧需要带**当前灯效编号**，但设备是只写的、
//! 读不到当前灯效，所以只能由我们自己记住上次设过什么。
//!
//! 两种值：
//! * 整数 —— 单个参数的记忆（`langtu.t88:effect = 6`）
//! * 字符串 —— 状态槽的帧记忆（`langtu.t88:mem:light = "lighting|effect=6|level=3"`），
//!   带引号的走 `get_str` / `set_str`
//!
//! 局限（必须承认）：如果用户是在官方驱动里改的灯效，我们不知道，
//! 下次写亮度仍会覆盖。这一点要在 UI 上提示，不能装作没有。

use std::collections::BTreeMap;
use std::path::PathBuf;

/// 状态文件位置：`<数据目录>/state.toml`（解析规则见 [`crate::settings`]）。
///
/// 默认 `%APPDATA%\crosshid\state.toml`——**不能用 `%LOCALAPPDATA%\crosshid`**，
/// 那是安装目录，卸载时会被一并删掉。数据目录本身可以在 settings.toml 里改。
fn state_path() -> PathBuf {
    crate::settings::state_path()
}

fn load_all() -> BTreeMap<String, String> {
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
            out.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

fn save_all(map: &BTreeMap<String, String>) {
    let path = state_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // 多实例（托盘 + CLI + 设备界面）可能同时写：加锁串行化。
    // 拿不到锁不阻断写入——丢一次记忆比丢整个命令更糟。
    let _lock =
        crate::filelock::FileLock::acquire(&path, std::time::Duration::from_millis(500)).ok();
    let text = map
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join("\n");
    let _ = std::fs::write(path, text + "\n");
}

/// 去掉两端的引号（没引号就原样返回，兼容旧文件里的整数写法）。
fn unquote(v: &str) -> String {
    let t = v.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        let inner = &t[1..t.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut esc = false;
        for c in inner.chars() {
            if esc {
                out.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else {
                out.push(c);
            }
        }
        out
    } else {
        t.to_string()
    }
}

fn quote(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for c in v.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// 读一个记忆值，没有就返回 `default`。
pub fn get(key: &str, default: i64) -> i64 {
    peek(key).unwrap_or(default)
}

/// 读一个记忆值；没有记录时返回 None（用于"是否已经选过"的判断）。
pub fn peek(key: &str) -> Option<i64> {
    load_all()
        .get(key)
        .and_then(|v| unquote(v).parse::<i64>().ok())
}

/// 写入一个记忆值。
pub fn set(key: &str, value: i64) {
    let mut map = load_all();
    map.insert(key.to_string(), value.to_string());
    save_all(&map);
}

/// 读一个字符串记忆值（状态槽的帧记忆用）。
pub fn get_str(key: &str) -> Option<String> {
    load_all().get(key).map(|v| unquote(v))
}

/// 写入一个字符串记忆值。
pub fn set_str(key: &str, value: &str) {
    let mut map = load_all();
    map.insert(key.to_string(), quote(value));
    save_all(&map);
}

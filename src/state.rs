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
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 状态文件位置：`<数据目录>/state.toml`（解析规则见 [`crate::settings`]）。
///
/// 默认 `%APPDATA%\crosshid\state.toml`——**不能用 `%LOCALAPPDATA%\crosshid`**，
/// 那是安装目录，卸载时会被一并删掉。数据目录本身可以在 settings.toml 里改。
fn state_path() -> PathBuf {
    crate::settings::state_path()
}

fn load_all_from(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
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

fn write_all(path: &Path, map: &BTreeMap<String, String>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = map
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(path, text + "\n").map_err(|e| format!("写 {} 失败: {e}", path.display()))
}

/// Acquire the state lock **before** reading, keep it across modify+write, and
/// release it only after the file is durable. This closes the lost-update
/// window between load_all() and save_all() when the tray, CLI and GUI write
/// different keys at the same time.
fn update_all_at<F>(path: &Path, modify: F) -> Result<(), String>
where
    F: FnOnce(&mut BTreeMap<String, String>),
{
    let _lock = crate::filelock::FileLock::acquire(path, Duration::from_secs(2))?;
    let mut map = load_all_from(path);
    modify(&mut map);
    write_all(path, &map)
}

fn update_all<F>(modify: F)
where
    F: FnOnce(&mut BTreeMap<String, String>),
{
    if let Err(e) = update_all_at(&state_path(), modify) {
        // 不绕过锁硬写：宁可少记一次，也不能用旧快照覆盖其它实例的更新。
        eprintln!("[state] {e}");
    }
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
    load_all_from(&state_path())
        .get(key)
        .and_then(|v| unquote(v).parse::<i64>().ok())
}

/// 写入一个记忆值。
pub fn set(key: &str, value: i64) {
    update_all(|map| {
        map.insert(key.to_string(), value.to_string());
    });
}

/// 读一个字符串记忆值（状态槽的帧记忆用）。
pub fn get_str(key: &str) -> Option<String> {
    load_all_from(&state_path()).get(key).map(|v| unquote(v))
}

/// 写入一个字符串记忆值。
pub fn set_str(key: &str, value: &str) {
    update_all(|map| {
        map.insert(key.to_string(), quote(value));
    });
}

fn forget_prefix_at(path: &Path, prefix: &str) -> Result<usize, String> {
    let mut removed = 0usize;
    update_all_at(path, |map| {
        let before = map.len();
        map.retain(|k, _| !k.starts_with(prefix));
        removed = before - map.len();
    })?;
    Ok(removed)
}

/// 清除某个设备包在 state.toml 中的全部记忆键（`<pack>:` 前缀，含参数、
/// `mem:<slot>` 与 `mem:<slot>:off`）。只改容器状态，不访问/修改设备。
pub fn forget_pack(pack_id: &str) -> Result<usize, String> {
    forget_prefix_at(&state_path(), &format!("{pack_id}:"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn temp_state(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("crosshid-state-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("state.toml")
    }

    #[test]
    fn concurrent_read_modify_write_does_not_lose_updates() {
        let path = Arc::new(temp_state("concurrent"));
        let mut joins = Vec::new();
        for _ in 0..4 {
            let p = path.clone();
            joins.push(std::thread::spawn(move || {
                for _ in 0..50 {
                    update_all_at(&p, |map| {
                        let n = map
                            .get("test.counter")
                            .and_then(|v| v.parse::<i64>().ok())
                            .unwrap_or(0);
                        map.insert("test.counter".into(), (n + 1).to_string());
                        map.insert("test.other".into(), "ok".into());
                    })
                    .unwrap();
                }
            }));
        }
        for j in joins {
            j.join().unwrap();
        }
        let map = load_all_from(&path);
        assert_eq!(map.get("test.counter").map(String::as_str), Some("200"));
        assert_eq!(map.get("test.other").map(String::as_str), Some("ok"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn forget_removes_only_matching_pack_keys() {
        let path = temp_state("forget");
        let mut map = BTreeMap::new();
        map.insert("demo.pack:effect".into(), "3".into());
        map.insert("demo.pack:mem:light".into(), "\"static|level=3\"".into());
        map.insert("demo.pack:mem:light:off".into(), "0".into());
        map.insert("other.pack:effect".into(), "5".into());
        write_all(&path, &map).unwrap();
        let removed = forget_prefix_at(&path, "demo.pack:").unwrap();
        assert_eq!(removed, 3);
        let after = load_all_from(&path);
        assert_eq!(after.len(), 1);
        assert_eq!(
            after.get("other.pack:effect").map(String::as_str),
            Some("5")
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

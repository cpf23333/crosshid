//! 用户配置与**数据目录**解析。
//!
//! 设备包**不由安装包携带**，而是放在数据目录下（纯外接）：
//!
//! ```text
//! <data_dir>/                    默认 %APPDATA%\crosshid
//! ├── devices/<pack-id>/...      设备包（从设备库仓库构建过来，或者用户自己放）
//! ├── state.toml                 参数记忆 / 状态槽
//! └── backup/                    写前备份
//! ```
//!
//! 解析优先级（前者覆盖后者）：
//! 1. 环境变量 `CROSSHID_DATA_DIR`
//! 2. `settings.toml` 的 `data_dir`
//! 3. 默认 `%APPDATA%\crosshid`
//!
//! `settings.toml` 本身**固定**在两个候选位置之一（它不能放在 data_dir 里，
//! 否则"改了 data_dir 就把配置文件弄丢了"）：exe 同级（便携模式预留）
//! 或 `%APPDATA%\crosshid\settings.toml`。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    /// 数据目录；空 = 用默认值
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<String>,
    /// 预留：配置与数据都放 exe 同级（暂未实现，仅解析）
    #[serde(default)]
    pub portable: bool,
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

/// `%APPDATA%\crosshid`（回退 `%LOCALAPPDATA%`，再回退临时目录）。
pub fn default_data_dir() -> PathBuf {
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("LOCALAPPDATA").map(PathBuf::from))
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join("crosshid")
}

/// `settings.toml` 的位置。便携模式（exe 同级存在该文件）优先。
pub fn settings_path() -> PathBuf {
    if let Some(dir) = exe_dir() {
        let p = dir.join("settings.toml");
        if p.is_file() {
            return p;
        }
    }
    default_data_dir().join("settings.toml")
}

/// 读配置；文件不存在或解析失败都退回默认值（不阻断启动）。
pub fn load() -> Settings {
    let path = settings_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Settings::default();
    };
    toml::from_str(&text).unwrap_or_default()
}

/// 写配置（目录不存在会自动创建）。
pub fn save(s: &Settings) -> Result<(), String> {
    let path = settings_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let text = toml::to_string(s).map_err(|e| format!("序列化配置失败: {e}"))?;
    std::fs::write(&path, text).map_err(|e| format!("写入 {} 失败: {e}", path.display()))
}

/// 当前数据目录（环境变量 → settings.toml → 默认）。
pub fn data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("CROSSHID_DATA_DIR") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if let Some(d) = load().data_dir {
        if !d.trim().is_empty() {
            return PathBuf::from(d.trim());
        }
    }
    default_data_dir()
}

/// 数据目录里放设备包的位置。
pub fn devices_dir() -> PathBuf {
    data_dir().join("devices")
}

/// 写前备份目录。
pub fn backup_dir() -> PathBuf {
    data_dir().join("backup")
}

/// 状态文件（参数记忆 / 状态槽）。
pub fn state_path() -> PathBuf {
    data_dir().join("state.toml")
}

/// 确保数据目录骨架存在，返回数据目录。
pub fn ensure_dirs() -> PathBuf {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(dir.join("devices"));
    let _ = std::fs::create_dir_all(dir.join("backup"));
    dir
}

/// 数据目录是从哪来的（显示用，便于排查"为什么读的是这个路径"）。
pub fn data_dir_source() -> &'static str {
    if let Ok(v) = std::env::var("CROSSHID_DATA_DIR") {
        if !v.trim().is_empty() {
            return "环境变量 CROSSHID_DATA_DIR";
        }
    }
    let path = settings_path();
    if path.is_file() {
        if load().data_dir.map(|d| !d.trim().is_empty()).unwrap_or(false) {
            return "settings.toml";
        }
        return "默认值（settings.toml 未设置 data_dir）";
    }
    "默认值（没有 settings.toml）"
}

/// 现有设备包数量（只数目录里带 device.toml 的子目录）。
pub fn pack_count() -> usize {
    let Ok(rd) = std::fs::read_dir(devices_dir()) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| e.path().join("device.toml").is_file())
        .count()
}

/// 换数据目录时，把旧目录的 `state.toml` **复制**到新目录（不移动，原文件保留）。
///
/// 返回给用户看的说明；无需迁移（新目录已有 / 旧目录没有 / 同一目录）时返回 None。
pub fn migrate_state(old_dir: &std::path::Path, new_dir: &std::path::Path) -> Option<String> {
    if old_dir == new_dir {
        return None;
    }
    let old_state = old_dir.join("state.toml");
    let new_state = new_dir.join("state.toml");
    if new_state.exists() || !old_state.is_file() {
        return None;
    }
    match std::fs::copy(&old_state, &new_state) {
        Ok(_) => Some(format!(
            "已把状态文件复制到 {}（原文件保留在 {}）",
            new_state.display(),
            old_state.display()
        )),
        Err(e) => Some(format!("复制状态文件失败: {e}（新目录会从空状态开始）")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("crosshid-test-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 换目录：复制到新目录，旧文件保留。
    #[test]
    fn migrate_copies_and_keeps_old() {
        let old = tmp("migrate-old");
        let new = tmp("migrate-new");
        std::fs::write(old.join("state.toml"), "k = 1\n").unwrap();

        let msg = migrate_state(&old, &new).expect("应发生迁移");
        assert!(msg.contains("复制"));
        assert_eq!(
            std::fs::read_to_string(new.join("state.toml")).unwrap(),
            "k = 1\n"
        );
        assert!(old.join("state.toml").is_file(), "原文件必须保留");

        let _ = std::fs::remove_dir_all(&old);
        let _ = std::fs::remove_dir_all(&new);
    }

    /// 新目录已有状态：不覆盖。
    #[test]
    fn migrate_skips_when_target_exists() {
        let old = tmp("skip-old");
        let new = tmp("skip-new");
        std::fs::write(old.join("state.toml"), "old = 1\n").unwrap();
        std::fs::write(new.join("state.toml"), "new = 2\n").unwrap();

        assert!(migrate_state(&old, &new).is_none());
        assert_eq!(
            std::fs::read_to_string(new.join("state.toml")).unwrap(),
            "new = 2\n"
        );

        let _ = std::fs::remove_dir_all(&old);
        let _ = std::fs::remove_dir_all(&new);
    }

    /// 同一目录 / 旧目录没有状态文件：不迁移。
    #[test]
    fn migrate_skips_when_nothing_to_do() {
        let dir = tmp("same");
        assert!(migrate_state(&dir, &dir).is_none());
        let other = tmp("empty");
        assert!(migrate_state(&other, &dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }
}

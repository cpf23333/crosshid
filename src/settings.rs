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
    /// 额外的设备包目录（每个目录下同样按 `<根>/devices/<pack>` 组织）。
    /// 用于"工作区"：内置设备库 + 自己改的包可以分开放。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_devices_dirs: Vec<String>,
    /// 主窗口外观；不影响设备包自己的 HTML 配色。
    #[serde(default)]
    pub ui: UiSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// green / blue / orange / purple，或 `#RRGGBB` 自定义主题色。
    pub accent: String,
    /// 设备列表侧栏宽度（逻辑像素）；设置页保留 220..480。
    pub sidebar_width: u32,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            accent: "green".into(),
            sidebar_width: 280,
        }
    }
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
    let _lock =
        crate::filelock::FileLock::acquire(&path, std::time::Duration::from_millis(500)).ok();
    std::fs::write(&path, text).map_err(|e| format!("写入 {} 失败: {e}", path.display()))
}

/// 数据目录解析（纯函数，便于单测）：
/// 环境变量 `CROSSHID_DATA_DIR` → `settings.data_dir` → 便携模式（exe 同级 `data/`）→ 默认。
pub(crate) fn resolve_data_dir(
    env: Option<&str>,
    s: &Settings,
    exe_dir_path: Option<&std::path::Path>,
    default: &std::path::Path,
) -> PathBuf {
    if let Some(v) = env {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if let Some(d) = &s.data_dir {
        let t = d.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if s.portable {
        if let Some(dir) = exe_dir_path {
            return dir.join("data");
        }
    }
    default.to_path_buf()
}

/// 当前数据目录（环境变量 → settings.toml → 便携模式 → 默认）。
pub fn data_dir() -> PathBuf {
    let env = std::env::var("CROSSHID_DATA_DIR").ok();
    resolve_data_dir(
        env.as_deref(),
        &load(),
        exe_dir().as_deref(),
        &default_data_dir(),
    )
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
        let s = load();
        if s.data_dir.map(|d| !d.trim().is_empty()).unwrap_or(false) {
            return "settings.toml";
        }
        if s.portable {
            return "便携模式（exe 同级 data/）";
        }
        return "默认值（settings.toml 未设置 data_dir）";
    }
    "默认值（没有 settings.toml）"
}

/// 额外设备包根目录（过滤空串）。
pub fn extra_devices_dirs() -> Vec<PathBuf> {
    load()
        .extra_devices_dirs
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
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

    fn tmp_settings(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let run =
            std::env::temp_dir().join(format!("crosshid-settings-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&run);
        let exe = run.join("app");
        std::fs::create_dir_all(&exe).unwrap();
        let default = run.join("appdata").join("crosshid");
        (exe, default)
    }

    /// 优先级：环境变量 > settings.data_dir > 便携模式 > 默认。
    #[test]
    fn resolve_data_dir_precedence() {
        let (exe, default) = tmp_settings("prec");
        let mut s = Settings::default();

        assert_eq!(
            resolve_data_dir(None, &s, Some(&exe), &default),
            default,
            "什么都没配 → 默认"
        );

        s.portable = true;
        assert_eq!(
            resolve_data_dir(None, &s, Some(&exe), &default),
            exe.join("data"),
            "便携模式 → exe 同级 data/"
        );

        s.data_dir = Some("D:/chosen".into());
        assert_eq!(
            resolve_data_dir(None, &s, Some(&exe), &default),
            std::path::PathBuf::from("D:/chosen"),
            "显式 data_dir 覆盖便携模式"
        );

        assert_eq!(
            resolve_data_dir(Some(" D:/from-env "), &s, Some(&exe), &default),
            std::path::PathBuf::from("D:/from-env"),
            "环境变量优先级最高"
        );

        let _ = std::fs::remove_dir_all(default.parent().unwrap());
    }

    /// 环境变量为空字符串视为没设置。
    #[test]
    fn empty_env_is_ignored() {
        let (exe, default) = tmp_settings("emptyenv");
        let s = Settings::default();
        assert_eq!(
            resolve_data_dir(Some("   "), &s, Some(&exe), &default),
            default
        );
        let _ = std::fs::remove_dir_all(default.parent().unwrap());
    }
}

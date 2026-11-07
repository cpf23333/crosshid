//! `overlay.toml`：用户的悬浮窗布局（数据目录，不是设备包）。

use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::filelock::FileLock;

pub const LAYOUT_FILE: &str = "overlay.toml";
pub const MAX_REGIONS: usize = 8;
pub const MIN_SIZE: f64 = 16.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OverlayLayout {
    pub version: u32,
    #[serde(default)]
    pub window: WindowCfg,
    #[serde(default)]
    pub regions: Vec<RegionInstance>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WindowCfg {
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default = "default_true")]
    pub topmost: bool,
    #[serde(default = "default_true")]
    pub interactive: bool,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RegionInstance {
    pub id: String,
    pub pack: String,
    pub region: String,
    /// 逻辑像素：x / y / w / h
    pub rect: [f64; 4],
}

fn default_width() -> u32 {
    420
}
fn default_height() -> u32 {
    160
}
fn default_true() -> bool {
    true
}
fn default_opacity() -> f32 {
    1.0
}

impl Default for WindowCfg {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: default_width(),
            height: default_height(),
            topmost: true,
            interactive: true,
            opacity: 1.0,
        }
    }
}

impl Default for OverlayLayout {
    fn default() -> Self {
        Self {
            version: 1,
            window: WindowCfg::default(),
            regions: Vec::new(),
        }
    }
}

/// 读取布局；文件不存在时返回默认布局。
pub fn load_from(path: &Path) -> Result<OverlayLayout, String> {
    if !path.is_file() {
        return Ok(OverlayLayout::default());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取 overlay.toml 失败: {e}"))?;
    let layout: OverlayLayout =
        toml::from_str(&text).map_err(|e| format!("overlay.toml 解析失败: {e}"))?;
    if layout.version != 1 {
        return Err(format!("不支持的 overlay.toml 版本: {}", layout.version));
    }
    Ok(layout)
}

/// 写布局：FileLock 下写临时文件再替换。
pub fn save_to(path: &Path, layout: &OverlayLayout) -> Result<(), String> {
    let _lock = FileLock::acquire(path, std::time::Duration::from_millis(500))
        .map_err(|e| format!("overlay.toml 被占用: {e}"))?;
    let text = toml::to_string_pretty(layout).map_err(|e| format!("序列化失败: {e}"))?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写临时文件失败: {e}"))?;
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| format!("替换旧文件失败: {e}"))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("替换 overlay.toml 失败: {e}"))
}

/// 布局是否与当前 catalog 一致：片区存在、无重复 id、rect 在窗口内。
pub fn validate(layout: &OverlayLayout, catalog: &[(String, String)]) -> Vec<String> {
    let mut errs = Vec::new();
    if layout.version != 1 {
        errs.push(format!("不支持的版本: {}", layout.version));
    }
    if layout.window.width < 64 || layout.window.height < 64 {
        errs.push("窗口尺寸至少 64×64".to_string());
    }
    if !(0.0..=1.0).contains(&layout.window.opacity) {
        errs.push("opacity 必须在 0..=1".to_string());
    }
    if layout.regions.len() > MAX_REGIONS {
        errs.push(format!("片区数量超过上限 {MAX_REGIONS}"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for r in &layout.regions {
        if !seen.insert(r.id.clone()) {
            errs.push(format!("片区实例 id 重复: {}", r.id));
        }
        if !catalog.iter().any(|(p, n)| p == &r.pack && n == &r.region) {
            errs.push(format!(
                "片区实例 {} 引用了不存在的片区: {}::{}",
                r.id, r.pack, r.region
            ));
        }
        let [x, y, w, h] = r.rect;
        if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite()) {
            errs.push(format!("片区 {} 的 rect 不是有限数", r.id));
            continue;
        }
        if w < MIN_SIZE || h < MIN_SIZE {
            errs.push(format!("片区 {} 尺寸至少 {MIN_SIZE}×{MIN_SIZE}", r.id));
        }
        if x < 0.0
            || y < 0.0
            || x + w > f64::from(layout.window.width)
            || y + h > f64::from(layout.window.height)
        {
            errs.push(format!("片区 {} 超出悬浮窗边界", r.id));
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("crosshid-layout-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("overlay.toml")
    }

    fn catalog() -> Vec<(String, String)> {
        vec![("pack.a".into(), "demo".into())]
    }

    fn one_region() -> OverlayLayout {
        let mut l = OverlayLayout::default();
        l.regions.push(RegionInstance {
            id: "r1".into(),
            pack: "pack.a".into(),
            region: "demo".into(),
            rect: [8.0, 8.0, 200.0, 100.0],
        });
        l
    }

    #[test]
    fn round_trips_layout() {
        let path = tmp("round");
        let layout = one_region();
        save_to(&path, &layout).unwrap();
        assert_eq!(load_from(&path).unwrap(), layout);
    }

    #[test]
    fn missing_file_returns_default() {
        let path = tmp("missing");
        assert_eq!(load_from(&path).unwrap(), OverlayLayout::default());
    }

    #[test]
    fn rejects_unknown_region() {
        let mut l = one_region();
        l.regions[0].region = "nope".into();
        let errs = validate(&l, &catalog());
        assert!(errs.iter().any(|e| e.contains("nope")), "{errs:?}");
    }

    #[test]
    fn rejects_duplicate_instance_id() {
        let mut l = one_region();
        l.regions.push(l.regions[0].clone());
        let errs = validate(&l, &catalog());
        assert!(errs.iter().any(|e| e.contains("重复")), "{errs:?}");
    }

    #[test]
    fn rejects_out_of_bounds_rect() {
        let mut l = one_region();
        l.regions[0].rect = [400.0, 8.0, 200.0, 100.0];
        let errs = validate(&l, &catalog());
        assert!(errs.iter().any(|e| e.contains("超出")), "{errs:?}");
    }

    #[test]
    fn rejects_bad_version_on_load() {
        let path = tmp("version");
        std::fs::write(&path, "version = 9\n").unwrap();
        assert!(load_from(&path).is_err());
    }
}

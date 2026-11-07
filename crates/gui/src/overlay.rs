//! 悬浮窗（overlay）窗口生命周期 + 设备包片区运行时命令。

use std::collections::BTreeMap;
use std::path::PathBuf;

use crosshid::overlay_layout::{self, OverlayLayout};
use crosshid::{device, pack::DevicePack};
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::{AppState, CapInfo};

pub const LABEL: &str = "overlay";
const MAX_ASSET: usize = 2 * 1024 * 1024;

// ---------------------------------------------------------------- 类型

/// 一个片区对外暴露的 action（来自设备包 manifest）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CatalogAction {
    pub id: String,
    pub cap: String,
    pub mode: String,
    pub param: Option<String>,
}

/// 设备包声明的片区（catalog 条目）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CatalogRegion {
    /// `"<pack>::<region>"`，同时作为 action 的 region_id
    pub region_id: String,
    pub pack: String,
    pub region: String,
    pub name: String,
    pub wasm: String,
    pub size: Option<[u32; 2]>,
    pub actions: Vec<CatalogAction>,
}

/// 片区的当前能力值（供 Worker 生成 UI）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RegionState {
    pub region_id: String,
    pub caps: Vec<CapInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionPlan {
    pub mode: String,
    pub cap: String,
    pub param: Option<String>,
}

// ---------------------------------------------------------------- 鉴权

fn ensure_overlay_ui(webview: &tauri::Webview) -> Result<(), String> {
    match webview.label() {
        "main" | LABEL => Ok(()),
        _ => Err("只有主窗口/悬浮窗可以调用 overlay 命令".into()),
    }
}

// ---------------------------------------------------------------- catalog / state

fn catalog_for(state: &AppState) -> Vec<CatalogRegion> {
    let packs = match state.packs.lock() {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for loaded in packs.iter() {
        if !crosshid::platform::supported_here(&loaded.pack) {
            continue;
        }
        let Some(overlay) = loaded.pack.ui.as_ref().and_then(|u| u.overlay.as_ref()) else {
            continue;
        };
        for (rid, region) in &overlay.regions {
            let actions = region
                .actions
                .iter()
                .map(|(id, a)| CatalogAction {
                    id: id.clone(),
                    cap: a.cap.clone(),
                    mode: a.mode.clone(),
                    param: a.param.clone(),
                })
                .collect();
            out.push(CatalogRegion {
                region_id: format!("{}::{rid}", loaded.pack.pack.id),
                pack: loaded.pack.pack.id.clone(),
                region: rid.clone(),
                name: if region.name.is_empty() {
                    rid.clone()
                } else {
                    region.name.clone()
                },
                wasm: region.wasm.clone(),
                size: region.size,
                actions,
            });
        }
    }
    out.sort_by(|a, b| a.region_id.cmp(&b.region_id));
    out
}

#[tauri::command]
pub fn overlay_catalog(
    webview: tauri::Webview,
    state: tauri::State<'_, AppState>,
) -> Vec<CatalogRegion> {
    if ensure_overlay_ui(&webview).is_err() {
        return Vec::new();
    }
    catalog_for(state.inner())
}

#[tauri::command]
pub fn overlay_state(
    webview: tauri::Webview,
    state: tauri::State<'_, AppState>,
) -> Vec<RegionState> {
    if ensure_overlay_ui(&webview).is_err() {
        return Vec::new();
    }
    let catalog = catalog_for(state.inner());
    let mut out = Vec::with_capacity(catalog.len());
    for region in catalog {
        out.push(RegionState {
            region_id: region.region_id.clone(),
            caps: crate::collect_caps(state.inner(), &region.pack),
        });
    }
    out
}

// ---------------------------------------------------------------- action

/// 把 manifest 的 action 解析成实际执行计划（纯函数，便于测试）。
pub fn resolve_action(
    pack: &DevicePack,
    region: &str,
    action_id: &str,
) -> Result<ActionPlan, String> {
    let region_spec = pack
        .ui
        .as_ref()
        .and_then(|u| u.overlay.as_ref())
        .and_then(|o| o.regions.get(region))
        .ok_or_else(|| format!("设备包没有片区 {region}"))?;
    let action = region_spec
        .actions
        .get(action_id)
        .ok_or_else(|| format!("片区 {region} 没有 action {action_id}"))?;
    let cap = pack
        .capabilities
        .get(&action.cap)
        .ok_or_else(|| format!("action 引用了不存在的能力 {}", action.cap))?;

    let mode = if action.mode == "auto" {
        if cap.frame.is_some() || cap.restore.is_some() {
            "action".to_string()
        } else {
            "set".to_string()
        }
    } else {
        action.mode.clone()
    };
    if mode == "action" && action.param.is_none() {
        return Err(format!("action {action_id} 走 action 模式但没有声明 param"));
    }
    Ok(ActionPlan {
        mode,
        cap: action.cap.clone(),
        param: action.param.clone(),
    })
}

#[tauri::command]
pub fn overlay_action(
    webview: tauri::Webview,
    state: tauri::State<'_, AppState>,
    region_id: String,
    action_id: String,
    value: i64,
) -> Result<(), String> {
    ensure_overlay_ui(&webview)?;
    let (pack_id, region) = region_id
        .split_once("::")
        .ok_or_else(|| "region_id 格式应为 <pack>::<region>".to_string())?;
    let (dir, plan) = {
        let packs = state.packs.lock().map_err(|_| "状态锁失败".to_string())?;
        let loaded = packs
            .iter()
            .find(|p| p.pack.pack.id == pack_id)
            .ok_or_else(|| format!("没有设备包 {pack_id}"))?;
        let plan = resolve_action(&loaded.pack, region, &action_id)?;
        (loaded.dir.clone(), plan)
    };
    match plan.mode.as_str() {
        "action" => {
            let param = plan.param.clone().ok_or("action 缺少 param")?;
            let v = u8::try_from(value).map_err(|_| format!("value 超出 u8: {value}"))?;
            let mut vars = BTreeMap::new();
            vars.insert(param, v);
            device::run_action(&dir, &plan.cap, vars)
        }
        _ => {
            let code = device::run_set(&device::SetOptions {
                pack_dir: dir,
                cap: plan.cap.clone(),
                value,
                yes: true,
            });
            if code == 0 {
                Ok(())
            } else {
                Err(format!("写入失败（代码 {code}）"))
            }
        }
    }
}

// ---------------------------------------------------------------- 资源

#[tauri::command]
pub fn overlay_asset(
    webview: tauri::Webview,
    state: tauri::State<'_, AppState>,
    pack: String,
    path: String,
) -> Result<tauri::ipc::Response, String> {
    ensure_overlay_ui(&webview)?;
    let list: Vec<(String, PathBuf)> = state
        .packs
        .lock()
        .map_err(|_| "状态锁失败".to_string())?
        .iter()
        .map(|p| (p.pack.pack.id.clone(), PathBuf::from(&p.dir)))
        .collect();
    let bytes = crate::sandbox::asset_bytes(&list, &pack, &path)?;
    if bytes.len() > MAX_ASSET {
        return Err(format!("asset 超过 {} 字节上限", MAX_ASSET));
    }
    Ok(tauri::ipc::Response::new(bytes))
}

// ---------------------------------------------------------------- 布局

fn layout_path() -> PathBuf {
    crosshid::settings::data_dir().join(overlay_layout::LAYOUT_FILE)
}

#[tauri::command]
pub fn overlay_get(webview: tauri::Webview) -> Result<OverlayLayout, String> {
    ensure_overlay_ui(&webview)?;
    overlay_layout::load_from(&layout_path())
}

#[tauri::command]
pub async fn overlay_save(
    webview: tauri::Webview,
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
    layout: OverlayLayout,
) -> Result<(), String> {
    ensure_overlay_ui(&webview)?;
    let catalog = catalog_for(state.inner());
    let pairs: Vec<(String, String)> = catalog
        .iter()
        .map(|c| (c.pack.clone(), c.region.clone()))
        .collect();
    let errs = overlay_layout::validate(&layout, &pairs);
    if !errs.is_empty() {
        return Err(errs.join("；"));
    }
    overlay_layout::save_to(&layout_path(), &layout)?;
    if let Some(win) = app.get_webview_window(LABEL) {
        apply_window(&win, &layout)?;
    }
    Ok(())
}

fn apply_window(win: &tauri::WebviewWindow, layout: &OverlayLayout) -> Result<(), String> {
    win.set_size(tauri::LogicalSize::new(
        layout.window.width,
        layout.window.height,
    ))
    .map_err(|e| format!("设置悬浮窗尺寸失败: {e}"))?;
    win.set_position(tauri::LogicalPosition::new(
        layout.window.x,
        layout.window.y,
    ))
    .map_err(|e| format!("设置悬浮窗位置失败: {e}"))?;
    win.set_always_on_top(layout.window.topmost)
        .map_err(|e| format!("设置置顶失败: {e}"))?;
    win.set_ignore_cursor_events(!layout.window.interactive)
        .map_err(|e| format!("设置点击穿透失败: {e}"))?;
    Ok(())
}

// ---------------------------------------------------------------- 窗口控制

/// 创建（懒创建）并显示/隐藏悬浮窗。
pub fn toggle(app: &AppHandle, visible: bool) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(LABEL) {
        let layout = overlay_layout::load_from(&layout_path()).unwrap_or_default();
        apply_window(&win, &layout)?;
        if visible {
            win.show().map_err(|e| format!("显示悬浮窗失败: {e}"))?;
        } else {
            win.hide().map_err(|e| format!("隐藏悬浮窗失败: {e}"))?;
        }
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("overlay.html".into()))
        .title("CrossHid overlay")
        .inner_size(420.0, 160.0)
        .transparent(true)
        .always_on_top(true)
        .decorations(false)
        .skip_taskbar(true)
        .shadow(false)
        .visible(visible)
        .build()
        .map_err(|e| format!("创建悬浮窗失败: {e}"))?;

    let layout = overlay_layout::load_from(&layout_path()).unwrap_or_default();
    apply_window(&win, &layout)?;
    if visible {
        win.show().map_err(|e| format!("显示悬浮窗失败: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn overlay_toggle(
    webview: tauri::Webview,
    app: tauri::AppHandle,
    visible: bool,
) -> Result<(), String> {
    ensure_overlay_ui(&webview)?;
    toggle(&app, visible)
}

#[tauri::command]
pub async fn overlay_set_interactive(
    webview: tauri::Webview,
    app: tauri::AppHandle,
    interactive: bool,
) -> Result<(), String> {
    ensure_overlay_ui(&webview)?;
    let win = app
        .get_webview_window(LABEL)
        .ok_or_else(|| "悬浮窗未创建".to_string())?;
    win.set_ignore_cursor_events(!interactive)
        .map_err(|e| format!("切换点击穿透失败: {e}"))
}

/// 只允许悬浮窗自己调用；给页面顶部拖拽条用。
#[tauri::command]
pub async fn overlay_start_drag(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.label() != LABEL {
        return Err("只有悬浮窗可以拖动".into());
    }
    window.start_dragging().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_text(overlay: &str) -> String {
        let text = format!(
            r#"
[pack]
id = "test.overlay"
name = "测试"

[device]
vendor = "T"
model = "L"

[match]
vid = 0x1234
pid = 0x5678
product_regex = "^T"
usage_pages = [0xFF60]

[transport.windows]
frame_len = 32
recv_mode = "interrupt"
status = "unverified"

[capabilities.dpi]
kind = "write"
frame = "set_dpi"

[capabilities.toggle]
kind = "action"

[frames.set_dpi]
bytes = "00 01"
params = {{ level = {{ type = "u8", range = {{ min = 1, max = 5 }} }} }}

[ui.overlay.regions.dpi]
name = "DPI"
wasm = "overlay/dpi.wasm"
size = [180, 96]

[ui.overlay.regions.dpi.actions.set]
cap = "dpi"
mode = "auto"
param = "level"

{overlay}
"#
        );
        text
    }

    fn pack(overlay: &str) -> DevicePack {
        toml::from_str(&pack_text(overlay)).expect("测试包应能解析")
    }

    #[test]
    fn auto_with_frame_becomes_action() {
        let plan = resolve_action(&pack(""), "dpi", "set").expect("应解析");
        assert_eq!(plan.mode, "action");
        assert_eq!(plan.cap, "dpi");
        assert_eq!(plan.param.as_deref(), Some("level"));
    }

    #[test]
    fn auto_without_frame_becomes_set() {
        let p = pack(
            r#"
[ui.overlay.regions.power]
name = "电源"
wasm = "overlay/power.wasm"
[ui.overlay.regions.power.actions.toggle]
cap = "toggle"
mode = "auto"
"#,
        );
        let plan = resolve_action(&p, "power", "toggle").expect("应解析");
        assert_eq!(plan.mode, "set");
    }

    #[test]
    fn action_mode_requires_param() {
        let p: DevicePack = toml::from_str(
            &pack_text("")
                .replace("mode = \"auto\"", "mode = \"action\"")
                .replace("param = \"level\"\n", ""),
        )
        .unwrap();
        let err = resolve_action(&p, "dpi", "set").unwrap_err();
        assert!(err.contains("param"), "{err}");
    }

    #[test]
    fn unknown_action_is_rejected() {
        let err = resolve_action(&pack(""), "dpi", "nope").unwrap_err();
        assert!(err.contains("nope"), "{err}");
    }
}

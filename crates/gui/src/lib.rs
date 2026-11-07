//! CrossHid 图形界面。
//!
//! 架构（见 `docs/架构设计.md` §9）：
//!
//! ```text
//! 前端（最小化：原生 HTML/JS，无框架）
//!        │  invoke('capabilities' / 'get_value' / 'set_value' / 'do_action')
//! ┌──────▼──────────────────────────────┐
//! │ Tauri 壳：窗口、托盘、IPC、打包       │  ← 只做"搬运"，不含协议逻辑
//! ├─────────────────────────────────────┤
//! │ crosshid（core）：引擎、闸门、传输    │  ← 与 CLI 共用同一套
//! └─────────────────────────────────────┘
//! ```
//!
//! **桥只暴露"能力级"操作**：`list / get / set / action`。
//! 前端永远拿不到原始字节，写入统一走 L0-L3 闸门。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::Manager;

use crosshid::pack::{self, DevicePack};

mod overlay;
mod sandbox;
pub mod single_instance;
use crosshid::tray::{Action, MenuNode};
use crosshid::{device, listener, settings, state as mem};

// ---------------------------------------------------------------- 状态

pub struct LoadedPack {
    pub dir: String,
    pub pack: Arc<DevicePack>,
}

pub struct AppState {
    pub packs: Arc<Mutex<Vec<LoadedPack>>>,
    pub values: listener::Values,
    /// 托盘菜单 id → 动作
    pub actions: Arc<Mutex<HashMap<String, Action>>>,
    /// 子 Webview 的 label 序号（单调递增，避免关闭后重用造成冲突）
    pub device_seq: Arc<std::sync::atomic::AtomicUsize>,
    /// 设备窗口 label → 设备包 id
    ///
    /// 不能从 label 反推：Tauri 的 label 只允许字母数字和 `-`/`/`/`:`/`_`，
    /// 而设备包 id 是 `vendor.model` 这种带点的形式。改用显式映射，
    /// 也顺带避免了"标签伪造"。
    pub device_windows: Arc<Mutex<HashMap<String, String>>>,
    /// 主窗口待处理的 UI 请求（托盘「设置…」等）；前端定时取走
    pub want_settings: Arc<std::sync::atomic::AtomicBool>,
    /// 主窗口待处理的「打开悬浮窗编辑器」请求（调试钩子/未来托盘入口）
    pub want_overlay_editor: Arc<std::sync::atomic::AtomicBool>,
}

impl AppState {
    fn load() -> Self {
        // 设备包只从**数据目录**下的 devices/ 读（默认 %APPDATA%\crosshid）。
        // 安装包不携带设备包，所以没有"资源目录里的副本"这一说。
        let data_dir = settings::ensure_dirs();
        let (dirs, hint) = pack::discover_dirs_verbose();
        if dirs.is_empty() {
            eprintln!(
                "[packs] 没有设备包：{}（数据目录 {}）",
                hint,
                data_dir.display()
            );
        } else {
            eprintln!("[packs] {} 个设备包，来自 {hint}", dirs.len());
        }
        let mut packs = Vec::new();
        for dir in dirs {
            let path = format!("{}/device.toml", dir.trim_end_matches(['/', '\\']));
            if let Ok(p) = pack::load(&path) {
                if pack::validate(&p).is_empty() {
                    packs.push(LoadedPack {
                        dir,
                        pack: Arc::new(p),
                    });
                }
            }
        }
        Self {
            values: listener::spawn_all(packs.iter().map(|p| p.pack.clone()).collect()),
            packs: Arc::new(Mutex::new(packs)),
            actions: Arc::new(Mutex::new(HashMap::new())),
            want_settings: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            want_overlay_editor: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            device_windows: Arc::new(Mutex::new(HashMap::new())),
            device_seq: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }
}

/// 设备包目录（主窗口"没有设备包"时用来提示用户放哪里）
#[tauri::command]
fn devices_dir(webview: tauri::Webview) -> String {
    if ensure_main(&webview).is_err() {
        return String::new();
    }
    settings::devices_dir().to_string_lossy().to_string()
}

/// 取走主窗口待处理的 UI 请求（托盘「设置…」→ 前端打开设置弹层）。
#[tauri::command]
fn ui_take_request(webview: tauri::Webview, state: tauri::State<'_, AppState>) -> Option<String> {
    if ensure_main(&webview).is_err() {
        return None;
    }
    if state
        .want_overlay_editor
        .swap(false, std::sync::atomic::Ordering::Relaxed)
    {
        return Some("overlay".into());
    }
    if state
        .want_settings
        .swap(false, std::sync::atomic::Ordering::Relaxed)
    {
        return Some("settings".into());
    }
    None
}

// ---------------------------------------------------------------- 设置（数据目录）

/// 当前生效的数据目录信息（设置界面打开时显示）
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    data_dir: String,
    devices_dir: String,
    /// 数据目录是从哪来的：环境变量 / settings.toml / 默认值
    source: String,
    portable: bool,
    pack_count: usize,
    /// 环境变量是否正在覆盖配置（覆盖时改配置不会生效）
    env_override: bool,
    settings_file: String,
}

fn settings_view() -> SettingsView {
    let env_override = std::env::var("CROSSHID_DATA_DIR")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    SettingsView {
        data_dir: settings::data_dir().to_string_lossy().to_string(),
        devices_dir: settings::devices_dir().to_string_lossy().to_string(),
        source: settings::data_dir_source().to_string(),
        portable: settings::load().portable,
        pack_count: settings::pack_count(),
        env_override,
        settings_file: settings::settings_path().to_string_lossy().to_string(),
    }
}

#[tauri::command]
fn settings_get(webview: tauri::Webview) -> Result<SettingsView, String> {
    ensure_main(&webview)?;
    Ok(settings_view())
}

/// 「校验」：只看目录里有什么，不改任何配置（实现见 `pack::scan_data_dir`）。
#[tauri::command]
fn settings_scan(webview: tauri::Webview, path: String) -> Result<pack::ScanOutcome, String> {
    ensure_main(&webview)?;
    let raw = path.trim();
    if raw.is_empty() {
        return Err("数据目录不能为空".into());
    }
    Ok(pack::scan_data_dir(raw))
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApplyResult {
    data_dir: String,
    devices_dir: String,
    /// 数据目录是否真的变了（变了就要重启才能重新加载设备包与监听线程）
    changed: bool,
    /// 状态文件迁移说明（复制而非移动，原文件保留）
    migrated_state: Option<String>,
    pack_count: usize,
}

/// 「应用」：写 settings.toml，必要时把旧 state.toml 复制到新目录。
///
/// 不在这里热重载设备包：托盘菜单、监听线程（push 模式会占着设备句柄）
/// 都要按新目录重建，热重载容易留下旧线程继续抢设备。改完由前端触发重启。
#[tauri::command]
fn settings_apply(webview: tauri::Webview, path: String) -> Result<ApplyResult, String> {
    ensure_main(&webview)?;
    let raw = path.trim();
    if raw.is_empty() {
        return Err("数据目录不能为空".into());
    }
    if std::env::var("CROSSHID_DATA_DIR")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
    {
        return Err(
            "环境变量 CROSSHID_DATA_DIR 正在覆盖配置，改 settings.toml 不会生效。\n\
             请先清除该环境变量，或用 crosshid settings 查看当前来源。"
                .into(),
        );
    }

    let new_dir = std::path::PathBuf::from(raw);
    std::fs::create_dir_all(new_dir.join("devices"))
        .map_err(|e| format!("创建 devices 目录失败: {e}"))?;
    let _ = std::fs::create_dir_all(new_dir.join("backup"));

    let old_dir = settings::data_dir();
    let changed = old_dir != new_dir;

    // 状态记忆：复制到新目录，旧文件保留（实现与测试见 settings::migrate_state）
    let migrated_state = if changed {
        settings::migrate_state(&old_dir, &new_dir)
    } else {
        None
    };

    let mut s = settings::load();
    s.data_dir = Some(new_dir.to_string_lossy().to_string());
    settings::save(&s)?;

    Ok(ApplyResult {
        data_dir: settings::data_dir().to_string_lossy().to_string(),
        devices_dir: settings::devices_dir().to_string_lossy().to_string(),
        changed,
        migrated_state,
        pack_count: settings::pack_count(),
    })
}

/// 恢复默认数据目录（%APPDATA%\crosshid）。
#[tauri::command]
fn settings_reset(webview: tauri::Webview) -> Result<ApplyResult, String> {
    ensure_main(&webview)?;
    let old_dir = settings::data_dir();
    let mut s = settings::load();
    s.data_dir = None;
    settings::save(&s)?;
    let default_dir = settings::default_data_dir();
    Ok(ApplyResult {
        data_dir: settings::data_dir().to_string_lossy().to_string(),
        devices_dir: settings::devices_dir().to_string_lossy().to_string(),
        changed: old_dir != default_dir,
        migrated_state: None,
        pack_count: settings::pack_count(),
    })
}

/// 用资源管理器打开目录。
fn open_path(p: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(p)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("打开目录失败: {e}"))
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        Err("当前平台暂不支持".into())
    }
}

#[tauri::command]
fn settings_open_dir(webview: tauri::Webview, path: Option<String>) -> Result<(), String> {
    ensure_main(&webview)?;
    let p = match path {
        Some(s) if !s.trim().is_empty() => std::path::PathBuf::from(s.trim()),
        _ => settings::data_dir(),
    };
    if !p.exists() {
        std::fs::create_dir_all(&p).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    open_path(&p)
}

/// 重启自身（改完数据目录后重新加载设备包/监听线程）。
#[tauri::command]
fn app_restart(app: tauri::AppHandle) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("找不到自身路径: {e}"))?;
    std::process::Command::new(exe)
        .spawn()
        .map_err(|e| format!("重启失败: {e}"))?;
    app.exit(0);
    Ok(())
}

// ---------------------------------------------------------------- 前端数据类型

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PackInfo {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub model: String,
    pub readable: bool,
    pub notes: String,
    /// 设备包是否带自带界面（ui/index.html）
    pub has_ui: bool,
    /// 界面模式：replace = 用设备界面替换通用渲染器；generic = 始终用通用渲染器
    pub ui_mode: String,
    /// 设备包声明的平台（缺省 windows）
    pub platforms: Vec<String>,
    /// 当前 OS 是否支持该设备包
    pub supported_here: bool,
    /// 不支持时的可读原因
    pub unsupported_reason: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CapInfo {
    pub pack: String,
    pub key: String,
    pub name: String,
    pub kind: String,
    pub unit: Option<String>,
    pub hint: Option<String>,
    /// 该能力控制固定帧里的哪个参数（前端做 do_action 时用）
    pub param: Option<String>,
    /// 菜单/界面分组（同一组归到同一块）
    pub group: Option<String>,
    /// 组内排序
    pub order: i64,
    /// 枚举值（labels）或数值区间
    pub choices: Vec<Choice>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    /// 当前值：listen 取设备推送、read 真机读、写能力取"上次设置"记忆
    pub value: Option<i64>,
    /// 整帧动作/开关是否就是记忆里的当前状态（UI 用来高亮）
    pub selected: bool,
    /// 上面的值来自设备包 `[initial.<slot>]` 而不是本程序记忆（界面要注明）
    pub from_initial: bool,
}

#[derive(Serialize, Clone)]
pub struct Choice {
    pub value: i64,
    pub label: String,
}

// ---------------------------------------------------------------- 鉴权

/// 主界面命令只允许主窗口调用；设备窗口一律拒绝。
fn ensure_main(webview: &tauri::Webview) -> Result<(), String> {
    if sandbox::pack_from_label(webview.label()).is_some() {
        Err("设备界面不能调用主界面命令".into())
    } else {
        Ok(())
    }
}

/// 设备窗口只能操作自己那个包：id 由**标签映射表**反查，调用方无法指定。
fn caller_pack(webview: &tauri::Webview, state: &AppState) -> Result<String, String> {
    let label = webview.label();
    if sandbox::pack_from_label(label).is_none() {
        return Err("只有设备窗口可以调用此命令".into());
    }
    state
        .device_windows
        .lock()
        .map_err(|_| "状态锁失败".to_string())?
        .get(label)
        .cloned()
        .ok_or_else(|| "该窗口没有登记设备".to_string())
}

fn pack_dir_of(state: &AppState, pack_id: &str) -> Result<String, String> {
    let packs = state.packs.lock().map_err(|_| "状态锁失败".to_string())?;
    packs
        .iter()
        .find(|p| p.pack.pack.id == pack_id)
        .map(|p| p.dir.clone())
        .ok_or_else(|| format!("没有设备包 {pack_id}"))
}

// ---------------------------------------------------------------- commands

#[tauri::command]
fn packs(webview: tauri::Webview, state: tauri::State<'_, AppState>) -> Vec<PackInfo> {
    if ensure_main(&webview).is_err() {
        return Vec::new();
    }
    state
        .packs
        .lock()
        .map(|v| {
            v.iter()
                .map(|p| PackInfo {
                    id: p.pack.pack.id.clone(),
                    name: p.pack.pack.name.clone(),
                    vendor: p.pack.device.vendor.clone(),
                    model: p.pack.device.model.clone(),
                    readable: p.pack.device.readable,
                    notes: p.pack.device.notes.clone().unwrap_or_default(),
                    has_ui: std::path::Path::new(&p.dir)
                        .join("ui")
                        .join("index.html")
                        .is_file(),
                    ui_mode: p
                        .pack
                        .ui
                        .as_ref()
                        .map(|u| u.mode.clone())
                        .unwrap_or_else(|| "replace".to_string()),
                    platforms: crosshid::platform::effective_platforms(&p.pack),
                    supported_here: crosshid::platform::supported_here(&p.pack),
                    unsupported_reason: crosshid::platform::unsupported_reason(&p.pack),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 列出某个设备包声明的全部能力（含取值域，供前端画控件）
/// 收集某个设备包的界面能力描述（主窗口与设备窗口共用）
pub(crate) fn collect_caps(state: &AppState, pack_id: &str) -> Vec<CapInfo> {
    let packs = state.packs.lock().unwrap();
    let Some(loaded) = packs.iter().find(|p| p.pack.pack.id == pack_id) else {
        return Vec::new();
    };
    let p = &loaded.pack;
    let mut out = Vec::new();

    for (key, cap) in &p.capabilities {
        let mut choices = Vec::new();
        let mut min = None;
        let mut max = None;

        // 取值域：能力自带 labels / 固定帧参数 labels 或 range
        if !cap.labels.is_empty() {
            let mut v: Vec<(&String, &String)> = cap.labels.iter().collect();
            v.sort_by_key(|(k, _)| k.parse::<i64>().unwrap_or(i64::MAX));
            for (k, label) in v {
                choices.push(Choice {
                    value: k.parse().unwrap_or(0),
                    label: label.clone(),
                });
            }
        } else if let (Some(frame_name), Some(param)) = (&cap.frame, &cap.param) {
            if let Some(fr) = p.frames.get(frame_name) {
                if let Some(spec) = fr.params.get(param) {
                    if !spec.labels.is_empty() {
                        let mut v: Vec<(&String, &String)> = spec.labels.iter().collect();
                        v.sort_by_key(|(k, _)| k.parse::<i64>().unwrap_or(i64::MAX));
                        for (k, label) in v {
                            choices.push(Choice {
                                value: k.parse().unwrap_or(0),
                                label: label.clone(),
                            });
                        }
                    } else if let Some(r) = &spec.range {
                        min = Some(r.min);
                        max = Some(r.max);
                    }
                }
            }
        } else if let Some(r) = &cap.range {
            min = Some(r.min);
            max = Some(r.max);
        }

        // 状态槽记忆：设备只写、读不到当前状态，界面要回显"本程序上次设置"。
        // 槽名来自帧的 memorize，或能力自己的 restore。
        let slot = cap
            .frame
            .as_ref()
            .and_then(|f| p.frames.get(f))
            .and_then(|f| f.memorize.clone())
            .or_else(|| cap.restore.clone());
        let mut memo_frame: Option<String> = None;
        let mut memo_vars: std::collections::BTreeMap<String, u8> = Default::default();
        let mut memo_off = false;
        if let Some(slot) = &slot {
            memo_off = device::remembered_off(&p.pack.id, slot);
            if let Some((f, v)) = device::remembered_state(&p.pack.id, slot) {
                memo_frame = Some(f);
                memo_vars = v;
            }
        }

        // 没有记忆时，用设备包声明的 initial 回显（并标记来源，界面要注明"默认值"）
        let mut from_initial = false;
        let mut init_frame: Option<String> = None;
        let mut init_vars: std::collections::BTreeMap<String, u8> = Default::default();
        if memo_frame.is_none() {
            if let Some(slot) = &slot {
                if let Some((f, v)) = device::initial_state(p, slot) {
                    init_frame = Some(f);
                    init_vars = v;
                }
            }
        }

        // 当前值：listen 从监听表；read 真机读；写能力取记忆（含参数级兜底）
        let value = if cap.kind == "listen" {
            state
                .values
                .lock()
                .ok()
                .and_then(|m| m.get(&format!("{}:{}", p.pack.id, key)).copied())
        } else if matches!(cap.kind.as_str(), "read" | "read_write") {
            device::read_value(&loaded.dir, key).ok()
        } else if let Some(param) = &cap.param {
            match memo_vars.get(param).map(|v| *v as i64) {
                Some(v) => Some(v),
                None => match mem::peek(&format!("{}:{}", p.pack.id, param)) {
                    Some(v) => Some(v),
                    None => init_vars.get(param).map(|v| *v as i64),
                },
            }
        } else {
            None
        };
        if value.is_some()
            && memo_frame.is_none()
            && init_vars.contains_key(cap.param.as_deref().unwrap_or(""))
        {
            from_initial = true;
        }

        // 整帧动作/开关：当前记忆落在哪一帧（关灯帧不写记忆，用 off 标志判断）
        let frame_is_off = cap
            .frame
            .as_ref()
            .and_then(|f| p.frames.get(f))
            .map(|f| f.off)
            .unwrap_or(false);
        let selected = if frame_is_off {
            memo_off
        } else if cap.restore.is_some() {
            !memo_off && !memo_vars.is_empty()
        } else {
            match (&cap.frame, &memo_frame) {
                (Some(f), Some(m)) => f == m,
                (Some(f), None) => {
                    // 没有记忆但有 initial：高亮"设备包默认值"那一帧
                    let hit = init_frame.as_deref() == Some(f.as_str());
                    if hit {
                        from_initial = true;
                    }
                    hit
                }
                _ => false,
            }
        };

        out.push(CapInfo {
            pack: p.pack.id.clone(),
            key: key.clone(),
            name: cap.name.clone().unwrap_or_else(|| key.clone()),
            kind: cap.kind.clone(),
            unit: cap
                .field
                .as_ref()
                .and_then(|f| f.unit.clone())
                .or(cap.unit.clone()),
            hint: cap.ui_hint.clone(),
            param: cap.param.clone(),
            group: cap.group.clone(),
            order: cap.order.unwrap_or(50),
            choices,
            min,
            max,
            value,
            selected,
            from_initial,
        });
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

#[tauri::command]
fn capabilities(
    webview: tauri::Webview,
    pack_id: String,
    state: tauri::State<'_, AppState>,
) -> Vec<CapInfo> {
    if ensure_main(&webview).is_err() {
        return Vec::new();
    }
    collect_caps(&state, &pack_id)
}

// ---------------------------------------------------------------- 设备窗口命令（沙箱内）

/// 设备界面能看到的只有**自己**那个包的能力
#[tauri::command]
fn dev_caps(webview: tauri::Webview, state: tauri::State<'_, AppState>) -> Vec<CapInfo> {
    let Ok(pack_id) = caller_pack(&webview, &state) else {
        return Vec::new();
    };
    collect_caps(&state, &pack_id)
}

/// 设备界面轮询自己的 listen 能力（电量等）
#[tauri::command]
fn dev_listen(webview: tauri::Webview, state: tauri::State<'_, AppState>) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let Ok(pack_id) = caller_pack(&webview, &state) else {
        return out;
    };
    let Ok(packs) = state.packs.lock() else {
        return out;
    };
    let Some(loaded) = packs.iter().find(|p| p.pack.pack.id == pack_id) else {
        return out;
    };
    let Ok(values) = state.values.lock() else {
        return out;
    };
    for (key, cap) in &loaded.pack.capabilities {
        if cap.kind != "listen" {
            continue;
        }
        if let Some(v) = values.get(&format!("{}:{}", pack_id, key)) {
            out.insert(key.clone(), *v);
        }
    }
    out
}

#[tauri::command]
fn dev_get(
    webview: tauri::Webview,
    cap: String,
    state: tauri::State<'_, AppState>,
) -> Result<i64, String> {
    let pack_id = caller_pack(&webview, &state)?;
    let dir = pack_dir_of(&state, &pack_id)?;
    device::read_value(&dir, &cap)
}

#[tauri::command]
fn dev_set(
    webview: tauri::Webview,
    cap: String,
    value: i64,
    state: tauri::State<'_, AppState>,
) -> Result<i64, String> {
    let pack_id = caller_pack(&webview, &state)?;
    let dir = pack_dir_of(&state, &pack_id)?;
    let code = device::run_set(&device::SetOptions {
        pack_dir: dir.clone(),
        cap: cap.clone(),
        value,
        yes: true,
    });
    if code != 0 {
        return Err(format!("写入失败（代码 {code}）"));
    }
    device::read_value(&dir, &cap)
}

#[tauri::command]
fn dev_action(
    webview: tauri::Webview,
    cap: String,
    vars: HashMap<String, u8>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let pack_id = caller_pack(&webview, &state)?;
    let dir = pack_dir_of(&state, &pack_id)?;
    device::run_action(&dir, &cap, vars.into_iter().collect())
}

/// 「恢复初始状态」：把设备包 [initial.<slot>] 发给设备（设备界面调用）。
/// 只有用户点击时才会执行，和"打开应用不写设备"不冲突。
#[tauri::command]
fn dev_reset(
    webview: tauri::Webview,
    slot: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let pack_id = caller_pack(&webview, &state)?;
    let dir = pack_dir_of(&state, &pack_id)?;
    device::apply_initial(&dir, &slot)
}

/// 设备包声明的设备元信息（设备界面用它决定"显示实时值还是上次设置"）。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevInfo {
    pub pack_id: String,
    pub name: String,
    pub vendor: String,
    pub model: String,
    /// 设备能否读回真实状态
    pub readable: bool,
    pub has_ui: bool,
    /// 当前连接情况（不打开设备，只枚举）
    pub connection: ConnectionInfo,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInfo {
    /// connected | wrong_bus | not_found
    pub state: String,
    /// 当前传输（usb / bluetooth …）
    pub bus: Option<String>,
    pub product: Option<String>,
    /// 当前传输是否在设备包允许的配置传输里
    pub configurable: bool,
}

#[tauri::command]
fn dev_info(webview: tauri::Webview, state: tauri::State<'_, AppState>) -> Result<DevInfo, String> {
    let pack_id = caller_pack(&webview, &state)?;
    let packs = state.packs.lock().map_err(|_| "状态锁失败".to_string())?;
    let p = packs
        .iter()
        .find(|x| x.pack.pack.id == pack_id)
        .ok_or_else(|| format!("找不到设备包 {pack_id}"))?;
    let connection = match crosshid::hid::probe(&p.pack) {
        crosshid::hid::Probe::Connected { bus, product } => ConnectionInfo {
            state: "connected".into(),
            bus: Some(bus),
            product,
            configurable: true,
        },
        crosshid::hid::Probe::WrongBus { bus } => ConnectionInfo {
            state: "wrong_bus".into(),
            bus: bus.first().cloned(),
            product: None,
            configurable: false,
        },
        crosshid::hid::Probe::NotFound => ConnectionInfo {
            state: "not_found".into(),
            bus: None,
            product: None,
            configurable: false,
        },
    };
    Ok(DevInfo {
        pack_id: p.pack.pack.id.clone(),
        name: p.pack.pack.name.clone(),
        vendor: p.pack.device.vendor.clone(),
        model: p.pack.device.model.clone(),
        readable: p.pack.device.readable,
        has_ui: std::path::Path::new(&p.dir)
            .join("ui")
            .join("index.html")
            .is_file(),
        connection,
    })
}

// ---------------------------------------------------------------- 打开设备界面

// ---------------------------------------------------------------- 主窗口其余命令

/// 批量取所有 listen 能力的当前值（前端轮询用，轻量）
#[tauri::command]
fn listen_values(
    webview: tauri::Webview,
    state: tauri::State<'_, AppState>,
) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    if ensure_main(&webview).is_err() {
        return out;
    }
    let Ok(packs) = state.packs.lock() else {
        return out;
    };
    let Ok(values) = state.values.lock() else {
        return out;
    };
    for p in packs.iter() {
        for (key, cap) in &p.pack.capabilities {
            if cap.kind != "listen" {
                continue;
            }
            let k = format!("{}:{}", p.pack.pack.id, key);
            if let Some(v) = values.get(&k) {
                out.insert(k, *v);
            }
        }
    }
    out
}

#[tauri::command]
fn get_value(
    webview: tauri::Webview,
    pack_id: String,
    cap: String,
    state: tauri::State<'_, AppState>,
) -> Result<i64, String> {
    ensure_main(&webview)?;
    let dir = pack_dir_of(&state, &pack_id)?;
    device::read_value(&dir, &cap)
}

#[tauri::command]
fn set_value(
    webview: tauri::Webview,
    pack_id: String,
    cap: String,
    value: i64,
    state: tauri::State<'_, AppState>,
) -> Result<i64, String> {
    ensure_main(&webview)?;
    let dir = pack_dir_of(&state, &pack_id)?;
    let code = device::run_set(&device::SetOptions {
        pack_dir: dir.clone(),
        cap: cap.clone(),
        value,
        yes: true,
    });
    if code != 0 {
        return Err(format!("写入失败（代码 {code}）"));
    }
    device::read_value(&dir, &cap)
}

#[tauri::command]
fn do_action(
    webview: tauri::Webview,
    pack_id: String,
    cap: String,
    vars: HashMap<String, u8>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    ensure_main(&webview)?;
    let dir = pack_dir_of(&state, &pack_id)?;
    device::run_action(&dir, &cap, vars.into_iter().collect())
}

// ---------------------------------------------------------------- 托盘

fn install_tray(app: &tauri::AppHandle, state: &AppState) -> tauri::Result<()> {
    let menu = Menu::new(app)?;
    let mut actions: HashMap<String, Action> = HashMap::new();
    let mut n = 0usize;

    let packs = state.packs.lock().unwrap();
    for (pi, loaded) in packs.iter().enumerate() {
        let sub = Submenu::new(app, loaded.pack.pack.name.clone(), true)?;
        for node in crosshid::tray::plan_pack(pi, &loaded.pack) {
            match node {
                MenuNode::Item { label, action } => {
                    let id = format!("act:{n}");
                    n += 1;
                    actions.insert(id.clone(), action);
                    sub.append(&MenuItem::with_id(app, id, label, true, None::<&str>)?)?;
                }
                MenuNode::Sub { title, items } => {
                    let ss = Submenu::new(app, title, true)?;
                    for (label, action) in items {
                        let id = format!("act:{n}");
                        n += 1;
                        actions.insert(id.clone(), action);
                        ss.append(&MenuItem::with_id(app, id, label, true, None::<&str>)?)?;
                    }
                    sub.append(&ss)?;
                }
            }
        }
        menu.append(&sub)?;
    }
    drop(packs);

    menu.append(&PredefinedMenuItem::separator(app)?)?;
    // 下面两项不经过 Action 表，直接由托盘事件处理
    menu.append(&MenuItem::with_id(
        app,
        "ui:settings",
        "设置…",
        true,
        None::<&str>,
    )?)?;
    menu.append(&MenuItem::with_id(
        app,
        "ui:datadir",
        "打开数据目录",
        true,
        None::<&str>,
    )?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let quit_id = format!("act:{n}");
    actions.insert(quit_id.clone(), Action::Quit);
    menu.append(&MenuItem::with_id(
        app,
        quit_id,
        "退出",
        true,
        None::<&str>,
    )?)?;

    *state.actions.lock().unwrap() = actions;

    // 复用容器画的电池图标
    let (rgba, w, h) = crosshid::tray::battery_rgba(-1);
    let icon = tauri::image::Image::new_owned(rgba, w, h);

    let app_handle = app.clone();
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("CrossHid")
        .menu(&menu)
        .on_menu_event(move |_app, event| {
            let id = event.id().0.clone();
            let handle = app_handle.clone();
            std::thread::spawn(move || {
                // 设置 / 打开数据目录：不走 Action 表
                if id == "ui:settings" {
                    // 不用 eval（CSP 禁止），改成置标志位，前端定时取走
                    let st = handle.state::<AppState>();
                    st.want_settings
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    if let Some(w) = handle.get_webview_window("main") {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                    return;
                }
                if id == "ui:datadir" {
                    let _ = open_path(&settings::data_dir());
                    return;
                }
                let state = handle.state::<AppState>();
                let action = state.actions.lock().unwrap().get(&id).cloned();
                let Some(action) = action else { return };
                match action {
                    Action::Quit => handle.exit(0),
                    Action::PromoteIcon => {
                        crosshid::win_tray::promote_current_exe();
                    }
                    Action::Set { pack, cap, value } => {
                        let dir = {
                            let packs = state.packs.lock().unwrap();
                            packs.get(pack).map(|p| p.dir.clone())
                        };
                        if let Some(dir) = dir {
                            let _ = device::run_set(&device::SetOptions {
                                pack_dir: dir,
                                cap,
                                value,
                                yes: true,
                            });
                        }
                    }
                    Action::Frame { pack, cap, vars } => {
                        let dir = {
                            let packs = state.packs.lock().unwrap();
                            packs.get(pack).map(|p| p.dir.clone())
                        };
                        if let Some(dir) = dir {
                            let _ = device::run_action(&dir, &cap, vars);
                        }
                    }
                }
            });
        })
        .build(app)?;

    Ok(())
}

/// 定时把电量刷到托盘提示（值来自监听线程）
fn spawn_tray_refresh(app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let Some(tray) = app.tray_by_id("main") else {
            continue;
        };
        let state = app.state::<AppState>();
        let mut text = String::from("CrossHid");
        if let Ok(packs) = state.packs.lock() {
            for p in packs.iter() {
                for (key, cap) in &p.pack.capabilities {
                    if cap.kind != "listen" {
                        continue;
                    }
                    let k = format!("{}:{}", p.pack.pack.id, key);
                    if let Some(v) = state.values.lock().ok().and_then(|m| m.get(&k).copied()) {
                        let unit = cap
                            .field
                            .as_ref()
                            .and_then(|f| f.unit.clone())
                            .unwrap_or_default();
                        text.push_str(&format!(" · {} {}{}", p.pack.pack.name, v, unit));
                    }
                }
            }
        }
        let _ = tray.set_tooltip(Some(&text));
    });
}
// ---------------------------------------------------------------- 设备界面（嵌入主窗口）

/// 设备界面嵌在主窗口右侧面板里（子 Webview，而不是另开窗口）。
///
/// 子 Webview 有自己的 label（`device-<n>`），所以**鉴权仍然成立**：
/// 它只能调 `dev_*`，目标设备由 label→包 id 映射表决定。
///
/// 位置：左侧列表宽 260、头部 60、底部 32（与前端 CSS 保持一致）。
const SIDEBAR_W: f64 = 260.0;
const HEADER_H: f64 = 60.0;
const FOOTER_H: f64 = 32.0;

fn panel_rect(app: &tauri::AppHandle) -> (f64, f64, f64, f64) {
    let win = app.get_window("main");
    let (w, h) = match win {
        Some(win) => match (win.inner_size(), win.scale_factor()) {
            (Ok(s), Ok(scale)) if scale > 0.0 => (s.width as f64 / scale, s.height as f64 / scale),
            _ => (920.0, 660.0),
        },
        None => (920.0, 660.0),
    };
    (
        SIDEBAR_W,
        HEADER_H,
        (w - SIDEBAR_W).max(80.0),
        (h - HEADER_H - FOOTER_H).max(80.0),
    )
}

fn close_device_views(app: &tauri::AppHandle, state: &AppState) {
    let labels: Vec<String> = state
        .device_windows
        .lock()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    for label in labels {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.close();
        }
    }
    if let Ok(mut m) = state.device_windows.lock() {
        m.clear();
    }
}

fn embed_device_ui(app: &tauri::AppHandle, pack_id: &str) -> Result<(), String> {
    let state = app.state::<AppState>();

    // 已经嵌入同一个设备就不动
    {
        let map = state
            .device_windows
            .lock()
            .map_err(|_| "状态锁失败".to_string())?;
        if let Some((label, _)) = map.iter().find(|(_, id)| id.as_str() == pack_id) {
            if app.get_webview(label).is_some() {
                return Ok(());
            }
        }
    }
    close_device_views(app, &state);

    let n = state
        .device_seq
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let label = format!("{}{}", sandbox::DEVICE_PREFIX, n);

    let url = sandbox::device_url(pack_id, "index.html");
    let parsed = url.parse().map_err(|e| format!("URL 解析失败: {e}"))?;

    let window = app
        .get_window("main")
        .ok_or_else(|| "找不到主窗口".to_string())?;
    let (x, y, w, h) = panel_rect(app);
    eprintln!("[sandbox] 嵌入 {pack_id} label={label} rect=({x},{y},{w},{h})");

    window
        .add_child(
            tauri::webview::WebviewBuilder::new(label.clone(), tauri::WebviewUrl::External(parsed))
                .auto_resize(),
            tauri::LogicalPosition::new(x, y),
            tauri::LogicalSize::new(w, h),
        )
        .map_err(|e| {
            eprintln!("[sandbox] add_child 失败: {e}");
            format!("嵌入设备界面失败: {e}")
        })?;
    eprintln!("[sandbox] 子 Webview 已创建: {label}");

    if let Ok(mut map) = state.device_windows.lock() {
        map.insert(label, pack_id.to_string());
    }
    Ok(())
}

// ★ 必须是 async：同步命令会跑在主线程上，而 add_child 需要回主线程创建 WebView2，
//   两者相遇会死锁（实测：调用后既不成功也不返回）。
#[tauri::command]
async fn open_device_ui(
    webview: tauri::Webview,
    pack_id: String,
    app: tauri::AppHandle,
) -> Result<(), String> {
    ensure_main(&webview)?;
    let state = app.state::<AppState>();
    let dir = pack_dir_of(&state, &pack_id)?;
    if !std::path::Path::new(&dir)
        .join("ui")
        .join("index.html")
        .is_file()
    {
        return Err("该设备包没有 ui/index.html".into());
    }
    embed_device_ui(&app, &pack_id)
}

#[tauri::command]
async fn close_device_ui(app: tauri::AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    close_device_views(&app, &state);
    Ok(())
}
// ---------------------------------------------------------------- 入口

pub fn run() {
    // 托盘/CLI 模式下不打印日志；GUI 里日志走 stderr
    crosshid::device::QUIET.store(true, std::sync::atomic::Ordering::Relaxed);

    // WebView2 默认把 profile 放在 %LOCALAPPDATA%\dev.crosshid.app。
    // 实测某些机器上，exe 不在 C: 时 WebView2 无法使用 C: 上的 profile
    // （0x800700AA / os error 5）。这种情况下把 profile 放到 exe 旁边。
    #[cfg(windows)]
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        if let (Ok(exe), Some(local)) = (std::env::current_exe(), std::env::var_os("LOCALAPPDATA"))
        {
            let drive = |p: &std::path::Path| {
                p.components()
                    .next()
                    .map(|c| c.as_os_str().to_ascii_lowercase())
            };
            if let (Some(exe_dir), Some(exe_drive)) = (exe.parent(), drive(&exe)) {
                if drive(std::path::Path::new(&local)) != Some(exe_drive) {
                    let profile = exe_dir.join("webview2");
                    let _ = std::fs::create_dir_all(&profile);
                    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &profile);
                }
            }
        }
    }

    tauri::Builder::default()
        // 设备界面的资源只从各设备自己的 ui/ 目录取（见 sandbox.rs）
        .register_uri_scheme_protocol("crosshid", |ctx, request| {
            let app = ctx.app_handle();
            let state = app.state::<AppState>();
            let list: Vec<(String, std::path::PathBuf)> = state
                .packs
                .lock()
                .map(|v| {
                    v.iter()
                        .map(|p| (p.pack.pack.id.clone(), std::path::PathBuf::from(&p.dir)))
                        .collect()
                })
                .unwrap_or_default();
            sandbox::serve(&list, &request)
        })
        // 关主窗口 = 隐藏到托盘（悬浮窗/托盘继续常驻）；托盘「退出」才真正退出。
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(|app| {
            // 设备包只来自数据目录（settings 解析）；安装包不携带副本
            let state = AppState::load();
            app.manage(state);
            if std::env::var("CROSSHID_DEBUG_OVERLAY_EDITOR").is_ok() {
                app.state::<AppState>()
                    .want_overlay_editor
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            let handle = app.handle().clone();
            {
                let state = app.state::<AppState>();
                install_tray(&handle, &state)?;
            }
            spawn_tray_refresh(handle.clone());
            // 调试钩子：无人值守时自动打开设置弹层（正常使用不会触发）
            if std::env::var("CROSSHID_DEBUG_OPEN_SETTINGS").is_ok() {
                let h = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(4000));
                    let st = h.state::<AppState>();
                    st.want_settings
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                });
            }
            // 调试钩子：无人值守时自动打开某个设备界面（正常使用不会触发）
            // 调试钩子：无人值守时自动显示悬浮窗（正常使用不会触发）
            if std::env::var("CROSSHID_DEBUG_OVERLAY").is_ok() {
                if let Err(e) = overlay::toggle(&handle, true) {
                    eprintln!("[overlay] {e}");
                }
            }
            if let Ok(spec) = std::env::var("CROSSHID_DEBUG_OPEN_DEVICE") {
                // 支持 "pack-id?query" 形式（query 透传给设备页面，便于自检）
                let (id, query) = match spec.split_once('?') {
                    Some((a, b)) => (a.to_string(), Some(b.to_string())),
                    None => (spec.clone(), None),
                };
                let h = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let _ = query; // 嵌入模式暂不透传 query
                    match embed_device_ui(&h, &id) {
                        Ok(()) => eprintln!("[sandbox] 已打开设备界面: {id}"),
                        Err(e) => eprintln!("[sandbox] 打开失败: {e}"),
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            packs,
            devices_dir,
            ui_take_request,
            settings_get,
            settings_scan,
            settings_apply,
            settings_reset,
            settings_open_dir,
            app_restart,
            capabilities,
            listen_values,
            get_value,
            set_value,
            do_action,
            open_device_ui,
            close_device_ui,
            overlay::overlay_start_drag,
            overlay::overlay_catalog,
            overlay::overlay_state,
            overlay::overlay_action,
            overlay::overlay_asset,
            overlay::overlay_toggle,
            overlay::overlay_set_interactive,
            overlay::overlay_get,
            overlay::overlay_save,
            dev_caps,
            dev_listen,
            dev_get,
            dev_set,
            dev_action,
            dev_reset,
            dev_info
        ])
        .run(tauri::generate_context!())
        .expect("Tauri 启动失败");
}

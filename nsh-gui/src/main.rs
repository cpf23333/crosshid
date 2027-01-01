#![cfg_attr(windows, windows_subsystem = "windows")]

//! CrossHid × NSH 迁移试验：Rust host（引擎桥）+ TSX 主窗口。

mod battery_history;
mod device_http;
mod dw_text;
mod monitor_identity;
mod pack_manager;
mod taskbar_strip;

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crosshid::caps::CapInfo;
use crosshid::pack::{self, DevicePack};
use crosshid::{device, listener, settings};
use nsh_engine::{HostCall, HostChannel};
use nsh_platform_windows::{
    AppOptions, AppSource, AppView, AssetBase, Bundle, run_app, set_ui_sets,
};
use serde::Serialize;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GWL_EXSTYLE, GetMessageW, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST,
    LWA_ALPHA, MSG, SW_HIDE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
};

struct LoadedPack {
    dir: String,
    pack: Arc<DevicePack>,
}

struct State {
    packs: Arc<Mutex<Vec<LoadedPack>>>,
    /// Current generation's listener values. Hot reload swaps in a fresh Values
    /// map so superseded listener threads cannot overwrite new readings.
    values: Arc<Mutex<listener::Values>>,
    appviews_started: Arc<AtomicBool>,
    appview_hwnds: Arc<Mutex<Vec<(String, usize, usize)>>>,
    appview_visible: Arc<AtomicBool>,
    appview_click_through: Arc<AtomicBool>,
    chdl_started: Arc<AtomicBool>,
    chdl_visible: Arc<AtomicBool>,
    chdl_hwnd: Arc<Mutex<Option<usize>>>,
    /// The currently active device HTML page: (unguessable token, bound pack id).
    /// Device-page host calls must present this token; a stale page from an
    /// earlier selection is refused instead of being routed to the new pack.
    device_session: Arc<Mutex<Option<(String, String)>>>,
}

impl State {
    fn load() -> Self {
        let _ = settings::ensure_dirs();
        let packs = load_loaded_packs();
        Self {
            values: Arc::new(Mutex::new(listener::spawn_all(
                packs.iter().map(|p| p.pack.clone()).collect(),
            ))),
            packs: Arc::new(Mutex::new(packs)),
            appviews_started: Arc::new(AtomicBool::new(false)),
            appview_hwnds: Arc::new(Mutex::new(Vec::new())),
            appview_visible: Arc::new(AtomicBool::new(false)),
            appview_click_through: Arc::new(AtomicBool::new(false)),
            chdl_started: Arc::new(AtomicBool::new(false)),
            chdl_visible: Arc::new(AtomicBool::new(false)),
            chdl_hwnd: Arc::new(Mutex::new(None)),
            device_session: Arc::new(Mutex::new(None)),
        }
    }

    fn current_values(&self) -> listener::Values {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Re-read `<data_dir>/devices` without restarting the process. Used after
    /// installing/updating device packs so the UI, tray plan, diagnostics and
    /// taskbar strip observe the new pack set immediately.
    fn reload_packs(&self) -> usize {
        let (dirs, _hint) = pack::discover_dirs_verbose();
        self.reload_packs_from_dirs(dirs)
    }

    fn reload_packs_from_dirs(&self, dirs: impl IntoIterator<Item = String>) -> usize {
        let new_packs = load_loaded_packs_from_dirs(dirs);
        let count = new_packs.len();
        let new_values = listener::spawn_all(new_packs.iter().map(|p| p.pack.clone()).collect());
        {
            let mut packs = self.packs.lock().unwrap_or_else(|e| e.into_inner());
            *packs = new_packs;
        }
        {
            let mut values = self.values.lock().unwrap_or_else(|e| e.into_inner());
            *values = new_values;
        }
        *self
            .device_session
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        count
    }
}

fn load_loaded_packs() -> Vec<LoadedPack> {
    let (dirs, _hint) = pack::discover_dirs_verbose();
    load_loaded_packs_from_dirs(dirs)
}

fn load_loaded_packs_from_dirs(dirs: impl IntoIterator<Item = String>) -> Vec<LoadedPack> {
    let mut packs = Vec::new();
    for dir in dirs {
        let path = format!("{}/device.toml", dir.trim_end_matches(['/', '\\']));
        if let Ok(p) = pack::load(&path)
            && pack::validate(&p).is_empty()
        {
            packs.push(LoadedPack {
                dir,
                pack: Arc::new(p),
            });
        }
    }
    packs
}

#[cfg(test)]
fn taskbar_test_state() -> Arc<State> {
    taskbar_test_state_with(Vec::new())
}

#[cfg(test)]
fn taskbar_test_state_with(packs: Vec<(String, Arc<DevicePack>)>) -> Arc<State> {
    Arc::new(State {
        packs: Arc::new(Mutex::new(
            packs
                .into_iter()
                .map(|(dir, pack)| LoadedPack { dir, pack })
                .collect(),
        )),
        values: Arc::new(Mutex::new(Arc::new(Mutex::new(
            std::collections::HashMap::new(),
        )))),
        appviews_started: Arc::new(AtomicBool::new(false)),
        appview_hwnds: Arc::new(Mutex::new(Vec::new())),
        appview_visible: Arc::new(AtomicBool::new(false)),
        appview_click_through: Arc::new(AtomicBool::new(false)),
        chdl_started: Arc::new(AtomicBool::new(false)),
        chdl_visible: Arc::new(AtomicBool::new(false)),
        chdl_hwnd: Arc::new(Mutex::new(None)),
        device_session: Arc::new(Mutex::new(None)),
    })
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PackInfo {
    id: String,
    name: String,
    vendor: String,
    model: String,
    device_type: Option<String>,
    pack_icon: bool,
    source: String,
    trusted: bool,
    trust_mode: String,
    readable: bool,
    writable: bool,
    operable: bool,
    battery: bool,
    charging_status: bool,
    capability_names: Vec<String>,
    notes: String,
    has_ui: bool,
    ui_mode: String,
    supported_here: bool,
    unsupported_reason: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    data_dir: String,
    devices_dir: String,
    source: String,
    portable: bool,
    pack_count: usize,
    env_override: bool,
    settings_file: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApplyResult {
    data_dir: String,
    devices_dir: String,
    changed: bool,
    migrated_state: Option<String>,
    pack_count: usize,
}

fn env_override() -> bool {
    std::env::var("CROSSHID_DATA_DIR")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

fn settings_view() -> SettingsView {
    SettingsView {
        data_dir: settings::data_dir().to_string_lossy().to_string(),
        devices_dir: settings::devices_dir().to_string_lossy().to_string(),
        source: settings::data_dir_source().to_string(),
        portable: settings::load().portable,
        pack_count: settings::pack_count(),
        env_override: env_override(),
        settings_file: settings::settings_path().to_string_lossy().to_string(),
    }
}

fn settings_apply(path: &str) -> Result<ApplyResult, String> {
    let raw = path.trim();
    if raw.is_empty() {
        return Err("数据目录不能为空".into());
    }
    if env_override() {
        return Err("环境变量 CROSSHID_DATA_DIR 正在覆盖配置，改 settings.toml 不会生效。请先清除该环境变量。".into());
    }
    let new_dir = std::path::PathBuf::from(raw);
    std::fs::create_dir_all(new_dir.join("devices"))
        .map_err(|e| format!("创建 devices 目录失败: {e}"))?;
    let _ = std::fs::create_dir_all(new_dir.join("backup"));
    let old_dir = settings::data_dir();
    let changed = old_dir != new_dir;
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

fn settings_reset() -> Result<ApplyResult, String> {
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

fn pack_list(state: &State) -> Vec<PackInfo> {
    state
        .packs
        .lock()
        .unwrap()
        .iter()
        .map(|p| {
            let id = p.pack.pack.id.clone();
            let source = pack_manager::source_for(&id);
            let trust = pack_manager::trust_state(&id, std::path::Path::new(&p.dir), &source);
            let caps = &p.pack.capabilities;
            let writable = caps
                .values()
                .any(|c| matches!(c.kind.as_str(), "write" | "read_write" | "table"));
            let operable = caps.values().any(|c| c.kind == "action");
            let unit_is = |unit: &str| {
                caps.values().any(|c| {
                    c.kind == "listen"
                        && c.field.as_ref().and_then(|f| f.unit.as_deref()) == Some(unit)
                })
            };
            let battery = unit_is("%");
            let charging_status = unit_is("charge");
            let mut capability_names: Vec<String> = Vec::new();
            for (key, cap) in caps {
                let name = cap
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(key);
                if !capability_names
                    .iter()
                    .any(|existing| existing.as_str() == name)
                {
                    capability_names.push(name.to_string());
                }
            }
            PackInfo {
                id,
                name: p.pack.pack.name.clone(),
                vendor: p.pack.device.vendor.clone(),
                model: p.pack.device.model.clone(),
                device_type: p.pack.device.r#type.clone(),
                pack_icon: p
                    .pack
                    .ui
                    .as_ref()
                    .and_then(|u| u.taskbar.as_ref())
                    .and_then(|tb| tb.icon.as_deref())
                    .is_some_and(|raw| !raw.trim().is_empty()),
                source,
                trusted: trust.trusted,
                trust_mode: trust.mode,
                readable: p.pack.device.readable,
                writable,
                operable,
                battery,
                charging_status,
                capability_names,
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
                supported_here: crosshid::platform::supported_here(&p.pack),
                unsupported_reason: crosshid::platform::unsupported_reason(&p.pack),
            }
        })
        .collect()
}

fn inline_mime(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Resolve a relative URL inside the device pack's `ui/` directory; never escape `ui/`.
fn resolve_ui_file(
    ui: &std::path::Path,
    base: &std::path::Path,
    raw: &str,
) -> Option<std::path::PathBuf> {
    let raw = raw.trim().trim_matches(['"', '\'']);
    if raw.is_empty()
        || raw.starts_with('#')
        || raw.starts_with("data:")
        || raw.starts_with("blob:")
        || raw.starts_with("http:")
        || raw.starts_with("https:")
        || raw.starts_with("//")
        || raw.starts_with("asset:")
        || raw.starts_with("nsh:")
    {
        return None;
    }
    let clean = raw.split(['?', '#']).next()?.trim();
    if clean.is_empty() {
        return None;
    }
    let candidate = if std::path::Path::new(clean).is_absolute() {
        std::path::PathBuf::from(clean)
    } else {
        base.join(clean)
    };
    let root = ui.canonicalize().ok()?;
    let resolved = candidate.canonicalize().ok()?;
    (resolved.starts_with(&root) && resolved.is_file()).then_some(resolved)
}

fn data_uri_for(
    ui: &std::path::Path,
    base: &std::path::Path,
    raw: &str,
    max_bytes: u64,
) -> Option<String> {
    let path = resolve_ui_file(ui, base, raw)?;
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    use base64::Engine as _;
    Some(format!(
        "data:{};base64,{}",
        inline_mime(&path),
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

fn attr_value(tag: &str, name: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(
        r#"(?i)\b{}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#,
        regex::escape(name)
    ))
    .ok()?;
    let caps = re.captures(tag)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .or_else(|| caps.get(3))
        .map(|m| m.as_str().to_string())
}

fn inline_css_urls(css: &str, ui: &std::path::Path, base: &std::path::Path) -> String {
    let Ok(re) = regex::Regex::new(r#"(?i)url\(\s*(?:"([^"]*)"|'([^']*)'|([^)\s]+))\s*\)"#) else {
        return css.to_string();
    };
    re.replace_all(css, |caps: &regex::Captures| {
        let raw = caps
            .get(1)
            .or_else(|| caps.get(2))
            .or_else(|| caps.get(3))
            .map(|m| m.as_str())
            .unwrap_or("");
        match data_uri_for(ui, base, raw, 8 * 1024 * 1024) {
            Some(uri) => format!("url(\"{uri}\")"),
            None => caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string(),
        }
    })
    .into_owned()
}

/// Inline the device pack's local HTML assets: linked CSS/JS, CSS `url(...)`, and media `src`.
///
/// Tauri used a `crosshid://` asset origin. NSH's `<WebView html=...>` has no equivalent
/// app-local scheme here, so local static resources are embedded as data URLs. Remote/data
/// URLs and missing files are left untouched; paths escaping `ui/` are rejected.
fn inline_pack_html(dir: &str) -> Result<String, String> {
    let ui = std::path::Path::new(dir).join("ui");
    let html = std::fs::read_to_string(ui.join("index.html"))
        .map_err(|e| format!("读取设备界面失败: {e}"))?;

    // <link rel="stylesheet" href="..."> -> <style>...</style>
    let link_re = regex::Regex::new(r#"(?is)<link\b[^>]*>"#).unwrap();
    let mut html = link_re
        .replace_all(&html, |caps: &regex::Captures| {
            let tag = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let rel = attr_value(tag, "rel")
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !rel.split_whitespace().any(|x| x == "stylesheet") {
                return tag.to_string();
            }
            let Some(href) = attr_value(tag, "href") else {
                return tag.to_string();
            };
            let Some(path) = resolve_ui_file(&ui, &ui, &href) else {
                return tag.to_string();
            };
            let Ok(css) = std::fs::read_to_string(&path) else {
                return tag.to_string();
            };
            let base = path.parent().unwrap_or(&ui);
            let css = inline_css_urls(&css, &ui, base);
            format!("<style>\n{css}\n</style>")
        })
        .into_owned();

    // <style> blocks: resolve CSS url(...) relative to ui/.
    let style_re = regex::Regex::new(r#"(?is)(<style\b[^>]*>)(.*?)(</style>)"#).unwrap();
    html = style_re
        .replace_all(&html, |caps: &regex::Captures| {
            let open = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let body = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let close = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            format!("{open}{}{close}", inline_css_urls(body, &ui, &ui))
        })
        .into_owned();

    // <script src="...">...</script> -> inline local scripts.
    let script_re = regex::Regex::new(r#"(?is)<script\b([^>]*)>(.*?)</script>"#).unwrap();
    html = script_re
        .replace_all(&html, |caps: &regex::Captures| {
            let attrs = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let Some(src) = attr_value(attrs, "src") else {
                return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string();
            };
            let Some(path) = resolve_ui_file(&ui, &ui, &src) else {
                return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string();
            };
            let Ok(js) = std::fs::read_to_string(&path) else {
                return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string();
            };
            let js = js.replace("</script>", "<\\/script>");
            let type_attr = attr_value(attrs, "type")
                .map(|t| format!(" type=\"{t}\""))
                .unwrap_or_default();
            format!("<script{type_attr}>\n{js}\n</script>")
        })
        .into_owned();

    // Media src attributes inside HTML tags: data URI for local files.
    let media_re = regex::Regex::new(r#"(?is)<(?:img|source|video|audio)\b[^>]*>"#).unwrap();
    html = media_re
        .replace_all(&html, |caps: &regex::Captures| {
            let tag = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let src_re =
                regex::Regex::new(r#"(?i)\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap();
            src_re
                .replace(tag, |c: &regex::Captures| {
                    let raw = c
                        .get(1)
                        .or_else(|| c.get(2))
                        .or_else(|| c.get(3))
                        .map(|m| m.as_str())
                        .unwrap_or("");
                    match data_uri_for(&ui, &ui, raw, 8 * 1024 * 1024) {
                        Some(uri) => format!("src=\"{uri}\""),
                        None => c.get(0).map(|m| m.as_str()).unwrap_or("").to_string(),
                    }
                })
                .into_owned()
        })
        .into_owned();

    Ok(html)
}

fn pack_dir(state: &State, pack_id: &str) -> Option<String> {
    state
        .packs
        .lock()
        .unwrap()
        .iter()
        .find(|p| p.pack.pack.id == pack_id)
        .map(|p| p.dir.clone())
}

fn collect_caps(state: &State, pack_id: &str) -> Vec<CapInfo> {
    let packs = state.packs.lock().unwrap();
    let Some(loaded) = packs.iter().find(|p| p.pack.pack.id == pack_id) else {
        return Vec::new();
    };
    let values = state.current_values();
    crosshid::caps::collect_caps(&loaded.pack, &loaded.dir, &values)
}

fn str_arg(call: &HostCall, key: &str) -> Option<String> {
    call.data()
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn new_device_session() -> String {
    use std::hash::BuildHasher;
    use std::sync::atomic::AtomicU64;
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let seed = (now, pid, seq);
    let a = std::collections::hash_map::RandomState::new().hash_one((seed, 0u8));
    let b = std::collections::hash_map::RandomState::new().hash_one((seed, 1u8));
    format!("{a:016x}{b:016x}")
}

/// Resolve the target pack for a device host call.
///
/// Device HTML (`session` present) is bound to the page's own token and pack;
/// calls without a token are only the trusted main-window control path
/// (`pack` argument). A stale/invalid device token is rejected, never routed
/// to a newly selected pack.
fn device_pack_for_call(state: &State, call: &HostCall, main_arg: &str) -> Result<String, String> {
    if let Some(session) = str_arg(call, "session") {
        let guard = state
            .device_session
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        return match guard.as_ref() {
            Some((token, pack)) if token == &session => Ok(pack.clone()),
            _ => Err("设备页面会话无效或已过期".into()),
        };
    }
    str_arg(call, main_arg).ok_or_else(|| format!("缺少 {main_arg}"))
}

fn install_overlay_handlers(channel: &HostChannel, state: Arc<State>, pack: String) {
    {
        let s = state.clone();
        let p = pack.clone();
        channel.handle("ov.info", move |call| {
            let packs = s.packs.lock().unwrap();
            if let Some(l) = packs.iter().find(|x| x.pack.pack.id == p) {
                call.resolve(serde_json::json!({
                    "id": l.pack.pack.id,
                    "name": l.pack.pack.name,
                    "vendor": l.pack.device.vendor,
                    "model": l.pack.device.model,
                    "readable": l.pack.device.readable
                }));
            } else {
                call.reject("没有这个设备包");
            }
        });
    }
    {
        let s = state.clone();
        let p = pack.clone();
        channel.handle("ov.caps", move |call| {
            call.resolve(serde_json::to_value(collect_caps(&s, &p)).unwrap_or_default());
        });
    }
    {
        let s = state.clone();
        let p = pack.clone();
        channel.handle("ov.listen", move |call| {
            let mut out = serde_json::Map::new();
            let packs = s.packs.lock().unwrap();
            if let Some(l) = packs.iter().find(|x| x.pack.pack.id == p) {
                let values_arc = s.current_values();
                let values = values_arc.lock().unwrap();
                for (key, cap) in &l.pack.capabilities {
                    if cap.kind == "listen"
                        && let Some(v) = values.get(&format!("{}:{}", p, key))
                    {
                        out.insert(key.clone(), serde_json::json!(v));
                    }
                }
            }
            call.resolve(serde_json::Value::Object(out));
        });
    }
    {
        let s = state.clone();
        let p = pack.clone();
        channel.handle("ov.set", move |call| {
            let (Some(cap), Some(value)) = (
                str_arg(&call, "cap"),
                call.data().get("value").and_then(|v| v.as_i64()),
            ) else {
                return call.reject("缺少 cap/value");
            };
            let Some(dir) = pack_dir(&s, &p) else {
                return call.reject("没有这个设备包");
            };
            let code = device::run_set(&device::SetOptions {
                pack_dir: dir,
                cap,
                value,
                yes: true,
            });
            if code == 0 {
                call.resolve(serde_json::json!({ "ok": true }));
            } else {
                call.reject(format!("写入失败（代码 {code}）"));
            }
        });
    }
    {
        let s = state.clone();
        let p = pack.clone();
        channel.handle("ov.action", move |call| {
            let Some(cap) = str_arg(&call, "cap") else {
                return call.reject("缺少 cap");
            };
            let Some(dir) = pack_dir(&s, &p) else {
                return call.reject("没有这个设备包");
            };
            let mut vars: std::collections::BTreeMap<String, u8> = Default::default();
            let mut bad_param: Option<String> = None;
            if let Some(obj) = call.data().get("vars").and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    match v.as_i64().and_then(|n| u8::try_from(n).ok()) {
                        Some(n) => {
                            vars.insert(k.clone(), n);
                        }
                        None => {
                            bad_param = Some(k.clone());
                            break;
                        }
                    }
                }
            }
            if let Some(k) = bad_param {
                return call.reject(format!("参数 {k} 超出 u8"));
            }
            match device::run_action(&dir, &cap, vars) {
                Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
                Err(e) => call.reject(e),
            }
        });
    }
}

/// 运行时资源根目录：安装版是 exe 所在目录（`ui/bundle.js` 在旁边），
/// 开发时是源码 crate 目录（`ui/.nsh/out/bundle.js`）。可用 `CROSSHID_NSH_HOME` 显式覆盖。
fn runtime_root() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("CROSSHID_NSH_HOME") {
        return std::path::PathBuf::from(dir);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && (dir.join("ui/bundle.js").is_file() || dir.join("ui/.nsh/out/bundle.js").is_file())
    {
        return dir.to_path_buf();
    }
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// 主窗口 bundle 目录：安装版 `ui/`，开发版 `ui/.nsh/out`。
fn main_ui_out(root: &std::path::Path) -> std::path::PathBuf {
    for rel in ["ui", "ui/.nsh/out"] {
        let p = root.join(rel);
        if p.join("bundle.js").is_file() {
            return p;
        }
    }
    root.join("ui/.nsh/out")
}

/// 通用 AppView overlay bundle 目录：安装版 `ui-overlay/`，开发版 `ui-overlay/.nsh/out`。
fn overlay_ui_out(root: &std::path::Path) -> std::path::PathBuf {
    for rel in ["ui-overlay", "ui-overlay/.nsh/out"] {
        let p = root.join(rel);
        if p.join("bundle.js").is_file() {
            return p;
        }
    }
    root.join("ui-overlay/.nsh/out")
}

/// CHDL overlay 窗口的 TSX 外壳 bundle：安装版 `ui-overlay-chdl/`，开发版 `.nsh/out`。
fn chdl_ui_out(root: &std::path::Path) -> std::path::PathBuf {
    for rel in ["ui-overlay-chdl", "ui-overlay-chdl/.nsh/out"] {
        let p = root.join(rel);
        if p.join("bundle.js").is_file() {
            return p;
        }
    }
    root.join("ui-overlay-chdl/.nsh/out")
}

/// 应用 .ico：安装版 `icons/icon.ico`，开发版是 `nsh-gui/icons/icon.ico`。
fn app_icon_path(root: &std::path::Path) -> Option<std::path::PathBuf> {
    let p = root.join("icons/icon.ico");
    p.is_file().then_some(p)
}

fn asset_base(dir: &std::path::Path) -> Option<AssetBase> {
    let assets = dir.join("assets");
    assets.is_dir().then_some(AssetBase::Directory(assets))
}

/// 真实引擎 per-pack AppView 悬浮窗（每个设备包一个顶层透明 AppView + 独立 QuickJS VM/HostChannel）。
/// 从主窗口的「每包 AppView 悬浮窗」按钮按需启动；线程独立跑 Win32 消息循环。
fn spawn_appview_overlays(state: Arc<State>) -> Result<(), String> {
    if state.appviews_started.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let root = runtime_root();
    let out = overlay_ui_out(&root);
    let overlay_asset_base = asset_base(&out);
    let code = match std::fs::read_to_string(out.join("bundle.js")) {
        Ok(v) => v,
        Err(e) => {
            state.appviews_started.store(false, Ordering::SeqCst);
            return Err(format!("读取 bundle 失败: {e}"));
        }
    };
    let declared = match std::fs::read_to_string(out.join("capabilities.json")) {
        Ok(v) => v,
        Err(e) => {
            state.appviews_started.store(false, Ordering::SeqCst);
            return Err(format!("读取 capabilities 失败: {e}"));
        }
    };
    let packs: Vec<(String, String)> = {
        let packs = state.packs.lock().unwrap();
        packs
            .iter()
            .filter(|l| !l.pack.capabilities.is_empty())
            .map(|l| (l.pack.pack.id.clone(), l.pack.pack.name.clone()))
            .collect()
    };
    let saved = load_appview_bounds();
    let count = packs.len();
    state.appview_visible.store(count > 0, Ordering::SeqCst);
    // 每个设备包一个独立线程：一个线程里只加载一个 AppView 的 bundle。
    // （实测同一线程里第二个 AppView 加载不同的自定义 bundle 时窗口会保持透明，
    //  改成每包独立线程后，自定义 TSX bundle 作为第二个包也能正常显示。）
    for (i, (pid, name)) in packs.into_iter().enumerate() {
        let s = state.clone();
        let code = code.clone();
        let declared = declared.clone();
        let overlay_asset_base = overlay_asset_base.clone();
        let (x, y, w, h) = saved
            .get(&pid)
            .map(|b| (b[0], b[1], b[2].max(120), b[3].max(80)))
            .unwrap_or((1500, 600 + i as i32 * 240, 400, 220));
        let thread_name = format!("crosshid-appview-{i}");
        if let Err(e) = std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                unsafe {
                    let _ = nsh_platform_windows::windows::Win32::System::Ole::OleInitialize(None);
                }
                let channel = HostChannel::new();
                install_overlay_handlers(&channel, s.clone(), pid.clone());
                let Some(dir) = pack_dir(&s, &pid) else {
                    eprintln!("[appview] 找不到包目录 {pid}");
                    return;
                };
                let (view_code, view_declared) = overlay_bundle_for_pack(&dir, &code, &declared);
                let mut bundle =
                    match Bundle::source(view_code).with_capabilities_json(Some(&view_declared)) {
                        Ok(b) => b,
                        Err(e) => {
                            eprintln!("[appview] {pid} bundle 解析失败: {e}");
                            return;
                        }
                    };
                match nsh_engine::parse_capabilities(&view_declared) {
                    Ok(caps) => bundle.policy.granted = Some(caps),
                    Err(e) => {
                        eprintln!("[appview] {pid} 能力解析失败: {e}");
                        return;
                    }
                }
                let view = match AppView::new(
                    None,
                    AppOptions {
                        app_id: "dev.crosshid.nsh.overlay".into(),
                        title: format!("CrossHid Overlay · {name}"),
                        size: (400, 220),
                        transparent: true,
                        skip_taskbar: true,
                        host: channel,
                        asset_base: overlay_asset_base,
                        ..Default::default()
                    },
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("[appview] AppView::new({pid}) 失败: {e}");
                        return;
                    }
                };
                view.load(bundle.into());
                unsafe {
                    let raw = view.hwnd().0;
                    let ex = GetWindowLongPtrW(raw, GWL_EXSTYLE);
                    SetWindowLongPtrW(raw, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE as isize);
                }
                view.show();
                unsafe {
                    let raw = view.hwnd().0;
                    let _ = SetWindowPos(raw, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
                    s.appview_hwnds
                        .lock()
                        .unwrap()
                        .push((pid.clone(), raw as usize, i));
                }
                eprintln!("[appview] {pid} 启动");
                let mut msg = MSG::default();
                unsafe {
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                drop(view);
            })
        {
            eprintln!("[appview] 启动 AppView 线程失败: {e}");
        }
    }
    if count > 0 {
        watch_appview_bounds(state.clone());
    }
    eprintln!("[appview] {count} 个 per-pack AppView 线程已启动");
    Ok(())
}

/// 设备包可以在自己的数据目录 `ui/overlay.js` 提供一个预编译的 NSH TSX overlay bundle，
/// 覆盖该包的通用 AppView overlay。可选的 `ui/overlay.capabilities.json` 声明它需要的权限；
/// 没有时沿用通用 overlay 的 capabilities（`ov.*` host 函数）。
fn overlay_bundle_for_pack(
    pack_dir: &str,
    generic_code: &str,
    generic_declared: &str,
) -> (String, String) {
    let ui = std::path::Path::new(pack_dir).join("ui");
    if let Ok(code) = std::fs::read_to_string(ui.join("overlay.js")) {
        eprintln!("[appview] 使用设备包自定义 overlay: {pack_dir}");
        let declared = std::fs::read_to_string(ui.join("overlay.capabilities.json"))
            .unwrap_or_else(|_| generic_declared.to_string());
        (code, declared)
    } else {
        (generic_code.to_string(), generic_declared.to_string())
    }
}

fn set_appviews_visible(state: &State, visible: bool) {
    let hwnds = state.appview_hwnds.lock().unwrap().clone();
    for (_pid, h, _idx) in &hwnds {
        unsafe {
            ShowWindow(*h as _, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
    state
        .appview_visible
        .store(visible && !hwnds.is_empty(), Ordering::SeqCst);
}

fn set_appviews_click_through(state: &State, enabled: bool) {
    let hwnds = state.appview_hwnds.lock().unwrap().clone();
    let flags = (WS_EX_LAYERED | WS_EX_TRANSPARENT) as isize;
    for (_pid, h, _idx) in &hwnds {
        unsafe {
            let raw = *h as _;
            let ex = GetWindowLongPtrW(raw, GWL_EXSTYLE);
            let next = if enabled { ex | flags } else { ex & !flags };
            SetWindowLongPtrW(raw, GWL_EXSTYLE, next);
            // 让新的扩展样式立即生效（不移动/不缩放/不改 z-order）。
            let _ = SetWindowPos(
                raw,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    state
        .appview_click_through
        .store(enabled && !hwnds.is_empty(), Ordering::SeqCst);
}

fn appview_bounds_path() -> std::path::PathBuf {
    settings::data_dir().join("nsh-overlays.json")
}

fn load_appview_bounds() -> std::collections::BTreeMap<String, [i32; 4]> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(appview_bounds_path()) else {
        return out;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return out;
    };
    if let Some(w) = v.get("windows").and_then(|w| w.as_object()) {
        for (pid, b) in w {
            let get = |k: &str| b.get(k).and_then(|x| x.as_i64()).map(|x| x as i32);
            if let (Some(x), Some(y), Some(width), Some(height)) =
                (get("x"), get("y"), get("width"), get("height"))
            {
                out.insert(pid.clone(), [x, y, width, height]);
            }
        }
    }
    out
}

fn save_appview_bounds(bounds: &std::collections::BTreeMap<String, [i32; 4]>) {
    let mut windows = serde_json::Map::new();
    for (pid, b) in bounds {
        windows.insert(
            pid.clone(),
            serde_json::json!({ "x": b[0], "y": b[1], "width": b[2], "height": b[3] }),
        );
    }
    let value = serde_json::json!({ "version": 1, "windows": windows });
    if let Ok(text) = serde_json::to_string_pretty(&value) {
        let _ = std::fs::write(appview_bounds_path(), text);
    }
}

fn watch_appview_bounds(state: Arc<State>) {
    std::thread::Builder::new()
        .name("crosshid-bounds".into())
        .spawn(move || {
            let mut last = load_appview_bounds();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(700));
                let handles = state.appview_hwnds.lock().unwrap().clone();
                let mut current = std::collections::BTreeMap::new();
                for (pid, h, _idx) in handles {
                    let mut rect: windows_sys::Win32::Foundation::RECT =
                        unsafe { std::mem::zeroed() };
                    unsafe {
                        if windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(
                            h as _, &mut rect,
                        ) != 0
                        {
                            let w = rect.right - rect.left;
                            let ht = rect.bottom - rect.top;
                            if w > 0 && ht > 0 {
                                current.insert(pid.clone(), [rect.left, rect.top, w, ht]);
                            }
                        }
                    }
                }
                if !current.is_empty() && current != last {
                    save_appview_bounds(&current);
                    last = current;
                }
            }
        })
        .ok();
}

fn overlay_layout_path() -> std::path::PathBuf {
    settings::data_dir().join(crosshid::overlay_layout::LAYOUT_FILE)
}

const CHDL_JS: &str = include_str!("../shared/chdl.js");
const CHDL_WORKER_JS: &str = include_str!("../shared/overlay-worker.js");
const CHDL_RUNTIME_JS: &str = include_str!("../ui-overlay-chdl/runtime.js");
const CHDL_CSS: &str = include_str!("../shared/overlay.css");

fn chdl_overlay_html() -> String {
    // chdl.js is an ES module upstream; turn it into a classic script so the whole
    // runtime can live in NSH's inline HTML as blob Workers (no module loading).
    let chdl = CHDL_JS
        .replace("export class ", "class ")
        .replace("export const ", "const ")
        .replace("export function ", "function ");
    let worker = CHDL_WORKER_JS.replace("import { encodeEvents } from \"./chdl.js\";", "");
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"/><style>{CHDL_CSS}</style></head>\
         <body><div id=\"root\"></div><div class=\"drag\" id=\"drag\" title=\"拖动悬浮窗\"></div>\
         <script id=\"chdl-worker\" type=\"text/plain\">{chdl}\n{worker}</script>\
         <script>\n{chdl}\n</script><script>\n{CHDL_RUNTIME_JS}\n</script></body></html>"
    )
}

fn apply_chdl_window(hwnd: usize) {
    let layout = crosshid::overlay_layout::load_from(&overlay_layout_path()).unwrap_or_default();
    let cfg = layout.window;
    let top = if cfg.topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    let alpha = (cfg.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    unsafe {
        let ex = GetWindowLongPtrW(hwnd as _, GWL_EXSTYLE);
        let mut next = ex | WS_EX_NOACTIVATE as isize;
        if cfg.interactive {
            next &= !(WS_EX_TRANSPARENT as isize);
        } else {
            next |= (WS_EX_TRANSPARENT | WS_EX_LAYERED) as isize;
        }
        if alpha < 255 {
            next |= WS_EX_LAYERED as isize;
        }
        if next != ex {
            SetWindowLongPtrW(hwnd as _, GWL_EXSTYLE, next);
        }
        if next & WS_EX_LAYERED as isize != 0 {
            let _ = SetLayeredWindowAttributes(hwnd as _, 0, alpha, LWA_ALPHA);
        }
        let _ = SetWindowPos(
            hwnd as _,
            top,
            cfg.x,
            cfg.y,
            cfg.width.max(64) as i32,
            cfg.height.max(64) as i32,
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// 创建 CHDL/wasm 透明 overlay 窗口（真正的透明悬浮窗渲染：WebView + chdl.js + 直接 wasm）。
fn spawn_chdl_overlay(state: Arc<State>) -> Result<(), String> {
    if state.chdl_started.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let root = runtime_root();
    let out = chdl_ui_out(&root);
    let code = std::fs::read_to_string(out.join("bundle.js")).map_err(|e| {
        state.chdl_started.store(false, Ordering::SeqCst);
        format!("读取 CHDL overlay bundle 失败: {e}")
    })?;
    let declared = std::fs::read_to_string(out.join("capabilities.json")).map_err(|e| {
        state.chdl_started.store(false, Ordering::SeqCst);
        format!("读取 CHDL overlay capabilities 失败: {e}")
    })?;
    let mut bundle = Bundle::source(code)
        .with_capabilities_json(Some(&declared))
        .map_err(|e| {
            state.chdl_started.store(false, Ordering::SeqCst);
            format!("CHDL overlay bundle 解析失败: {e}")
        })?;
    match nsh_engine::parse_capabilities(&declared) {
        Ok(caps) => bundle.policy.granted = Some(caps),
        Err(e) => {
            state.chdl_started.store(false, Ordering::SeqCst);
            return Err(format!("CHDL overlay 能力解析失败: {e}"));
        }
    }
    let layout = crosshid::overlay_layout::load_from(&overlay_layout_path()).unwrap_or_default();
    let w = layout.window.width.max(64) as i32;
    let h = layout.window.height.max(64) as i32;
    let s = state.clone();
    match std::thread::Builder::new()
        .name("crosshid-chdl-overlay".into())
        .spawn(move || {
            unsafe {
                let _ = nsh_platform_windows::windows::Win32::System::Ole::OleInitialize(None);
            }
            let channel = HostChannel::new();
            install_handlers(&channel, s.clone());
            let view = match AppView::new(
                None,
                AppOptions {
                    app_id: "dev.crosshid.nsh.chdl".into(),
                    title: "CrossHid CHDL overlay".into(),
                    size: (w, h),
                    transparent: true,
                    skip_taskbar: true,
                    host: channel,
                    ..Default::default()
                },
            ) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[chdl] AppView::new 失败: {e}");
                    s.chdl_started.store(false, Ordering::SeqCst);
                    return;
                }
            };
            view.load(bundle.into());
            unsafe {
                let raw = view.hwnd().0;
                let ex = GetWindowLongPtrW(raw, GWL_EXSTYLE);
                SetWindowLongPtrW(raw, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE as isize);
            }
            view.show();
            let hwnd = view.hwnd().0 as usize;
            *s.chdl_hwnd.lock().unwrap() = Some(hwnd);
            s.chdl_visible.store(true, Ordering::SeqCst);
            apply_chdl_window(hwnd);
            let watcher_state = s.clone();
            let mut last_layout_bytes = std::fs::read(overlay_layout_path()).ok();
            let _ = std::thread::Builder::new()
                .name("crosshid-chdl-layout".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(700));
                        let current = std::fs::read(overlay_layout_path()).ok();
                        if current == last_layout_bytes {
                            continue;
                        }
                        last_layout_bytes = current;
                        let Some(h) = *watcher_state.chdl_hwnd.lock().unwrap() else {
                            continue;
                        };
                        apply_chdl_window(h);
                    }
                });
            eprintln!("[chdl] window started hwnd={hwnd}");
            let mut msg = MSG::default();
            unsafe {
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            drop(view);
        }) {
        Ok(_) => Ok(()),
        Err(e) => {
            state.chdl_started.store(false, Ordering::SeqCst);
            Err(format!("启动 CHDL overlay 线程失败: {e}"))
        }
    }
}

fn overlay_catalog_json(state: &State) -> Vec<serde_json::Value> {
    let packs = state.packs.lock().unwrap();
    let mut out = Vec::new();
    for loaded in packs.iter() {
        if !crosshid::platform::supported_here(&loaded.pack) {
            continue;
        }
        let Some(overlay) = loaded.pack.ui.as_ref().and_then(|u| u.overlay.as_ref()) else {
            continue;
        };
        for (rid, region) in &overlay.regions {
            let actions: Vec<serde_json::Value> = region
                .actions
                .iter()
                .map(|(id, a)| {
                    serde_json::json!({
                        "id": id,
                        "cap": a.cap,
                        "mode": a.mode,
                        "param": a.param,
                    })
                })
                .collect();
            out.push(serde_json::json!({
                "regionId": format!("{}::{rid}", loaded.pack.pack.id),
                "pack": loaded.pack.pack.id,
                "region": rid,
                "name": if region.name.is_empty() { rid.clone() } else { region.name.clone() },
                "wasm": region.wasm,
                "size": region.size,
                "actions": actions,
            }));
        }
    }
    out.sort_by(|a, b| {
        a["regionId"]
            .as_str()
            .unwrap_or("")
            .cmp(b["regionId"].as_str().unwrap_or(""))
    });
    out
}

fn normalize_theme_accent(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "green" | "blue" | "orange" | "purple") {
        return Ok(lower);
    }
    if let Some(hex) = trimmed.strip_prefix('#')
        && hex.len() == 6
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Ok(format!("#{}", hex.to_ascii_uppercase()));
    }
    Err("主题色必须是 green / blue / orange / purple，或 #RRGGBB".into())
}

const HISTORY_FORECAST_HORIZON_SECS: u64 = 12 * 3600;

/// JSON payload for the device history chart (24h / 7d / 30d + optional
/// conservative 12h projection and ETA text).
fn history_chart_json(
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
fn diagnostics_report_text(state: &State) -> String {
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
fn redact_diagnostics_text(input: &str) -> String {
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
fn write_diagnostics_report(state: &State) -> Result<std::path::PathBuf, String> {
    let dir = settings::data_dir();
    let path = dir.join("diagnostics.txt");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
    std::fs::write(&path, diagnostics_report_text(state))
        .map_err(|e| format!("写入诊断报告失败: {e}"))?;
    Ok(path)
}

fn install_handlers(channel: &HostChannel, state: Arc<State>) {
    channel.handle("overlay.html", move |call| {
        call.resolve(serde_json::json!({ "html": chdl_overlay_html() }));
    });
    {
        let s = state.clone();
        channel.handle("overlay.catalog", move |call| {
            call.resolve(serde_json::Value::Array(overlay_catalog_json(&s)));
        });
    }
    {
        let s = state.clone();
        channel.handle("overlay.state", move |call| {
            let catalog = overlay_catalog_json(&s);
            let mut out = Vec::new();
            for region in catalog {
                let Some(pack) = region["pack"].as_str() else {
                    continue;
                };
                out.push(serde_json::json!({
                    "regionId": region["regionId"],
                    "caps": collect_caps(&s, pack),
                }));
            }
            call.resolve(serde_json::Value::Array(out));
        });
    }
    {
        channel.handle(
            "overlay.get",
            move |call| match crosshid::overlay_layout::load_from(&overlay_layout_path()) {
                Ok(layout) => call.resolve(serde_json::to_value(layout).unwrap_or_default()),
                Err(e) => call.reject(e),
            },
        );
    }
    {
        let s = state.clone();
        channel.handle("overlay.save", move |call| {
            let Some(value) = call.data().get("layout").cloned() else {
                return call.reject("缺少 layout");
            };
            let layout: crosshid::overlay_layout::OverlayLayout =
                match serde_json::from_value(value) {
                    Ok(v) => v,
                    Err(e) => return call.reject(format!("overlay 布局格式错误: {e}")),
                };
            let catalog = overlay_catalog_json(&s);
            let pairs: Vec<(String, String)> = catalog
                .iter()
                .filter_map(|c| {
                    Some((
                        c["pack"].as_str()?.to_string(),
                        c["region"].as_str()?.to_string(),
                    ))
                })
                .collect();
            let errs = crosshid::overlay_layout::validate(&layout, &pairs);
            if !errs.is_empty() {
                return call.reject(errs.join("；"));
            }
            match crosshid::overlay_layout::save_to(&overlay_layout_path(), &layout) {
                Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
                Err(e) => call.reject(e),
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("overlay.action", move |call| {
            let (Some(region_id), Some(value)) = (
                str_arg(&call, "regionId"),
                call.data().get("value").and_then(|v| v.as_i64()),
            ) else {
                return call.reject("缺少 regionId/actionId/value");
            };
            // parseActions() returns numeric ids; the Tauri frontend passes one as a number too.
            let action_id = str_arg(&call, "actionId").or_else(|| {
                call.data()
                    .get("actionId")
                    .and_then(|v| v.as_u64())
                    .map(|n| n.to_string())
            });
            let Some(action_id) = action_id else {
                return call.reject("缺少 regionId/actionId/value");
            };
            let Some((pack_id, region)) = region_id.split_once("::") else {
                return call.reject("regionId 格式应为 <pack>::<region>");
            };
            let (dir, pack) = {
                let packs = s.packs.lock().unwrap();
                let Some(loaded) = packs.iter().find(|p| p.pack.pack.id == pack_id) else {
                    return call.reject(format!("没有设备包 {pack_id}"));
                };
                (loaded.dir.clone(), loaded.pack.clone())
            };
            let spec = pack
                .ui
                .as_ref()
                .and_then(|u| u.overlay.as_ref())
                .and_then(|o| o.regions.get(region));
            let Some(region_spec) = spec else {
                return call.reject(format!("设备包没有片区 {region}"));
            };
            let Some(action) = region_spec.actions.get(&action_id) else {
                return call.reject(format!("片区 {region} 没有 action {action_id}"));
            };
            let Some(cap) = pack.capabilities.get(&action.cap) else {
                return call.reject(format!("action 引用了不存在的能力 {}", action.cap));
            };
            let mode = if action.mode == "auto" {
                if cap.frame.is_some() || cap.restore.is_some() {
                    "action"
                } else {
                    "set"
                }
            } else {
                action.mode.as_str()
            };
            match mode {
                "action" => {
                    let Some(param) = action.param.clone() else {
                        return call
                            .reject(format!("action {action_id} 走 action 模式但没有声明 param"));
                    };
                    let Ok(v) = u8::try_from(value) else {
                        return call.reject(format!("value 超出 u8: {value}"));
                    };
                    let mut vars = std::collections::BTreeMap::new();
                    vars.insert(param, v);
                    match device::run_action(&dir, &action.cap, vars) {
                        Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
                        Err(e) => call.reject(e),
                    }
                }
                _ => {
                    let code = device::run_set(&device::SetOptions {
                        pack_dir: dir,
                        cap: action.cap.clone(),
                        value,
                        yes: true,
                    });
                    if code == 0 {
                        call.resolve(serde_json::json!({ "ok": true }));
                    } else {
                        call.reject(format!("写入失败（代码 {code}）"));
                    }
                }
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("overlay.toggle", move |call| {
            if !s.chdl_started.load(Ordering::SeqCst) {
                if let Err(e) = spawn_chdl_overlay(s.clone()) {
                    return call.reject(e);
                }
                s.chdl_visible.store(true, Ordering::SeqCst);
                return call.resolve(serde_json::json!({ "visible": true }));
            }
            let visible = !s.chdl_visible.load(Ordering::SeqCst);
            if let Some(h) = *s.chdl_hwnd.lock().unwrap() {
                unsafe {
                    ShowWindow(h as _, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                }
                s.chdl_visible.store(visible, Ordering::SeqCst);
            } else {
                s.chdl_visible.store(true, Ordering::SeqCst);
            }
            call.resolve(serde_json::json!({ "visible": s.chdl_visible.load(Ordering::SeqCst) }));
        });
    }
    {
        let s = state.clone();
        channel.handle("overlay.startDrag", move |call| {
            let Some(h) = *s.chdl_hwnd.lock().unwrap() else {
                return call.reject("overlay 窗口尚未启动");
            };
            unsafe {
                let _ = windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                    h as _,
                    windows_sys::Win32::UI::WindowsAndMessaging::WM_NCLBUTTONDOWN,
                    windows_sys::Win32::UI::WindowsAndMessaging::HTCAPTION as usize,
                    0,
                );
            }
            call.resolve(serde_json::json!({ "ok": true }));
        });
    }
    {
        let s = state.clone();
        channel.handle("tray.plan", move |call| {
            let packs = s.packs.lock().unwrap();
            // 与 Tauri 主窗口的 spawn_tray_refresh 相同：把所有包的 listen 值拼进 tooltip。
            let mut tooltip = String::from("CrossHid");
            let values_arc = s.current_values();
            let values = values_arc.lock().unwrap();
            // The tray battery icon shows the LOWEST known battery percentage
            // across all packs (not the first pack's): this is the one that needs
            // attention. Packs without a received value are ignored; none -> -1.
            let mut min_battery: Option<i64> = None;
            for loaded in packs.iter() {
                for (key, cap) in &loaded.pack.capabilities {
                    if cap.kind != "listen"
                        || cap.field.as_ref().and_then(|f| f.unit.as_deref()) != Some("%")
                    {
                        continue;
                    }
                    let lookup = format!("{}:{}", loaded.pack.pack.id, key);
                    if let Some(v) = values.get(&lookup).copied() {
                        min_battery = Some(min_battery.map_or(v, |current| current.min(v)));
                    }
                }
            }
            let battery_pct = min_battery.unwrap_or(-1);
            for loaded in packs.iter() {
                for (key, cap) in &loaded.pack.capabilities {
                    if cap.kind != "listen" {
                        continue;
                    }
                    let k = format!("{}:{}", loaded.pack.pack.id, key);
                    if let Some(v) = values.get(&k) {
                        let unit = cap
                            .field
                            .as_ref()
                            .and_then(|f| f.unit.clone())
                            .unwrap_or_default();
                        tooltip.push_str(&format!(
                            " · {} {}{}",
                            taskbar_strip::display_name(
                                &loaded.pack.pack.id,
                                &loaded.pack.pack.name
                            ),
                            v,
                            unit
                        ));
                    }
                }
            }
            call.resolve(serde_json::json!({
                "packs": [],
                "tooltip": tooltip,
                "battery": battery_pct,
            }));
        });
    }
    {
        channel.handle("tray.promoteIcon", move |call| {
            let ok = crosshid::win_tray::promote_current_exe();
            call.resolve(serde_json::json!({ "ok": ok }));
        });
    }
    {
        let s = state.clone();
        channel.handle("packs.list", move |call| {
            call.resolve(serde_json::to_value(pack_list(&s)).unwrap_or_default());
        });
    }
    channel.handle("packs.manager", move |call| {
        call.resolve(serde_json::to_value(pack_manager::status()).unwrap_or_default());
    });
    {
        let s = state.clone();
        channel.handle("packs.reload", move |call| {
            let count = s.reload_packs();
            call.resolve(serde_json::json!({ "ok": true, "packCount": count }));
        });
    }
    channel.handle("packs.importZip", move |call| {
        let path = match str_arg(&call, "path").filter(|p| !p.trim().is_empty()) {
            Some(path) => std::path::PathBuf::from(path),
            None => match pack_manager::pick_zip_dialog() {
                Ok(Some(path)) => std::path::PathBuf::from(path),
                Ok(None) => {
                    return call.resolve(serde_json::json!({ "cancelled": true }));
                }
                Err(e) => return call.reject(e),
            },
        };
        match pack_manager::import_zip_file(&path) {
            Ok(outcome) => call.resolve(
                serde_json::to_value(outcome).unwrap_or_else(|_| serde_json::json!({"ok": true})),
            ),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("packs.prepareZip", move |call| {
        let path = match str_arg(&call, "path").filter(|p| !p.trim().is_empty()) {
            Some(path) => std::path::PathBuf::from(path),
            None => match pack_manager::pick_zip_dialog() {
                Ok(Some(path)) => std::path::PathBuf::from(path),
                Ok(None) => {
                    return call.resolve(serde_json::json!({ "cancelled": true }));
                }
                Err(e) => return call.reject(e),
            },
        };
        match pack_manager::prepare_zip_file(&path) {
            Ok(prepared) => call.resolve(
                serde_json::to_value(prepared).unwrap_or_else(|_| serde_json::json!({"ok": true})),
            ),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("packs.commitZip", move |call| {
        let Some(token) = str_arg(&call, "token") else {
            return call.reject("缺少 token");
        };
        let mode = str_arg(&call, "mode");
        match pack_manager::commit_zip_import(&token, mode.as_deref()) {
            Ok(outcome) => call.resolve(
                serde_json::to_value(outcome).unwrap_or_else(|_| serde_json::json!({"ok": true})),
            ),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("packs.cancelZip", move |call| {
        let Some(token) = str_arg(&call, "token") else {
            return call.reject("缺少 token");
        };
        match pack_manager::cancel_zip_import(&token) {
            Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(e),
        }
    });
    channel.handle(
        "packs.installOfficial",
        move |call| match pack_manager::install_official() {
            Ok(outcome) => call.resolve(
                serde_json::to_value(outcome).unwrap_or_else(|_| serde_json::json!({"ok": true})),
            ),
            Err(e) => call.reject(e),
        },
    );
    channel.handle(
        "packs.openReleases",
        move |call| match pack_manager::open_official_releases() {
            Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(e),
        },
    );
    channel.handle("packs.trust", move |call| {
        let Some(pack) = str_arg(&call, "pack") else {
            return call.reject("缺少 pack");
        };
        let mode = str_arg(&call, "mode").unwrap_or_else(|| "version".to_string());
        match pack_manager::trust_pack(&pack, &mode) {
            Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("packs.untrust", move |call| {
        let Some(pack) = str_arg(&call, "pack") else {
            return call.reject("缺少 pack");
        };
        match pack_manager::untrust_pack(&pack) {
            Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(e),
        }
    });
    {
        let s = state.clone();
        channel.handle("caps.get", move |call| {
            let pack = match device_pack_for_call(&s, &call, "pack") {
                Ok(p) => p,
                Err(e) => return call.reject(e),
            };
            call.resolve(serde_json::to_value(collect_caps(&s, &pack)).unwrap_or_default());
        });
    }
    {
        let s = state.clone();
        channel.handle("cap.set", move |call| {
            let (Some(pack), Some(cap), Some(value)) = (
                str_arg(&call, "pack"),
                str_arg(&call, "cap"),
                call.data().get("value").and_then(|v| v.as_i64()),
            ) else {
                return call.reject("缺少 pack/cap/value");
            };
            let Some(dir) = pack_dir(&s, &pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            let code = device::run_set(&device::SetOptions {
                pack_dir: dir,
                cap: cap.clone(),
                value,
                yes: true,
            });
            if code == 0 {
                call.resolve(serde_json::json!({ "ok": true }));
            } else {
                call.reject(format!("写入失败（代码 {code}）"));
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("cap.action", move |call| {
            let Some(pack) = str_arg(&call, "pack") else {
                return call.reject("缺少 pack");
            };
            let Some(cap) = str_arg(&call, "cap") else {
                return call.reject("缺少 cap");
            };
            let Some(dir) = pack_dir(&s, &pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            let mut vars: std::collections::BTreeMap<String, u8> = Default::default();
            let mut bad_param: Option<String> = None;
            if let Some(obj) = call.data().get("vars").and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    match v.as_i64().and_then(|n| u8::try_from(n).ok()) {
                        Some(n) => {
                            vars.insert(k.clone(), n);
                        }
                        None => {
                            bad_param = Some(k.clone());
                            break;
                        }
                    }
                }
            }
            if let Some(k) = bad_param {
                return call.reject(format!("参数 {k} 超出 u8"));
            }
            match device::run_action(&dir, &cap, vars) {
                Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
                Err(e) => call.reject(e),
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("pack.html", move |call| {
            let Some(pack) = str_arg(&call, "pack") else {
                return call.reject("缺少 pack");
            };
            let Some(dir) = pack_dir(&s, &pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            match inline_pack_html(&dir) {
                Ok(html) => match device_http::ensure(&pack, &dir) {
                    Ok((port, access_token)) => {
                        let origin = format!("http://127.0.0.1:{port}");
                        let session = new_device_session();
                        *s.device_session.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some((session.clone(), pack.clone()));
                        call.resolve(serde_json::json!({
                            "html": html,
                            "origin": origin,
                            // The token path is part of the page base URL so
                            // relative modules/workers keep the capability to
                            // load while other local processes cannot guess
                            // the loopback URL.
                            "baseUrl": format!("{origin}/{access_token}/index.html"),
                            "session": session,
                        }))
                    }
                    Err(e) => call.reject(e),
                },
                Err(e) => call.reject(e),
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("asset.read", move |call| {
            let Some(path) = str_arg(&call, "path") else {
                return call.reject("缺少 path");
            };
            let pack = match device_pack_for_call(&s, &call, "pack") {
                Ok(p) => p,
                Err(e) => return call.reject(e),
            };
            let Some(dir) = pack_dir(&s, &pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            let ui = std::path::Path::new(&dir).join("ui");
            let Some(file) = resolve_ui_file(&ui, &ui, &path) else {
                return call.reject(format!("资源不存在或路径不合法: {path}"));
            };
            let Ok(bytes) = std::fs::read(&file) else {
                return call.reject("读取资源失败");
            };
            if bytes.len() > 8 * 1024 * 1024 {
                return call.reject("资源超过 8 MiB 上限");
            }
            use base64::Engine as _;
            call.resolve(serde_json::json!({
                "mime": inline_mime(&file),
                "size": bytes.len(),
                "base64": base64::engine::general_purpose::STANDARD.encode(bytes),
            }));
        });
    }
    {
        let s = state.clone();
        channel.handle("dev.info", move |call| {
            let pack = match device_pack_for_call(&s, &call, "pack") {
                Ok(p) => p,
                Err(e) => return call.reject(e),
            };
            let packs = s.packs.lock().unwrap();
            let Some(loaded) = packs.iter().find(|p| p.pack.pack.id == pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            let connection = match crosshid::hid::probe(&loaded.pack) {
                crosshid::hid::Probe::Connected { bus, product } => serde_json::json!({
                    "state": "connected", "bus": bus, "product": product, "configurable": true
                }),
                crosshid::hid::Probe::WrongBus { bus } => serde_json::json!({
                    "state": "wrong_bus", "bus": bus.first().cloned(), "product": null, "configurable": false
                }),
                crosshid::hid::Probe::NotFound => serde_json::json!({
                    "state": "not_found", "bus": null, "product": null, "configurable": false
                }),
            };
            call.resolve(serde_json::json!({
                "packId": loaded.pack.pack.id,
                "name": taskbar_strip::display_name(
                    &loaded.pack.pack.id,
                    &loaded.pack.pack.name
                ),
                "vendor": loaded.pack.device.vendor,
                "model": loaded.pack.device.model,
                "readable": loaded.pack.device.readable,
                "hasUi": std::path::Path::new(&loaded.dir).join("ui").join("index.html").is_file(),
                "connection": connection
            }));
        });
    }
    {
        let s = state.clone();
        channel.handle("dev.get", move |call| {
            let Some(cap) = str_arg(&call, "cap") else {
                return call.reject("缺少 cap");
            };
            let pack = match device_pack_for_call(&s, &call, "pack") {
                Ok(p) => p,
                Err(e) => return call.reject(e),
            };
            let Some(dir) = pack_dir(&s, &pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            match device::read_value(&dir, &cap) {
                Ok(v) => call.resolve(serde_json::json!(v)),
                Err(e) => call.reject(e),
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("dev.set", move |call| {
            let Some(cap) = str_arg(&call, "cap") else {
                return call.reject("缺少 cap");
            };
            let Some(value) = call.data().get("value").and_then(|v| v.as_i64()) else {
                return call.reject("缺少 value");
            };
            let pack = match device_pack_for_call(&s, &call, "pack") {
                Ok(p) => p,
                Err(e) => return call.reject(e),
            };
            let Some(dir) = pack_dir(&s, &pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            let code = device::run_set(&device::SetOptions {
                pack_dir: dir.clone(),
                cap: cap.clone(),
                value,
                yes: true,
            });
            if code != 0 {
                return call.reject(format!("写入失败（代码 {code}）"));
            }
            match device::read_value(&dir, &cap) {
                Ok(v) => call.resolve(serde_json::json!(v)),
                Err(e) => call.reject(e),
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("dev.action", move |call| {
            let Some(cap) = str_arg(&call, "cap") else {
                return call.reject("缺少 cap");
            };
            let pack = match device_pack_for_call(&s, &call, "pack") {
                Ok(p) => p,
                Err(e) => return call.reject(e),
            };
            let Some(dir) = pack_dir(&s, &pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            let mut vars: std::collections::BTreeMap<String, u8> = Default::default();
            let mut bad_param: Option<String> = None;
            if let Some(obj) = call.data().get("vars").and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    match v.as_i64().and_then(|n| u8::try_from(n).ok()) {
                        Some(n) => {
                            vars.insert(k.clone(), n);
                        }
                        None => {
                            bad_param = Some(k.clone());
                            break;
                        }
                    }
                }
            }
            if let Some(k) = bad_param {
                return call.reject(format!("参数 {k} 超出 u8"));
            }
            match device::run_action(&dir, &cap, vars) {
                Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
                Err(e) => call.reject(e),
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("dev.reset", move |call| {
            let Some(slot) = str_arg(&call, "slot") else {
                return call.reject("缺少 slot");
            };
            let pack = match device_pack_for_call(&s, &call, "pack") {
                Ok(p) => p,
                Err(e) => return call.reject(e),
            };
            let Some(dir) = pack_dir(&s, &pack) else {
                return call.reject(format!("没有设备包 {pack}"));
            };
            match device::apply_initial(&dir, &slot) {
                Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
                Err(e) => call.reject(e),
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("appview.start", move |call| {
            match spawn_appview_overlays(s.clone()) {
                Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
                Err(e) => call.reject(e),
            }
        });
    }
    {
        let s = state.clone();
        channel.handle("appview.toggle", move |call| {
            let visible = !s.appview_visible.load(Ordering::SeqCst);
            if visible && let Err(e) = spawn_appview_overlays(s.clone()) {
                return call.reject(e);
            }
            set_appviews_visible(&s, visible);
            call.resolve(serde_json::json!({ "visible": visible }));
        });
    }
    {
        let s = state.clone();
        channel.handle("appview.show", move |call| {
            if let Err(e) = spawn_appview_overlays(s.clone()) {
                return call.reject(e);
            }
            set_appviews_visible(&s, true);
            call.resolve(serde_json::json!({ "visible": true }));
        });
    }
    {
        let s = state.clone();
        channel.handle("appview.hide", move |call| {
            set_appviews_visible(&s, false);
            call.resolve(serde_json::json!({ "visible": false }));
        });
    }
    {
        let s = state.clone();
        channel.handle("appview.resetPositions", move |call| {
            let handles = s.appview_hwnds.lock().unwrap().clone();
            for (_pid, h, i) in handles.iter() {
                unsafe {
                    let _ = SetWindowPos(
                        *h as _,
                        HWND_TOPMOST,
                        1500,
                        600 + *i as i32 * 240,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            let _ = std::fs::remove_file(appview_bounds_path());
            call.resolve(serde_json::json!({ "ok": true }));
        });
    }
    {
        let s = state.clone();
        channel.handle("appview.bounds", move |call| {
            let handles = s.appview_hwnds.lock().unwrap().clone();
            let names: std::collections::HashMap<String, String> = {
                let packs = s.packs.lock().unwrap();
                packs
                    .iter()
                    .map(|l| {
                        (
                            l.pack.pack.id.clone(),
                            taskbar_strip::display_name(&l.pack.pack.id, &l.pack.pack.name),
                        )
                    })
                    .collect()
            };
            let mut windows = Vec::new();
            for (pid, h, _idx) in handles {
                let mut rect: windows_sys::Win32::Foundation::RECT = unsafe { std::mem::zeroed() };
                let ok = unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(h as _, &mut rect)
                        != 0
                };
                let w = rect.right - rect.left;
                let ht = rect.bottom - rect.top;
                if !ok || w <= 0 || ht <= 0 {
                    continue;
                }
                windows.push(serde_json::json!({
                    "pack": pid,
                    "name": names.get(&pid).cloned().unwrap_or_else(|| pid.clone()),
                    "x": rect.left,
                    "y": rect.top,
                    "w": w,
                    "h": ht,
                }));
            }
            call.resolve(serde_json::json!({ "windows": windows }));
        });
    }
    {
        let s = state.clone();
        channel.handle("appview.setBounds", move |call| {
            let Some(pack) = str_arg(&call, "pack") else {
                return call.reject("缺少 pack");
            };
            let get = |k: &str| call.data().get(k).and_then(|v| v.as_i64());
            let (Some(x), Some(y), Some(w), Some(h)) = (get("x"), get("y"), get("w"), get("h"))
            else {
                return call.reject("缺少 x/y/w/h");
            };
            if !(120..=4000).contains(&w) || !(80..=3000).contains(&h) {
                return call.reject("尺寸超出范围（宽 120..4000，高 80..3000）");
            }
            if !(-10000..=10000).contains(&x) || !(-10000..=10000).contains(&y) {
                return call.reject("位置超出范围（-10000..10000）");
            }
            let handles = s.appview_hwnds.lock().unwrap().clone();
            let Some((_, hwnd, _)) = handles.iter().find(|(pid, _, _)| pid == &pack).cloned()
            else {
                return call.reject(format!("AppView 尚未启动: {pack}"));
            };
            let ok = unsafe {
                SetWindowPos(
                    hwnd as _,
                    HWND_TOPMOST,
                    x as i32,
                    y as i32,
                    w as i32,
                    h as i32,
                    SWP_NOACTIVATE,
                ) != 0
            };
            if !ok {
                return call.reject("SetWindowPos 失败");
            }
            let mut bounds = load_appview_bounds();
            bounds.insert(pack, [x as i32, y as i32, w as i32, h as i32]);
            save_appview_bounds(&bounds);
            call.resolve(serde_json::json!({ "ok": true }));
        });
    }
    {
        let s = state.clone();
        channel.handle("appview.clickThrough.toggle", move |call| {
            let enabled = !s.appview_click_through.load(Ordering::SeqCst);
            set_appviews_click_through(&s, enabled);
            call.resolve(serde_json::json!({ "clickThrough": enabled }));
        });
    }
    channel.handle("settings.get", move |call| {
        call.resolve(serde_json::to_value(settings_view()).unwrap_or_default());
    });
    channel.handle("theme.get", move |call| {
        let s = settings::load();
        let accent = normalize_theme_accent(&s.ui.accent).unwrap_or_else(|_| "green".into());
        let width = s.ui.sidebar_width.clamp(220, 480);
        call.resolve(serde_json::json!({ "accent": accent, "sidebar_width": width }));
    });
    channel.handle("theme.save", move |call| {
        let mut s = settings::load();
        let mut changed = false;
        if let Some(raw) = str_arg(&call, "accent") {
            match normalize_theme_accent(&raw) {
                Ok(a) => {
                    s.ui.accent = a;
                    changed = true;
                }
                Err(e) => return call.reject(e),
            }
        }
        if let Some(width) = call.data().get("sidebar_width").and_then(|v| v.as_i64()) {
            s.ui.sidebar_width = width.clamp(220, 480) as u32;
            changed = true;
        }
        if !changed {
            return call.reject("缺少 accent 或 sidebar_width");
        }
        let accent = normalize_theme_accent(&s.ui.accent).unwrap_or_else(|_| "green".into());
        match settings::save(&s) {
            Ok(()) => call.resolve(serde_json::json!({
                "accent": accent,
                "sidebar_width": s.ui.sidebar_width,
            })),
            Err(e) => call.reject(format!("保存主题色失败: {e}")),
        }
    });
    channel.handle("settings.apply", move |call| {
        let Some(path) = str_arg(&call, "path") else {
            return call.reject("缺少 path");
        };
        match settings_apply(&path) {
            Ok(r) => call.resolve(serde_json::to_value(r).unwrap_or_default()),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("settings.scan", move |call| {
        let Some(path) = str_arg(&call, "path") else {
            return call.reject("缺少 path");
        };
        let raw = path.trim();
        if raw.is_empty() {
            return call.reject("数据目录不能为空");
        }
        call.resolve(serde_json::to_value(pack::scan_data_dir(raw)).unwrap_or_default());
    });
    channel.handle("settings.reset", move |call| match settings_reset() {
        Ok(r) => call.resolve(serde_json::to_value(r).unwrap_or_default()),
        Err(e) => call.reject(e),
    });
    channel.handle("settings.openDir", move |call| {
        let p = str_arg(&call, "path")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(settings::data_dir);
        if !p.exists()
            && let Err(e) = std::fs::create_dir_all(&p)
        {
            return call.reject(format!("创建目录失败: {e}"));
        }
        match std::process::Command::new("explorer").arg(&p).spawn() {
            Ok(_) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(format!("打开目录失败: {e}")),
        }
    });
    channel.handle("app.restart", move |call| {
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => return call.reject(format!("找不到自身路径: {e}")),
        };
        match std::process::Command::new(exe).spawn() {
            Ok(_) => {
                call.resolve(serde_json::json!({ "ok": true }));
                std::process::exit(0);
            }
            Err(e) => call.reject(format!("重启失败: {e}")),
        }
    });
    {
        let s = state.clone();
        channel.handle("listen.values", move |call| {
            let pack = match device_pack_for_call(&s, &call, "pack") {
                Ok(p) => p,
                Err(e) => return call.reject(e),
            };
            let mut out = serde_json::Map::new();
            let packs = s.packs.lock().unwrap();
            if let Some(loaded) = packs.iter().find(|p| p.pack.pack.id == pack) {
                let values_arc = s.current_values();
                let values = values_arc.lock().unwrap();
                for (key, cap) in &loaded.pack.capabilities {
                    if cap.kind != "listen" {
                        continue;
                    }
                    if let Some(v) = values.get(&format!("{}:{}", pack, key)) {
                        out.insert(key.clone(), serde_json::json!(v));
                    }
                }
            }
            call.resolve(serde_json::Value::Object(out));
        });
    }
    {
        channel.handle("taskbar.get", move |call| {
            let mut value = serde_json::to_value(taskbar_strip::load_config()).unwrap_or_default();
            if let Some(obj) = value.as_object_mut() {
                obj.insert(
                    "orientation".into(),
                    serde_json::json!(taskbar_strip::taskbar_orientation()),
                );
            }
            call.resolve(value);
        });
        let monitors_state = state.clone();
        channel.handle("taskbar.monitors", move |call| {
            taskbar_strip::ensure_strips_for_monitors(monitors_state.clone());
            call.resolve(serde_json::json!({
                "monitors": taskbar_strip::list_taskbar_monitors(),
            }));
        });
    }
    {
        channel.handle("taskbar.save", move |call| {
            let Some(value) = call.data().get("config").cloned() else {
                return call.reject("缺少 config");
            };
            match serde_json::from_value::<taskbar_strip::TaskbarConfig>(value) {
                Ok(config) => match taskbar_strip::save_config(&config) {
                    Ok(saved) => {
                        let mut value = serde_json::to_value(saved).unwrap_or_default();
                        if let Some(obj) = value.as_object_mut() {
                            obj.insert(
                                "orientation".into(),
                                serde_json::json!(taskbar_strip::taskbar_orientation()),
                            );
                        }
                        call.resolve(value);
                    }
                    Err(e) => call.reject(e),
                },
                Err(e) => call.reject(format!("任务栏配置格式错误: {e}")),
            }
        });
    }
    channel.handle("taskbar.takeSelect", move |call| {
        call.resolve(serde_json::json!({
            "pack": taskbar_strip::take_pending_select(),
        }));
    });
    channel.handle("taskbar.pickIcon", move |call| {
        call.resolve(serde_json::json!({
            "path": taskbar_strip::pick_icon_file(),
        }));
    });
    {
        let s = state.clone();
        let s_choices = state.clone();
        channel.handle("taskbar.iconPreview", move |call| {
            let Some(pack) = str_arg(&call, "pack") else {
                return call.reject("缺少 pack");
            };
            match taskbar_strip::icon_preview_data_url(&s, &pack) {
                Ok(data_url) => call.resolve(serde_json::json!({ "dataUrl": data_url })),
                Err(e) => call.reject(e),
            }
        });
        channel.handle("taskbar.iconChoices", move |call| {
            let Some(pack) = str_arg(&call, "pack") else {
                return call.reject("缺少 pack");
            };
            match taskbar_strip::icon_choices_data_urls(&s_choices, &pack) {
                Ok(choices) => call.resolve(serde_json::json!({ "choices": choices })),
                Err(e) => call.reject(e),
            }
        });
    }
    channel.handle("taskbar.fonts", move |call| {
        call.resolve(serde_json::json!({
            "fonts": taskbar_strip::list_installed_fonts(),
        }));
    });
    channel.handle("taskbar.openLog", move |call| {
        let path = taskbar_strip::log_path();
        if !path.exists() {
            if let Some(parent) = path.parent()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                return call.reject(format!("创建日志目录失败: {e}"));
            }
            if let Err(e) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                return call.reject(format!("创建任务栏日志失败: {e}"));
            }
        }
        match std::process::Command::new("notepad.exe").arg(&path).spawn() {
            Ok(_) => call.resolve(serde_json::json!({ "ok": true, "path": path })),
            Err(e) => call.reject(format!("打开任务栏日志失败: {e}")),
        }
    });
    {
        let s = state.clone();
        channel.handle(
            "taskbar.diagnostics",
            move |call| match write_diagnostics_report(&s) {
                Ok(path) => {
                    let opened = std::process::Command::new("notepad.exe")
                        .arg(&path)
                        .spawn()
                        .is_ok();
                    call.resolve(serde_json::json!({
                        "ok": true,
                        "path": path.to_string_lossy(),
                        "opened": opened,
                    }));
                }
                Err(e) => call.reject(e),
            },
        );
    }
    channel.handle("battery.history", move |call| {
        let Some(pack) = str_arg(&call, "pack") else {
            return call.reject("缺少设备包 id");
        };
        let range = str_arg(&call, "range").unwrap_or_else(|| "24h".into());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let store = battery_history::load();
        match history_chart_json(&store, &pack, &range, now) {
            Ok(payload) => call.resolve(payload),
            Err(e) => call.reject(e),
        }
    });
}

fn main() -> std::process::ExitCode {
    let state = Arc::new(State::load());
    let channel = HostChannel::new();
    install_handlers(&channel, state.clone());
    taskbar_strip::start(state.clone());

    let root = runtime_root();
    let out = main_ui_out(&root);
    let code = std::fs::read_to_string(out.join("bundle.js")).expect("ui bundle.js");
    let declared = std::fs::read_to_string(out.join("capabilities.json")).expect("capabilities");
    let mut bundle = Bundle::source(code)
        .with_capabilities_json(Some(&declared))
        .expect("declared capabilities");
    bundle.policy.granted = Some(nsh_engine::parse_capabilities(&declared).expect("host grant"));

    set_ui_sets(vec![nsh_base::registry()]);

    run_app(
        AppSource::Bundle(bundle),
        AppOptions {
            app_id: "dev.crosshid.nsh".into(),
            title: "CrossHid · NSH 迁移原型".into(),
            size: (980, 680),
            // 给宿主主窗/托盘一个真实的 .ico（安装版在 icons/icon.ico，开发版回退到仓库图标）。
            icon: app_icon_path(&root),
            asset_base: asset_base(&out),
            single_instance: true,
            host: channel,
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_pack(name: &str) -> std::path::PathBuf {
        let p =
            std::env::temp_dir().join(format!("crosshid-nsh-html-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("ui/assets")).unwrap();
        p
    }

    #[test]
    fn inlines_local_css_js_and_media_assets() {
        let p = test_pack("inline");
        let ui = p.join("ui");
        std::fs::write(
            ui.join("index.html"),
            r#"<html><head><link rel="stylesheet" href="style.css"></head>
<body><img src="assets/pic.png"><script src="app.js"></script></body></html>"#,
        )
        .unwrap();
        std::fs::write(
            ui.join("style.css"),
            r#"body { background: url("assets/bg.svg"); }"#,
        )
        .unwrap();
        std::fs::write(
            ui.join("assets/bg.svg"),
            "<svg xmlns='http://www.w3.org/2000/svg'/>",
        )
        .unwrap();
        std::fs::write(ui.join("assets/pic.png"), [137, 80, 78, 71, 1, 2, 3]).unwrap();
        std::fs::write(ui.join("app.js"), "window.x = \"</script>\";").unwrap();

        let out = inline_pack_html(p.to_str().unwrap()).unwrap();
        assert!(out.contains("<style>"), "{out}");
        assert!(out.contains("data:image/svg+xml;base64,"), "{out}");
        assert!(out.contains("data:image/png;base64,"), "{out}");
        assert!(out.contains("<script>"), "{out}");
        assert!(out.contains("<\\/script>"), "{out}");
        assert!(!out.contains(r#"href="style.css""#), "{out}");
        assert!(!out.contains(r#"src="app.js""#), "{out}");
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn refuses_to_inline_assets_outside_the_ui_directory() {
        let p = test_pack("escape");
        std::fs::write(p.join("secret.txt"), "do not leak").unwrap();
        std::fs::write(
            p.join("ui/index.html"),
            r#"<img src="../secret.txt"><script src="../secret.txt"></script>"#,
        )
        .unwrap();
        let out = inline_pack_html(p.to_str().unwrap()).unwrap();
        assert!(!out.contains("data:"), "{out}");
        assert!(out.contains(r#"src="../secret.txt""#), "{out}");
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn diagnostics_report_has_expected_sections() {
        let state = taskbar_test_state();
        let text = diagnostics_report_text(&state);
        assert!(text.contains("CrossHid NSH diagnostics"));
        assert!(text.contains("app_version:"));
        assert!(text.contains("## Taskbar config (taskbar.toml)"));
        assert!(text.contains("low_battery_threshold"));
        assert!(text.contains("stale_grace_secs"));
        assert!(text.contains("## HID interfaces (hidapi scan)"));
        assert!(text.contains("## Device packs and current values"));
        assert!(text.contains("## taskbar.log tail"));
    }

    fn write_fake_pack(root: &std::path::Path, id: &str) -> String {
        let dir = root.join(format!("{id}.dir"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let toml = format!(
            "[pack]\nid = \"{id}\"\nname = \"Fake {id}\"\nversion = \"1.0.0\"\ntrust = \"community\"\n\n[device]\nvendor = \"T\"\nmodel = \"M\"\nreadable = false\n\n[match]\nvid = 0x1234\npid = [0x5678]\nproduct_regex = \"^Fake\"\nusage_pages = [0xFF00]\n\n[transport.windows]\nframe_len = 33\nrecv_mode = \"control\"\nstatus = \"unverified\"\n"
        );
        std::fs::write(dir.join("device.toml"), toml).unwrap();
        dir.to_string_lossy().to_string()
    }

    #[test]
    fn reload_packs_replaces_packs_values_and_device_session() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "crosshid-reload-test-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let a = write_fake_pack(&root, "test.a");
        let b = write_fake_pack(&root, "test.b");
        let state = taskbar_test_state();
        let old_values = state.current_values();
        old_values.lock().unwrap().insert("stale:key".into(), 1);
        *state.device_session.lock().unwrap() = Some(("old-token".into(), "test.old".into()));

        assert_eq!(state.reload_packs_from_dirs(vec![a.clone()]), 1);
        let ids: Vec<String> = state
            .packs
            .lock()
            .unwrap()
            .iter()
            .map(|p| p.pack.pack.id.clone())
            .collect();
        assert_eq!(ids, vec!["test.a"]);
        assert!(state.device_session.lock().unwrap().is_none());
        let new_values = state.current_values();
        assert!(
            !Arc::ptr_eq(&old_values, &new_values),
            "reload must swap in a fresh listener values map"
        );
        assert!(new_values.lock().unwrap().is_empty());
        assert!(
            old_values.lock().unwrap().contains_key("stale:key"),
            "superseded map stays private to old threads"
        );

        assert_eq!(state.reload_packs_from_dirs(vec![b.clone(), a.clone()]), 2);
        let mut ids: Vec<String> = state
            .packs
            .lock()
            .unwrap()
            .iter()
            .map(|p| p.pack.pack.id.clone())
            .collect();
        ids.sort();
        assert_eq!(ids, vec!["test.a", "test.b"]);

        // A reload with no valid packs must also clear stale pack state.
        assert_eq!(state.reload_packs_from_dirs(Vec::<String>::new()), 0);
        assert!(state.packs.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn diagnostics_report_redacts_user_profile_paths() {
        if let Ok(profile) = std::env::var("USERPROFILE")
            && !profile.is_empty()
        {
            let input =
                format!("data_dir: {profile}\\crosshid\nlog: {profile}\\crosshid\\taskbar.log");
            let redacted = redact_diagnostics_text(&input);
            assert!(!redacted.contains(&profile), "{redacted}");
            assert!(redacted.contains("%USERPROFILE%\\crosshid"), "{redacted}");
        }
        if let Ok(user) = std::env::var("USERNAME")
            && !user.is_empty()
        {
            let input = format!("D:\\Users\\{user}\\project and /Users/{user}/project");
            let redacted = redact_diagnostics_text(&input);
            assert!(
                !redacted.contains(&format!("\\Users\\{user}")),
                "{redacted}"
            );
            assert!(redacted.contains("\\Users\\<user>\\project"), "{redacted}");
            assert!(redacted.contains("/Users/<user>/project"), "{redacted}");
        }
    }

    #[test]
    fn history_chart_payload_includes_points_forecast_and_eta() {
        let now = 2_000_000u64;
        let mut store = battery_history::HistoryStore::default();
        for (i, pct) in [90, 88, 87, 86, 85].into_iter().enumerate() {
            let t = now - (4 - i as u64) * 1800;
            assert!(battery_history::record_sample(
                &mut store,
                "test.history",
                t,
                pct,
                false
            ));
        }
        let payload = history_chart_json(&store, "test.history", "24h", now).unwrap();
        assert_eq!(payload["pack"], "test.history");
        assert_eq!(payload["range"], "24h");
        assert_eq!(payload["window_secs"], battery_history::RANGE_24H_SECS);
        assert_eq!(payload["points"].as_array().unwrap().len(), 5);
        assert!(payload["forecast"].is_array());
        assert!(payload["eta_minutes"].as_u64().is_some());
        assert!(payload["eta_text"].as_str().unwrap().contains("约"));
        assert_eq!(payload["summary"]["count"], 5);
        assert_eq!(payload["summary"]["min_pct"], 85);
        assert_eq!(payload["summary"]["max_pct"], 90);

        let week = history_chart_json(&store, "test.history", "7d", now).unwrap();
        assert_eq!(week["points"].as_array().unwrap().len(), 5);
        let month = history_chart_json(&store, "test.history", "30d", now).unwrap();
        assert_eq!(month["points"].as_array().unwrap().len(), 5);

        let empty = history_chart_json(&store, "missing.device", "24h", now).unwrap();
        assert!(empty["points"].as_array().unwrap().is_empty());
        assert!(empty["forecast"].is_null());
        assert!(empty["eta_minutes"].is_null());
        assert!(history_chart_json(&store, "test.history", "1y", now).is_err());
        assert!(history_chart_json(&store, " ", "24h", now).is_err());
    }
}

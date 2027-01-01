use super::*;

pub(crate) struct LoadedPack {
    pub(crate) dir: String,
    pub(crate) pack: Arc<DevicePack>,
}

pub(crate) struct State {
    pub(crate) packs: Arc<Mutex<Vec<LoadedPack>>>,
    /// Current generation's listener values. Hot reload swaps in a fresh Values
    /// map so superseded listener threads cannot overwrite new readings.
    pub(crate) values: Arc<Mutex<listener::Values>>,
    pub(crate) appviews_started: Arc<AtomicBool>,
    pub(crate) appview_hwnds: Arc<Mutex<Vec<(String, usize, usize)>>>,
    pub(crate) appview_visible: Arc<AtomicBool>,
    pub(crate) appview_click_through: Arc<AtomicBool>,
    pub(crate) chdl_started: Arc<AtomicBool>,
    pub(crate) chdl_visible: Arc<AtomicBool>,
    pub(crate) chdl_hwnd: Arc<Mutex<Option<usize>>>,
    /// The currently active device HTML page: (unguessable token, bound pack id).
    /// Device-page host calls must present this token; a stale page from an
    /// earlier selection is refused instead of being routed to the new pack.
    pub(crate) device_session: Arc<Mutex<Option<(String, String)>>>,
}

impl State {
    pub(crate) fn load() -> Self {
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

    pub(crate) fn current_values(&self) -> listener::Values {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Re-read `<data_dir>/devices` without restarting the process. Used after
    /// installing/updating device packs so the UI, tray plan, diagnostics and
    /// taskbar strip observe the new pack set immediately.
    pub(crate) fn reload_packs(&self) -> usize {
        let (dirs, _hint) = pack::discover_dirs_verbose();
        self.reload_packs_from_dirs(dirs)
    }

    pub(crate) fn reload_packs_from_dirs(&self, dirs: impl IntoIterator<Item = String>) -> usize {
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

pub(crate) fn load_loaded_packs() -> Vec<LoadedPack> {
    let (dirs, _hint) = pack::discover_dirs_verbose();
    load_loaded_packs_from_dirs(dirs)
}

pub(crate) fn load_loaded_packs_from_dirs(
    dirs: impl IntoIterator<Item = String>,
) -> Vec<LoadedPack> {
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
pub(crate) fn taskbar_test_state() -> Arc<State> {
    taskbar_test_state_with(Vec::new())
}

#[cfg(test)]
pub(crate) fn taskbar_test_state_with(packs: Vec<(String, Arc<DevicePack>)>) -> Arc<State> {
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
pub(crate) struct PackInfo {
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
pub(crate) struct SettingsView {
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
pub(crate) struct ApplyResult {
    data_dir: String,
    devices_dir: String,
    changed: bool,
    migrated_state: Option<String>,
    pack_count: usize,
}

pub(crate) fn env_override() -> bool {
    std::env::var("CROSSHID_DATA_DIR")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

pub(crate) fn settings_view() -> SettingsView {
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

pub(crate) fn settings_apply(path: &str) -> Result<ApplyResult, String> {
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

pub(crate) fn settings_reset() -> Result<ApplyResult, String> {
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

pub(crate) fn pack_list(state: &State) -> Vec<PackInfo> {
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

pub(crate) fn pack_dir(state: &State, pack_id: &str) -> Option<String> {
    state
        .packs
        .lock()
        .unwrap()
        .iter()
        .find(|p| p.pack.pack.id == pack_id)
        .map(|p| p.dir.clone())
}

pub(crate) fn collect_caps(state: &State, pack_id: &str) -> Vec<CapInfo> {
    let packs = state.packs.lock().unwrap();
    let Some(loaded) = packs.iter().find(|p| p.pack.pack.id == pack_id) else {
        return Vec::new();
    };
    let values = state.current_values();
    crosshid::caps::collect_caps(&loaded.pack, &loaded.dir, &values)
}

pub(crate) fn str_arg(call: &HostCall, key: &str) -> Option<String> {
    call.data()
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

pub(crate) fn new_device_session() -> String {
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
pub(crate) fn device_pack_for_call(
    state: &State,
    call: &HostCall,
    main_arg: &str,
) -> Result<String, String> {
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

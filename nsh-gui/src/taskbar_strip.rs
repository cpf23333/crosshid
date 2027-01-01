//! Native taskbar battery strip (Windows).
//!
//! TrafficMonitor-style taskbar attachment: a small top-level tool window painted
//! with GDI and anchored over `Shell_TrayWnd` (left of `TrayNotifyWnd` by default).
//! It is intentionally independent of NSH's WebView UI, so no extra WebView or
//! app-overlay window is involved. Explorer/taskbar reflow is handled by
//! re-discovering the taskbar on every refresh.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(test)]
use std::sync::atomic::AtomicUsize;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{
    COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BeginPaint,
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_QUALITY,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, EndPaint, EnumFontFamiliesExW, GdiFlush,
    GetDC, GetDeviceCaps, GetMonitorInfoW, GetPixel, GetTextExtentPoint32W, HDC, HFONT,
    InvalidateRect, LOGFONTW, LOGPIXELSY, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW,
    MonitorFromWindow, PAINTSTRUCT, ReleaseDC, SRCCOPY, SelectObject, SetBkMode, SetTextColor,
    TEXTMETRICW,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{
    ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TOOLTIPS_CLASSW, TTF_SUBCLASS,
    TTM_ADDTOOLW, TTM_DELTOOLW, TTM_NEWTOOLRECTW, TTM_POP, TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW,
    TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE,
    QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EnumChildWindows, EnumWindows,
    FindWindowExW, FindWindowW, GA_ROOT, GWLP_HWNDPARENT, GetAncestor, GetClassNameW,
    GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect,
    GetWindowThreadProcessId, HWND_TOPMOST, IDC_ARROW, IDI_INFORMATION, IsWindowVisible, KillTimer,
    LoadCursorW, LoadIconW, MSG, PW_RENDERFULLCONTENT, PostMessageW, PostQuitMessage,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, SetWindowsHookExW, ShowWindow, TranslateMessage, ULW_ALPHA, UnhookWindowsHookEx,
    UpdateLayeredWindow, WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLOSE,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
};

const CONFIG_FILE: &str = "taskbar.toml";
const LOG_FILE: &str = "taskbar.log";
const LOG_MAX_BYTES: u64 = 512 * 1024;
const TIMER_ID: usize = 1;
const TIMER_ID_BOOST: usize = 2;
const TOPMOST_BOOST_MS: u64 = 700;
const TOPMOST_BOOST_INTERVAL_MS: u32 = 15;
const WATCHDOG_STALE_MS: u64 = 3_000;
const WATCHDOG_COOLDOWN_MS: u64 = 5_000;
const ERROR_LOG_INTERVAL_MS: u64 = 5_000;
const HEARTBEAT_STALE_MS: u64 = 5_000;
const HEARTBEAT_WARN_COOLDOWN_MS: u64 = 30_000;
const WM_APP_TASKBAR_BOOST: u32 = 0x8001;
const WM_APP_FULLSCREEN_SYNC: u32 = 0x8002;

static TASKBAR_HEARTBEAT_MS: AtomicU64 = AtomicU64::new(0);
static TOPMOST_BOOST_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static LAST_LOCATION_NOTIFY_MS: AtomicU64 = AtomicU64::new(0);
static MIGRATION_PERSIST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static EXTERNAL_WATCHDOG_STARTED: AtomicBool = AtomicBool::new(false);
static TOPMOST_GUARD_STARTED: AtomicBool = AtomicBool::new(false);
static TASKBAR_STARTED: AtomicBool = AtomicBool::new(false);
static FOREGROUND_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static STRIP_CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);
static GUARD_EVENT: AtomicIsize = AtomicIsize::new(0);

#[cfg(test)]
static TEST_RENDER_FAILURE_CALLS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static PROBE_CACHE: RefCell<Option<(crosshid::hid::ProbeCache, u64)>> =
        const { RefCell::new(None) };
}

/// Test-only failure injection for the layered-window call. Production builds
/// compile this to a constant false and have no test hook.
fn take_forced_render_failure() -> bool {
    #[cfg(test)]
    {
        TEST_RENDER_FAILURE_CALLS
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
    }
    #[cfg(not(test))]
    {
        false
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeviceOverride {
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub name: String,
    /// None = follow the global threshold; Some(5..=100) overrides it.
    #[serde(default)]
    pub alert_threshold: Option<i32>,
    /// Per-device notification mute (does not hide the strip item).
    #[serde(default)]
    pub alerts_disabled: bool,
}

fn default_per_line() -> usize {
    2
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorOverride {
    /// None = follow monitor selection; Some(false) hides this monitor's strip,
    /// Some(true) shows it even if not listed (global `enabled` still applies).
    pub enabled: Option<bool>,
    pub style: Option<String>,
    pub anchor: Option<String>,
    pub offset_x: Option<i32>,
    pub anchor_gap: Option<i32>,
    pub per_line: Option<usize>,
    pub max_devices: Option<usize>,
    pub background: Option<String>,
    pub name_align: Option<String>,
    pub value_align: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarConfig {
    pub enabled: bool,
    pub style: String,
    pub max_devices: usize,
    pub sort: String,
    pub anchor: String,
    /// Selected taskbar monitor: "primary" (default) or a secondary monitor device name (`\\.\DISPLAYn`).
    /// Legacy single-monitor field; `monitors` takes precedence when non-empty.
    pub monitor: String,
    /// Selected taskbars to display concurrently. Empty = legacy `monitor` only.
    #[serde(default)]
    pub monitors: Vec<String>,
    /// Per-monitor overrides keyed by monitor id ("primary" or `\\.\DISPLAYn`).
    #[serde(default)]
    pub monitor_overrides: BTreeMap<String, MonitorOverride>,
    pub offset_x: i32,
    /// Gap in px between the strip and its anchor reference (adjacent widget or taskbar edge).
    pub anchor_gap: i32,
    /// Number of devices per line along the taskbar's long axis:
    /// horizontal taskbar = devices per row, vertical taskbar = devices per column.
    #[serde(default = "default_per_line")]
    pub per_line: usize,
    /// Legacy config key (old column-major "rows" setting); migrated to per_line on load.
    #[serde(default, rename = "rows", skip_serializing)]
    pub legacy_rows: Option<usize>,
    /// Font size in points, converted with the taskbar DPI (TrafficMonitor-like).
    pub font_pt: i32,
    /// Fixed pixel size, used when font_unit == "px".
    pub font_px: i32,
    /// pt (DPI-scaled, default) | px (fixed physical pixels).
    pub font_unit: String,
    /// Any installed GDI font family, e.g. "Microsoft YaHei" / "Segoe UI".
    pub font_family: String,
    /// gdi (default) | dwrite (experimental DirectWrite/Direct2D text rasterizer).
    pub font_render: String,
    /// auto = sample the taskbar color; none = transparent; `#RRGGBB` = custom solid.
    pub background: String,
    /// left | right
    pub name_align: String,
    /// left | right
    pub value_align: String,
    /// optional extra px between the name block and the battery value
    pub item_gap: i32,
    /// Gap in px between adjacent device columns (or columns of stacked vertical cells).
    pub device_gap: i32,
    /// Gap in px between rows of devices (or rows of stacked vertical cells).
    pub row_gap: i32,
    /// Outer padding in px around the chip content inside the strip window.
    pub pad_left: i32,
    pub pad_right: i32,
    pub pad_top: i32,
    pub pad_bottom: i32,
    /// Draw a last-known value dimmed when the device has no fresh reading.
    pub dim_sleeping: bool,
    /// Keep last-known values for this many seconds (0 = hide immediately).
    pub stale_grace_secs: u32,
    /// Also keep stale values for devices that are no longer detected (until the grace expires).
    pub keep_disconnected: bool,
    /// Enable low-battery alerts (log + optional sound) once per discharge.
    pub low_battery_alert: bool,
    /// Alert threshold in percent (5-100).
    pub low_battery_threshold: i32,
    /// Also beep when a low-battery alert fires.
    pub low_battery_sound: bool,
    /// Follow the first alert with reminders at 10% and 5%.
    pub low_battery_followups: bool,
    /// Notify once when a charging device is seen reaching 100%.
    pub full_charge_alert: bool,
    /// Defer alert logs/sound while Windows reports a quiet/full-screen state.
    pub quiet_fullscreen: bool,
    /// Hide the strip itself while a full-screen game/app/presentation is active.
    pub hide_in_fullscreen: bool,
    /// Show a Windows notification-area balloon for low/full alerts (opt-in).
    pub toast_notifications: bool,
    /// Record local battery history (30-day JSON) for native tooltip time-left estimates.
    pub history_enabled: bool,
    #[serde(default)]
    pub device_overrides: BTreeMap<String, DeviceOverride>,
    pub icons: BTreeMap<String, IconOverride>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IconOverride {
    /// auto | mouse | keyboard | gamepad | headset | default | custom
    pub mode: String,
    /// custom mode only: path relative to the data dir (or an absolute path before save)
    pub path: String,
}

impl Default for TaskbarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            style: "text".into(),
            max_devices: 4,
            sort: "pack".into(),
            anchor: "tray-left".into(),
            monitor: "primary".into(),
            monitors: Vec::new(),
            monitor_overrides: BTreeMap::new(),
            offset_x: 0,
            anchor_gap: 8,
            per_line: 2,
            legacy_rows: None,
            font_pt: 9,
            font_px: 12,
            font_unit: "pt".into(),
            font_family: "Microsoft YaHei".into(),
            font_render: "gdi".into(),
            background: "none".into(),
            name_align: "left".into(),
            value_align: "left".into(),
            item_gap: 6,
            device_gap: 8,
            row_gap: 0,
            pad_left: 8,
            pad_right: 8,
            pad_top: 0,
            pad_bottom: 0,
            dim_sleeping: true,
            stale_grace_secs: 300,
            keep_disconnected: false,
            low_battery_alert: true,
            low_battery_threshold: 20,
            low_battery_sound: false,
            low_battery_followups: true,
            full_charge_alert: true,
            quiet_fullscreen: true,
            hide_in_fullscreen: true,
            toast_notifications: false,
            history_enabled: true,
            device_overrides: BTreeMap::new(),
            icons: BTreeMap::new(),
        }
    }
}

impl TaskbarConfig {
    fn normalized(mut self) -> Self {
        if !["text", "icon", "compact"].contains(&self.style.as_str()) {
            self.style = "text".into();
        }
        if !["pack", "lowest", "highest"].contains(&self.sort.as_str()) {
            self.sort = "pack".into();
        }
        if !["tray-left", "taskbar-left", "taskbar-right"].contains(&self.anchor.as_str()) {
            self.anchor = "tray-left".into();
        }
        let monitor = self.monitor.trim();
        self.monitor = if monitor.is_empty() || monitor.eq_ignore_ascii_case("primary") {
            "primary".into()
        } else {
            monitor.chars().take(80).collect()
        };
        let mut monitors = Vec::new();
        for id in &self.monitors {
            let id = id.trim();
            if id.is_empty() {
                continue;
            }
            let id = if id.eq_ignore_ascii_case("primary") {
                "primary".to_string()
            } else {
                id.chars().take(80).collect()
            };
            if !monitors
                .iter()
                .any(|m: &String| m.eq_ignore_ascii_case(&id))
            {
                monitors.push(id);
            }
        }
        self.monitors = monitors;
        let normalized_overrides: BTreeMap<String, MonitorOverride> =
            std::mem::take(&mut self.monitor_overrides)
                .into_iter()
                .filter_map(|(key, mut ov)| {
                    let key = key.trim();
                    if key.is_empty() {
                        return None;
                    }
                    let key = if key.eq_ignore_ascii_case("primary") {
                        "primary".to_string()
                    } else {
                        key.chars().take(80).collect()
                    };
                    if let Some(style) = &ov.style
                        && !["text", "icon", "compact"].contains(&style.as_str())
                    {
                        ov.style = None;
                    }
                    if let Some(anchor) = &ov.anchor
                        && !["tray-left", "taskbar-left", "taskbar-right"]
                            .contains(&anchor.as_str())
                    {
                        ov.anchor = None;
                    }
                    if let Some(v) = ov.offset_x.as_mut() {
                        *v = (*v).clamp(-1000, 1000);
                    }
                    if let Some(v) = ov.anchor_gap.as_mut() {
                        *v = (*v).clamp(0, 80);
                    }
                    if let Some(v) = ov.per_line.as_mut() {
                        *v = (*v).clamp(1, 4);
                    }
                    if let Some(v) = ov.max_devices.as_mut() {
                        *v = (*v).clamp(1, 8);
                    }
                    if let Some(bg) = &ov.background
                        && bg != "auto"
                        && bg != "none"
                        && parse_hex_color(bg).is_none()
                    {
                        ov.background = None;
                    }
                    for align in [&mut ov.name_align, &mut ov.value_align] {
                        if let Some(v) = align.as_ref()
                            && v != "left"
                            && v != "right"
                        {
                            *align = None;
                        }
                    }
                    Some((key, ov))
                })
                .collect();
        self.monitor_overrides = normalized_overrides;
        self.max_devices = self.max_devices.clamp(1, 8);
        self.offset_x = self.offset_x.clamp(-1000, 1000);
        self.anchor_gap = self.anchor_gap.clamp(0, 80);
        if let Some(legacy) = self.legacy_rows.take() {
            self.per_line = legacy;
        }
        self.per_line = self.per_line.clamp(1, 4);
        self.font_pt = self.font_pt.clamp(5, 24);
        self.font_px = self.font_px.clamp(6, 32);
        if self.font_unit != "px" {
            self.font_unit = "pt".into();
        }
        let family = self.font_family.trim();
        self.font_family = if family.is_empty() || family.chars().count() > 80 {
            "Microsoft YaHei".into()
        } else {
            family.to_string()
        };
        if self.font_render != "dwrite" {
            self.font_render = "gdi".into();
        }
        let bg = self.background.trim().to_ascii_lowercase();
        self.background = if bg == "auto" || bg == "none" || bg == "transparent" {
            if bg == "transparent" {
                "none".into()
            } else {
                bg
            }
        } else if let Some(hex) = bg.strip_prefix('#')
            && hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            format!("#{}", hex.to_ascii_uppercase())
        } else {
            "none".into()
        };
        if self.name_align != "left" && self.name_align != "right" {
            self.name_align = "left".into();
        }
        if self.value_align != "left" && self.value_align != "right" {
            self.value_align = "left".into();
        }
        self.item_gap = self.item_gap.clamp(0, 80);
        self.device_gap = self.device_gap.clamp(0, 80);
        self.row_gap = self.row_gap.clamp(0, 80);
        self.pad_left = self.pad_left.clamp(0, 80);
        self.pad_right = self.pad_right.clamp(0, 80);
        self.pad_top = self.pad_top.clamp(0, 80);
        self.pad_bottom = self.pad_bottom.clamp(0, 80);
        self.stale_grace_secs = self.stale_grace_secs.min(3600);
        self.low_battery_threshold = self.low_battery_threshold.clamp(5, 100);
        self.device_overrides.retain(|id, _| !id.trim().is_empty());
        for ov in self.device_overrides.values_mut() {
            ov.name = ov.name.trim().chars().take(40).collect();
            if let Some(threshold) = ov.alert_threshold {
                ov.alert_threshold = Some(threshold.clamp(5, 100));
            }
        }
        for icon in self.icons.values_mut() {
            if icon.mode != "custom" && !crosshid::pack::valid_device_type(&icon.mode) {
                icon.mode = "auto".into();
            }
            icon.path = icon.path.trim().to_string();
        }
        self
    }
}

fn monitor_ids_equal(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn is_legacy_monitor_id(id: &str) -> bool {
    let upper = id.trim().to_ascii_uppercase();
    upper.starts_with("\\\\.\\DISPLAY")
}

/// Convert old `\\.\DISPLAYn` selections to stable per-monitor ids in memory.
/// The migrated form is persisted the next time the settings page saves the
/// configuration.  Legacy ids are still accepted by `taskbar_for_monitor_exact`
/// when a monitor is present but identity enumeration is unavailable.
fn migrate_legacy_monitor_ids(mut cfg: TaskbarConfig) -> (TaskbarConfig, bool) {
    let active = crate::monitor_identity::active_displays();
    if active.is_empty() {
        return (cfg, false);
    }
    let mut changed = false;
    let resolve = |id: &str| -> Option<String> {
        let id = id.trim();
        if !is_legacy_monitor_id(id) {
            return None;
        }
        active
            .iter()
            .find(|d| d.gdi_name.eq_ignore_ascii_case(id))
            .map(|d| d.stable_id.clone())
    };
    for id in &mut cfg.monitors {
        if let Some(stable) = resolve(id)
            && *id != stable
        {
            *id = stable;
            changed = true;
        }
    }
    if let Some(stable) = resolve(&cfg.monitor)
        && cfg.monitor != stable
    {
        cfg.monitor = stable;
        changed = true;
    }
    let mut migrated_overrides = BTreeMap::new();
    for (key, ov) in std::mem::take(&mut cfg.monitor_overrides) {
        let new_key = resolve(&key).unwrap_or_else(|| key.clone());
        if new_key != key {
            changed = true;
        }
        // Prefer an already-existing stable key over an old legacy alias.
        migrated_overrides.entry(new_key).or_insert(ov);
    }
    cfg.monitor_overrides = migrated_overrides;
    (cfg, changed)
}

/// Persist one-time legacy -> stable monitor-id migration atomically. Ignore
/// write errors: the in-memory config still resolves correctly for this run.
fn persist_migrated_config(cfg: &TaskbarConfig) {
    let _guard = MIGRATION_PERSIST_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap();
    let Ok(body) = toml::to_string_pretty(cfg) else {
        return;
    };
    let path = config_path();
    let tmp = path.with_extension("toml.migrating");
    if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn monitor_override_for<'a>(
    cfg: &'a TaskbarConfig,
    monitor_id: &str,
) -> Option<&'a MonitorOverride> {
    cfg.monitor_overrides
        .iter()
        .find(|(key, _)| monitor_ids_equal(key, monitor_id))
        .map(|(_, ov)| ov)
}

fn monitor_selected_in(cfg: &TaskbarConfig, monitor_id: &str) -> bool {
    if let Some(ov) = monitor_override_for(cfg, monitor_id)
        && let Some(enabled) = ov.enabled
    {
        return enabled;
    }
    if !cfg.monitors.is_empty() {
        return cfg
            .monitors
            .iter()
            .any(|id| monitor_ids_equal(id, monitor_id));
    }
    monitor_ids_equal(&cfg.monitor, monitor_id)
}

fn effective_config_for_monitor(base: &TaskbarConfig, monitor_id: &str) -> TaskbarConfig {
    let mut cfg = base.clone();
    cfg.monitor = monitor_id.to_string();
    if let Some(ov) = monitor_override_for(base, monitor_id) {
        if let Some(v) = &ov.style {
            cfg.style = v.clone();
        }
        if let Some(v) = &ov.anchor {
            cfg.anchor = v.clone();
        }
        if let Some(v) = ov.offset_x {
            cfg.offset_x = v;
        }
        if let Some(v) = ov.anchor_gap {
            cfg.anchor_gap = v;
        }
        if let Some(v) = ov.per_line {
            cfg.per_line = v;
        }
        if let Some(v) = ov.max_devices {
            cfg.max_devices = v;
        }
        if let Some(v) = &ov.background {
            cfg.background = v.clone();
        }
        if let Some(v) = &ov.name_align {
            cfg.name_align = v.clone();
        }
        if let Some(v) = &ov.value_align {
            cfg.value_align = v.clone();
        }
    }
    cfg
}

fn config_path() -> PathBuf {
    crosshid::settings::data_dir().join(CONFIG_FILE)
}

pub fn load_config() -> TaskbarConfig {
    let path = config_path();
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            reset_config_diag();
            return TaskbarConfig::default();
        }
        Err(e) => {
            report_config_issue(format!(
                "读取任务栏配置失败 ({})：{e}；本次使用默认配置",
                path.display()
            ));
            return TaskbarConfig::default();
        }
    };
    match toml::from_str::<TaskbarConfig>(&raw) {
        Ok(config) => {
            reset_config_diag();
            let (migrated, changed) = migrate_legacy_monitor_ids(config.normalized());
            if changed {
                persist_migrated_config(&migrated);
            }
            migrated
        }
        Err(e) => {
            report_config_issue(format!(
                "解析任务栏配置失败 ({})：{e}；本次使用默认配置",
                path.display()
            ));
            TaskbarConfig::default()
        }
    }
}

pub fn save_config(config: &TaskbarConfig) -> Result<TaskbarConfig, String> {
    let mut config = config.clone().normalized();
    for (pack_id, icon) in config.icons.iter_mut() {
        if icon.mode == "custom" {
            icon.path = import_custom_icon(pack_id, &icon.path)?;
        }
    }
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let body = toml::to_string_pretty(&config).map_err(|e| format!("序列化任务栏配置失败: {e}"))?;
    std::fs::write(&path, body).map_err(|e| format!("写入 {} 失败: {e}", path.display()))?;
    Ok(config)
}

fn resolve_data_path(raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        crosshid::settings::data_dir().join(path)
    }
}

/// Copy an arbitrary user-selected image into `%APPDATA%/crosshid/taskbar-icons`
/// as a normalized 64×64 PNG so the original file may later move or disappear.
fn import_custom_icon(pack_id: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("请选择自定义图标图片".into());
    }
    let src = resolve_data_path(raw);
    let bytes = std::fs::read(&src).map_err(|e| format!("读取图标 {} 失败: {e}", src.display()))?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("图标文件不能超过 4 MB".into());
    }
    let image = image::load_from_memory(&bytes)
        .map_err(|e| format!("无法识别图标图片（支持 PNG/JPEG）: {e}"))?;
    let rgba = image.to_rgba8();
    if rgba.width() == 0 || rgba.height() == 0 || rgba.width() > 4096 || rgba.height() > 4096 {
        return Err("图标图片尺寸非法（最大 4096×4096）".into());
    }
    let resized = image::imageops::resize(&rgba, 64, 64, image::imageops::FilterType::Triangle);
    let dir = crosshid::settings::data_dir().join("taskbar-icons");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建图标目录失败: {e}"))?;
    let safe: String = pack_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let filename = format!("{safe}.png");
    let dst = dir.join(&filename);
    resized
        .save(&dst)
        .map_err(|e| format!("保存图标 {} 失败: {e}", dst.display()))?;
    Ok(format!("taskbar-icons/{filename}"))
}

/// Native Windows file picker used by the settings page for a custom icon.
/// Returns `None` when cancelled. The caller still has to save the config.
pub fn pick_icon_file() -> Option<String> {
    unsafe {
        let mut buf = vec![0u16; 2048];
        let filter: Vec<u16> = "图片 (*.png;*.jpg;*.jpeg)\0*.png;*.jpg;*.jpeg\0\0"
            .encode_utf16()
            .collect();
        let title = wide("选择任务栏图标");
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY;
        if GetOpenFileNameW(&mut ofn) == 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

static PENDING_SELECT: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn pending_select() -> &'static Mutex<Option<String>> {
    PENDING_SELECT.get_or_init(|| Mutex::new(None))
}

/// The main TSX polls this (it owns NSH window focus + `selectPack`).
pub fn take_pending_select() -> Option<String> {
    pending_select().lock().ok().and_then(|mut p| p.take())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarMonitorInfo {
    pub id: String,
    pub label: String,
    pub primary: bool,
    pub width: i32,
    pub height: i32,
    pub orientation: String,
}

unsafe fn taskbar_orientation_for(hwnd: HWND) -> String {
    unsafe {
        let mut rect = RECT::default();
        if hwnd.is_null() || GetWindowRect(hwnd, &mut rect) == 0 {
            return "horizontal".into();
        }
        if rect.right - rect.left >= rect.bottom - rect.top {
            "horizontal".into()
        } else {
            "vertical".into()
        }
    }
}

unsafe fn monitor_info_for_window(hwnd: HWND) -> Option<(RECT, String)> {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return None;
        }
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(
            monitor,
            &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
        ) == 0
        {
            return None;
        }
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..len]);
        Some((info.monitorInfo.rcMonitor, name))
    }
}

unsafe extern "system" fn enum_secondary_taskbar(hwnd: HWND, lparam: LPARAM) -> i32 {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        if len > 0
            && String::from_utf16_lossy(&class_buf[..len as usize]) == "Shell_SecondaryTrayWnd"
        {
            let list = &mut *(lparam as *mut Vec<HWND>);
            list.push(hwnd);
        }
        1
    }
}

fn secondary_taskbars() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(
            Some(enum_secondary_taskbar),
            &mut list as *mut Vec<HWND> as isize,
        );
    }
    list
}

/// Resolve a taskbar exactly by monitor id ("primary" or secondary device
/// name). Returns null when that taskbar is currently unavailable.
fn taskbar_for_monitor_exact(monitor_id: &str) -> HWND {
    unsafe {
        let primary = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        let want = monitor_id.trim();
        if want.is_empty() || want.eq_ignore_ascii_case("primary") {
            return primary;
        }
        // A non-"primary" id always means a secondary taskbar. Resolve stable
        // physical ids (edid:... / path:...) to the current GDI display name
        // through CCD, so Windows renumbering a reconnected monitor does not
        // lose the selection. Legacy `\\.\DISPLAYn` ids still match directly
        // when identity enumeration is unavailable.
        let target_gdi = {
            let active = crate::monitor_identity::active_displays();
            if let Some(display) = active
                .iter()
                .find(|d| monitor_ids_equal(&d.stable_id, want))
            {
                display.gdi_name.clone()
            } else if is_legacy_monitor_id(want) {
                want.to_string()
            } else {
                return std::ptr::null_mut();
            }
        };
        // Never let a stale secondary id match the primary taskbar after
        // Windows renumbers displays on disconnect: otherwise both strip
        // threads resolve to the same primary taskbar and draw duplicate
        // overlapping widgets.
        for hwnd in secondary_taskbars() {
            if let Some((_, dev)) = monitor_info_for_window(hwnd)
                && dev.eq_ignore_ascii_case(&target_gdi)
            {
                return hwnd;
            }
        }
        std::ptr::null_mut()
    }
}

/// Resolve the configured taskbar: primary (default) or a secondary taskbar
/// matched by its monitor device name. Falls back to the primary taskbar when
/// the selected monitor/taskbar is currently unavailable.
pub fn selected_taskbar_hwnd(cfg: &TaskbarConfig) -> HWND {
    unsafe {
        let taskbar = taskbar_for_monitor_exact(&cfg.monitor);
        if !taskbar.is_null() {
            taskbar
        } else {
            FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null())
        }
    }
}

/// Taskbars currently present on the desktop, for the settings monitor picker.
pub fn list_taskbar_monitors() -> Vec<TaskbarMonitorInfo> {
    unsafe {
        let active = crate::monitor_identity::active_displays();
        let mut out = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let primary = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if !primary.is_null()
            && let Some((rect, dev)) = monitor_info_for_window(primary)
        {
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            out.push(TaskbarMonitorInfo {
                id: "primary".into(),
                label: format!("主显示器 · {width}×{height}"),
                primary: true,
                width,
                height,
                orientation: taskbar_orientation_for(primary),
            });
            seen.push(dev);
        }
        let mut secondaries = secondary_taskbars();
        secondaries.sort_by_key(|hwnd| {
            monitor_info_for_window(*hwnd)
                .map(|(r, _)| (r.left, r.top))
                .unwrap_or((i32::MAX, i32::MAX))
        });
        let mut index = 0;
        for hwnd in secondaries {
            let Some((rect, dev)) = monitor_info_for_window(hwnd) else {
                continue;
            };
            if seen.iter().any(|d| d.eq_ignore_ascii_case(&dev)) {
                continue;
            }
            index += 1;
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            seen.push(dev.clone());
            let (stable_id, display_name) = active
                .iter()
                .find(|d| d.gdi_name.eq_ignore_ascii_case(&dev))
                .map(|d| (d.stable_id.clone(), d.display_label()))
                .unwrap_or_else(|| (dev.clone(), dev.clone()));
            out.push(TaskbarMonitorInfo {
                id: stable_id,
                label: format!("副显示器 {index} · {width}×{height} ({display_name})"),
                primary: false,
                width,
                height,
                orientation: taskbar_orientation_for(hwnd),
            });
        }
        out
    }
}

/// Current selected taskbar orientation, for UI labels such as per-line count.
pub fn taskbar_orientation() -> &'static str {
    unsafe {
        let cfg = load_config();
        let taskbar = selected_taskbar_hwnd(&cfg);
        if taskbar.is_null() {
            return "unknown";
        }
        let mut rect = RECT::default();
        if GetWindowRect(taskbar, &mut rect) == 0 {
            return "unknown";
        }
        if rect.right - rect.left >= rect.bottom - rect.top {
            "horizontal"
        } else {
            "vertical"
        }
    }
}

/// Global per-device alias, stored with other device overrides in taskbar.toml.
/// Empty/whitespace falls back to the device pack's declared name.
pub fn display_name(pack_id: &str, fallback: &str) -> String {
    load_config()
        .device_overrides
        .get(pack_id)
        .map(|o| o.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

#[derive(Clone)]
struct Chip {
    pack: String,
    name: String,
    short: String,
    pct: i64,
    /// True when this is a retained last-known value, not a fresh reading.
    stale: bool,
    /// Age of the retained reading when stale.
    age_secs: u64,
    /// Fresh reading at or below the configured low-battery threshold.
    low: bool,
    /// Fresh charging state reported by a generic `unit = "charge"` listen capability.
    charging: bool,
    icon: IconSource,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    icon_x: i32,
    name_x: i32,
    value_x: i32,
    /// Vertical-taskbar fallback layout: icon above the battery value inside one cell.
    stacked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum IconSource {
    Builtin(&'static str),
    File(PathBuf),
}

struct Ctx {
    state: Arc<crate::State>,
    ui: Mutex<Ui>,
    monitor_id: String,
    is_leader: bool,
}

#[derive(Clone)]
struct LastKnown {
    chip: Chip,
    seen_ms: u64,
}

#[derive(Default)]
struct Diag {
    last_state: String,
    last_render_ok_ms: u64,
    last_render_error_log_ms: u64,
    last_watchdog_ms: u64,
    consecutive_render_failures: u32,
    render_ok_total: u64,
    render_fail_total: u64,
    watchdog_recoveries: u32,
    awaiting_first_render: bool,
    invalid_sample_logged: bool,
    taskbar_occluded_repair_open: bool,
}

struct NativeTipTool {
    uid: usize,
    rect: RECT,
    /// UTF-16 text for the comctl32 v6 Unicode tooltip enabled by our manifest.
    text: Vec<u16>,
}

#[derive(Default)]
struct Ui {
    hwnd: HWND,
    tip_hwnd: HWND,
    tip_tools: BTreeMap<String, NativeTipTool>,
    tip_next_uid: usize,
    chips: Vec<Chip>,
    width: i32,
    height: i32,
    font_px: i32,
    x: i32,
    y: i32,
    bg: COLORREF,
    fg: COLORREF,
    dim_fg: COLORREF,
    transparent: bool,
    shown: bool,
    config: TaskbarConfig,
    last_known: BTreeMap<String, LastKnown>,
    alert_states: BTreeMap<String, BatteryAlertState>,
    pending_alerts: Vec<BatteryAlertEvent>,
    history: crate::battery_history::HistoryStore,
    history_loaded: bool,
    diag: Diag,
}

#[derive(Clone, Debug)]
struct BatteryAlertState {
    armed: bool,
    fired_10: bool,
    fired_5: bool,
    saw_charging_below_full: bool,
    full_notified: bool,
}

impl Default for BatteryAlertState {
    fn default() -> Self {
        Self {
            armed: true,
            fired_10: false,
            fired_5: false,
            saw_charging_below_full: false,
            full_notified: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BatteryAlertEvent {
    pack: String,
    name: String,
    kind: &'static str,
    pct: i64,
}

// HWNDs are only touched on the strip's own window thread; the Arc is shared
// between the thread entry and the WndProc static.
unsafe impl Send for Ui {}

#[derive(Clone, Copy)]
struct StripRegistration {
    hwnd: isize,
    taskbar: isize,
}

static CTX_REG: OnceLock<Mutex<BTreeMap<isize, Arc<Ctx>>>> = OnceLock::new();
static STRIPS: OnceLock<Mutex<Vec<StripRegistration>>> = OnceLock::new();
static STRIP_OWNERS: OnceLock<Mutex<BTreeMap<isize, isize>>> = OnceLock::new();
static STARTED_MONITORS: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static CONFIG_DIAG: OnceLock<Mutex<String>> = OnceLock::new();

fn register_strip(hwnd: HWND, ctx: Arc<Ctx>) {
    CTX_REG
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap()
        .insert(hwnd as isize, ctx);
    STRIPS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .push(StripRegistration {
            hwnd: hwnd as isize,
            taskbar: 0,
        });
}

fn unregister_strip(hwnd: HWND) {
    if let Some(map) = CTX_REG.get() {
        map.lock().unwrap().remove(&(hwnd as isize));
    }
    if let Some(strips) = STRIPS.get() {
        strips.lock().unwrap().retain(|s| s.hwnd != hwnd as isize);
    }
}

fn ctx_for_hwnd(hwnd: HWND) -> Option<Arc<Ctx>> {
    let map = CTX_REG.get()?.lock().ok()?;
    map.get(&(hwnd as isize)).cloned()
}

fn strips_snapshot() -> Vec<StripRegistration> {
    STRIPS
        .get()
        .map(|s| s.lock().unwrap().clone())
        .unwrap_or_default()
}

fn strip_taskbar(hwnd: HWND) -> HWND {
    let strips = strips_snapshot();
    strips
        .iter()
        .find(|s| s.hwnd == hwnd as isize)
        .map(|s| s.taskbar as HWND)
        .unwrap_or(std::ptr::null_mut())
}

fn update_strip_taskbar(hwnd: HWND, taskbar: HWND) {
    if let Some(strips) = STRIPS.get() {
        let mut list = strips.lock().unwrap();
        if let Some(entry) = list.iter_mut().find(|s| s.hwnd == hwnd as isize) {
            entry.taskbar = taskbar as isize;
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Append one line to the taskbar diagnostic log, rotating at 512 KiB.
/// Logging must never affect the strip: all I/O errors are ignored.
fn append_log(path: &Path, level: &str, message: &str) {
    let guard = LOG_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = guard.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(metadata) = std::fs::metadata(path)
        && metadata.len() >= LOG_MAX_BYTES
    {
        let rotated = path.with_file_name(format!(
            "{}.1",
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| LOG_FILE.into())
        ));
        let _ = std::fs::remove_file(&rotated);
        let _ = std::fs::rename(path, &rotated);
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let _ = writeln!(
        file,
        "{} pid={} [{}] {}",
        now_ms(),
        std::process::id(),
        level,
        message
    );
}

pub fn log_path() -> PathBuf {
    crosshid::settings::data_dir().join(LOG_FILE)
}

fn log_line(level: &str, message: &str) {
    append_log(&log_path(), level, message);
}

/// Enumerate installed GDI font family names for the settings font picker.
pub fn list_installed_fonts() -> Vec<String> {
    unsafe extern "system" fn collect_face(
        lf: *const LOGFONTW,
        _metric: *const TEXTMETRICW,
        _font_type: u32,
        lparam: LPARAM,
    ) -> i32 {
        let out = unsafe { &mut *(lparam as *mut Vec<String>) };
        let face = unsafe { &(*lf).lfFaceName };
        let len = face.iter().position(|&c| c == 0).unwrap_or(face.len());
        if len > 0 {
            let name = String::from_utf16_lossy(&face[..len]);
            // "@..." are vertical writing variants of the same family.
            if !name.starts_with('@') && !out.contains(&name) {
                out.push(name);
            }
        }
        1
    }

    let mut fonts = Vec::new();
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return fonts;
        }
        let lf = LOGFONTW {
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        EnumFontFamiliesExW(
            dc,
            &lf,
            Some(collect_face),
            &mut fonts as *mut Vec<String> as LPARAM,
            0,
        );
        ReleaseDC(std::ptr::null_mut(), dc);
    }
    fonts.sort_by_key(|name| name.to_lowercase());
    fonts
}

fn reset_config_diag() {
    if let Some(last) = CONFIG_DIAG.get() {
        last.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Config parse errors repeat every 1-second refresh; log only when the error
/// text changes so the taskbar log stays useful.
fn report_config_issue(message: String) {
    let last = CONFIG_DIAG.get_or_init(|| Mutex::new(String::new()));
    let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
    if *last != message {
        *last = message.clone();
        drop(last);
        log_line("WARN", &message);
    }
}

fn set_diag_state(ui: &mut Ui, level: &str, key: &str, message: &str) {
    if ui.diag.last_state == key {
        return;
    }
    ui.diag.last_state.clear();
    ui.diag.last_state.push_str(key);
    ui.diag.awaiting_first_render = key.starts_with("shown:");
    if !message.is_empty() {
        log_line(level, message);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn value_text(chip: &Chip) -> String {
    if chip.charging {
        format!("{}% ⚡", chip.pct)
    } else {
        format!("{}%", chip.pct)
    }
}

fn parse_hex_color(raw: &str) -> Option<COLORREF> {
    let hex = raw.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(rgb(r, g, b))
}

fn contrast_color(bg: COLORREF) -> COLORREF {
    let r = (bg & 0xff) as i64;
    let g = ((bg >> 8) & 0xff) as i64;
    let b = ((bg >> 16) & 0xff) as i64;
    if r + g + b > 384 {
        rgb(0, 0, 0)
    } else {
        rgb(255, 255, 255)
    }
}

fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| -> u32 {
        let x = ((a >> shift) & 0xff) as f32;
        let y = ((b >> shift) & 0xff) as f32;
        (x + (y - x) * t).round().clamp(0.0, 255.0) as u32
    };
    ch(0) | (ch(8) << 8) | (ch(16) << 16)
}

fn make_font_quality(face_name: &str, px: i32, quality: u32, weight: i32) -> HFONT {
    unsafe {
        let face = wide(face_name);
        CreateFontW(
            -px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            quality,
            0,
            face.as_ptr(),
        )
    }
}

fn make_strip_font(face_name: &str, px: i32, antialias: bool) -> HFONT {
    // TrafficMonitor's live GDI path creates the font with DEFAULT_QUALITY;
    // with system ClearType enabled this gives the softer RGB subpixel edges
    // it shows on the taskbar. An explicit CLEARTYPE_QUALITY looked sharper
    // than TrafficMonitor in the pixel comparison.
    make_font_quality(
        face_name,
        px,
        if antialias { DEFAULT_QUALITY as u32 } else { 3 },
        400,
    )
}

fn load_icon_rgba(icon: &IconSource, px: u32, fg: COLORREF) -> Option<image::RgbaImage> {
    let (bytes, builtin) = match icon {
        IconSource::Builtin(kind) => {
            let bytes: &[u8] = match *kind {
                "mouse" => include_bytes!("taskbar_icons/mouse.png"),
                "keyboard" => include_bytes!("taskbar_icons/keyboard.png"),
                "gamepad" => include_bytes!("taskbar_icons/gamepad.png"),
                "headset" => include_bytes!("taskbar_icons/headset.png"),
                _ => include_bytes!("taskbar_icons/default.png"),
            };
            (bytes.to_vec(), true)
        }
        IconSource::File(path) => match std::fs::read(path) {
            Ok(bytes) => (bytes, false),
            Err(_) => (include_bytes!("taskbar_icons/default.png").to_vec(), true),
        },
    };
    let mut img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    if builtin {
        let r = (fg & 0xff) as u8;
        let g = ((fg >> 8) & 0xff) as u8;
        let b = ((fg >> 16) & 0xff) as u8;
        for p in img.pixels_mut() {
            p[0] = r;
            p[1] = g;
            p[2] = b;
        }
    }
    if img.width() != px || img.height() != px {
        img = image::imageops::resize(&img, px, px, image::imageops::FilterType::Triangle);
    }
    Some(img)
}

fn measure_text(dc: HDC, text: &str) -> i32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut sz = SIZE::default();
    unsafe {
        GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32, &mut sz);
    }
    sz.cx
}

fn screen_dpi(hwnd: HWND) -> i32 {
    unsafe {
        // GetDC(NULL)/GetDeviceCaps stays at the system DPI in a PMv2 thread
        // after the user changes the primary display's scaling at runtime
        // (e.g. 125% -> 200%), so the strip kept 15px text in a 40px window.
        // Query the actual strip window DPI; it follows the monitor change.
        if !hwnd.is_null() {
            let d = GetDpiForWindow(hwnd);
            if d >= 96 {
                return d as i32;
            }
        }
        let dc = GetDC(std::ptr::null_mut());
        let d = GetDeviceCaps(dc, LOGPIXELSY as i32);
        ReleaseDC(std::ptr::null_mut(), dc);
        if d >= 96 { d } else { 96 }
    }
}

fn dpi_scale(pixel: i32, dpi: i32) -> i32 {
    (pixel * dpi + 48) / 96
}

fn requested_font_px(cfg: &TaskbarConfig, dpi: i32) -> i32 {
    if cfg.font_unit == "px" {
        cfg.font_px.clamp(6, 32)
    } else {
        ((cfg.font_pt * dpi + 36) / 72).max(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StripMetrics {
    height: i32,
    row_h: i32,
    font_px: i32,
    item_space: i32,
}

/// Pure layout math for the taskbar strip. Keeping this independent from HWND
/// calls makes the TrafficMonitor-style metrics testable without a desktop.
fn strip_metrics(task_h: i32, rows: usize, cfg: &TaskbarConfig, dpi: i32) -> StripMetrics {
    let rows = rows.max(1);
    let row_gap = cfg.row_gap.max(0);
    let pad_top = cfg.pad_top.max(0);
    let pad_bottom = cfg.pad_bottom.max(0);
    let gaps = row_gap * (rows as i32 - 1) + pad_top + pad_bottom;
    let available_h = (task_h - 6 - gaps).max(rows as i32).max(20);
    // TrafficMonitor uses DPI(32) for a two-line taskbar window (two 16px
    // rows at 96 DPI) and scales font points with the taskbar DPI.
    let target_h = if rows <= 2 {
        dpi_scale(32, dpi)
    } else {
        dpi_scale(16, dpi) * rows as i32
    };
    let min_row_h = if rows <= 3 { 12 } else { 10 };
    let min_h = (rows as i32 * min_row_h).min(available_h);
    let h = target_h.min(available_h).max(min_h);
    let row_h = (h / rows as i32).max(1);
    let height = pad_top + pad_bottom + row_h * rows as i32 + row_gap * (rows as i32 - 1);
    let font_px = requested_font_px(cfg, dpi).min((row_h - 2).max(8)).max(6);
    StripMetrics {
        height,
        row_h,
        font_px,
        item_space: cfg.device_gap.max(0),
    }
}

fn layout_chips(chips: &[Chip], cfg: &TaskbarConfig, font_px: i32, row_h: i32) -> (Vec<Chip>, i32) {
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let font = make_strip_font(&cfg.font_family, font_px, true);
        let old = SelectObject(dc, font as _);
        let compact = cfg.style == "compact";
        let icon_px = if cfg.style == "icon" || compact {
            (font_px + 4).clamp(14, 20)
        } else {
            0
        };
        let icon_gap = if cfg.style == "icon" {
            3
        } else if compact {
            2
        } else {
            0
        };
        let count = chips.len();
        if count == 0 {
            SelectObject(dc, old);
            DeleteObject(font as _);
            ReleaseDC(std::ptr::null_mut(), dc);
            return (Vec::new(), 40);
        }
        let per_line = cfg.per_line.min(count).max(1);
        let rows = count.div_ceil(per_line);
        let mut widths = vec![0i32; count];
        for (i, chip) in chips.iter().enumerate() {
            if compact {
                let value_w = measure_text(dc, &value_text(chip));
                widths[i] = icon_px + icon_gap + value_w;
            } else {
                let name_w = measure_text(dc, &chip.short);
                let value_w = measure_text(dc, &value_text(chip));
                let left_w = icon_px + icon_gap + name_w;
                widths[i] = left_w + cfg.item_gap + value_w;
            }
        }
        let mut col_widths = vec![0i32; per_line];
        for (i, width) in widths.iter().enumerate() {
            let col = i % per_line;
            col_widths[col] = col_widths[col].max(*width);
        }
        let mut out = Vec::with_capacity(count);
        let pad_left = cfg.pad_left.max(0);
        let pad_right = cfg.pad_right.max(0);
        let pad_top = cfg.pad_top.max(0);
        let device_gap = cfg.device_gap.max(0);
        let row_gap = cfg.row_gap.max(0);
        let mut col_x = Vec::with_capacity(per_line);
        let mut cursor = pad_left;
        for col_w in &col_widths {
            col_x.push(cursor);
            cursor += *col_w + device_gap;
        }
        let total_width = (cursor - device_gap + pad_right).max(0);
        for row in 0..rows {
            for col in 0..per_line {
                let i = row * per_line + col;
                if i >= count {
                    break;
                }
                let mut c = chips[i].clone();
                let x = col_x[col];
                let col_w = col_widths[col];
                c.x = x;
                c.y = pad_top + row as i32 * (row_h + row_gap);
                c.w = col_w;
                c.h = row_h;
                if compact {
                    c.icon_x = x;
                    c.name_x = x;
                    c.value_x = x + icon_px + icon_gap;
                } else {
                    let name_w = measure_text(dc, &c.short);
                    let value_w = measure_text(dc, &value_text(&c));
                    let left_w = icon_px + icon_gap + name_w;
                    let content_l = x;
                    let content_r = x + col_w;
                    let (left_x, value_x) =
                        match (cfg.name_align.as_str(), cfg.value_align.as_str()) {
                            ("left", "left") => (content_l, content_l + left_w + cfg.item_gap),
                            ("left", "right") => (content_l, content_r - value_w),
                            ("right", "left") => (content_r - left_w, content_l),
                            _ => {
                                let vx = content_r - value_w;
                                (vx - left_w - cfg.item_gap, vx)
                            }
                        };
                    c.icon_x = left_x;
                    c.name_x = left_x + icon_px + icon_gap;
                    c.value_x = value_x;
                }
                out.push(c);
            }
        }
        SelectObject(dc, old);
        DeleteObject(font as _);
        ReleaseDC(std::ptr::null_mut(), dc);
        (out, total_width)
    }
}

/// Vertical taskbars are narrow across the taskbar thickness, so the regular
/// horizontal chip rows do not fit. Render each device as an upright compact
/// cell instead: icon above, battery value (with charging bolt) below. Cells
/// stack along the vertical long axis; `per_line` is "devices per column".
/// If wrapping into multiple columns would exceed the taskbar thickness, fall
/// back to one column containing all devices.
fn layout_chips_vertical(
    chips: &[Chip],
    cfg: &TaskbarConfig,
    taskbar_thickness: i32,
    taskbar_length: i32,
    dpi: i32,
) -> (Vec<Chip>, i32, i32, i32) {
    if chips.is_empty() {
        return (Vec::new(), 0, 0, requested_font_px(cfg, dpi));
    }
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let count = chips.len();
        let base_font = requested_font_px(cfg, dpi);
        let start_font = (base_font * 9 / 10).max(10).min(base_font);
        let max_w = (taskbar_thickness - 8).max(16);
        let max_h = (taskbar_length - 8).max(20);
        let pad_left = cfg.pad_left.max(0);
        let pad_right = cfg.pad_right.max(0);
        let pad_top = cfg.pad_top.max(0);
        let pad_bottom = cfg.pad_bottom.max(0);
        let col_gap = cfg.device_gap.max(0);
        let row_gap = cfg.row_gap.max(0);
        let per_col = cfg.per_line.min(count).max(1);
        for font_px in (8..=start_font).rev() {
            let font = make_strip_font(&cfg.font_family, font_px, true);
            let old_font = SelectObject(dc, font as _);
            let value_widths: Vec<i32> = chips
                .iter()
                .map(|c| measure_text(dc, &value_text(c)))
                .collect();
            SelectObject(dc, old_font);
            DeleteObject(font as _);
            let icon_px = (font_px + 4).clamp(14, 20);
            let cell_h = icon_px + 1 + font_px + 4;
            let cell_widths: Vec<i32> = value_widths.iter().map(|w| (*w).max(icon_px)).collect();
            let build = |rows: usize, cols: usize, col_widths: &[i32]| {
                let mut out = Vec::with_capacity(count);
                let mut col_x = Vec::with_capacity(cols);
                let mut cursor = pad_left;
                for cw in col_widths {
                    col_x.push(cursor);
                    cursor += *cw + col_gap;
                }
                let width = pad_left
                    + pad_right
                    + col_widths.iter().sum::<i32>()
                    + col_gap * (cols as i32 - 1);
                let height = pad_top
                    + pad_bottom
                    + rows as i32 * cell_h
                    + row_gap * (rows as i32 - 1).max(0);
                for (i, value_w) in value_widths.iter().enumerate() {
                    let col = i / rows;
                    let row = i % rows;
                    let mut c = chips[i].clone();
                    c.x = col_x[col];
                    c.y = pad_top + row as i32 * (cell_h + row_gap);
                    c.w = col_widths[col];
                    c.h = cell_h;
                    c.stacked = true;
                    c.icon_x = c.x + (c.w - icon_px) / 2;
                    c.name_x = c.x;
                    c.value_x = c.x + (c.w - *value_w) / 2;
                    out.push(c);
                }
                (out, width, height)
            };
            // Preferred: column-major grid with per_line devices per column.
            let rows_wrap = per_col;
            let cols_wrap = count.div_ceil(rows_wrap);
            let mut col_widths_wrap = vec![0i32; cols_wrap];
            for (i, width) in cell_widths.iter().enumerate() {
                let col = i / rows_wrap;
                col_widths_wrap[col] = col_widths_wrap[col].max(*width);
            }
            let width_wrap = pad_left
                + pad_right
                + col_widths_wrap.iter().sum::<i32>()
                + col_gap * (cols_wrap as i32 - 1);
            let height_wrap = pad_top
                + pad_bottom
                + rows_wrap as i32 * cell_h
                + row_gap * (rows_wrap as i32 - 1).max(0);
            if width_wrap <= max_w && height_wrap <= max_h {
                let (out, width, height) = build(rows_wrap, cols_wrap, &col_widths_wrap);
                ReleaseDC(std::ptr::null_mut(), dc);
                return (out, width, height, font_px);
            }
            // Narrow taskbar thickness cannot fit multiple columns: stack all
            // devices in a single column so the setting never hides devices.
            let rows_single = count;
            let cell_max = cell_widths.iter().copied().max().unwrap_or(icon_px);
            let width_single = pad_left + pad_right + cell_max;
            let height_single = pad_top
                + pad_bottom
                + rows_single as i32 * cell_h
                + row_gap * (rows_single as i32 - 1).max(0);
            if width_single <= max_w && height_single <= max_h {
                let (out, width, height) = build(rows_single, 1, &[cell_max]);
                ReleaseDC(std::ptr::null_mut(), dc);
                return (out, width, height, font_px);
            }
        }
        ReleaseDC(std::ptr::null_mut(), dc);
        (Vec::new(), 0, 0, start_font)
    }
}

fn valid_icon_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
}

fn pack_icon_file(pack_dir: &str, raw: &str) -> Option<PathBuf> {
    let rel = Path::new(raw);
    if raw.trim().is_empty()
        || rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
        || !valid_icon_extension(rel)
    {
        return None;
    }
    let base = Path::new(pack_dir).join("ui");
    let base_canon = base.canonicalize().ok()?;
    let candidate = base.join(rel).canonicalize().ok()?;
    if !candidate.starts_with(&base_canon) || !candidate.is_file() {
        return None;
    }
    Some(candidate)
}

fn user_icon_file(raw: &str) -> Option<PathBuf> {
    if raw.trim().is_empty() {
        return None;
    }
    let path = resolve_data_path(raw);
    if path.is_file() && valid_icon_extension(&path) {
        Some(path)
    } else {
        None
    }
}

fn builtin_icon_source(kind: &str) -> IconSource {
    IconSource::Builtin(match kind {
        "mouse" => "mouse",
        "keyboard" => "keyboard",
        "gamepad" => "gamepad",
        "headset" => "headset",
        _ => "default",
    })
}

/// Pure precedence for explicit sources: manual override (custom file or
/// built-in type) > device-pack icon > declared device type. Returns None when
/// HID usage detection / the default remains to be applied by the caller.
fn pick_explicit_icon(
    over: Option<&IconOverride>,
    custom_file: Option<PathBuf>,
    pack_icon: Option<PathBuf>,
    device_type: Option<&str>,
) -> Option<IconSource> {
    if let Some(over) = over {
        match over.mode.as_str() {
            "custom" => {
                if let Some(path) = custom_file {
                    return Some(IconSource::File(path));
                }
                // A missing/broken custom file falls through to automatic sources.
            }
            mode if crosshid::pack::valid_device_type(mode) => {
                return Some(builtin_icon_source(mode));
            }
            _ => {}
        }
    }
    if let Some(path) = pack_icon {
        return Some(IconSource::File(path));
    }
    if let Some(kind) = device_type.filter(|t| crosshid::pack::valid_device_type(t)) {
        return Some(builtin_icon_source(kind));
    }
    None
}

/// Resolve the taskbar icon with precedence:
/// user override > device-pack icon > declared type > HID usage detection > default.
fn resolve_icon(
    pack: &crosshid::pack::DevicePack,
    pack_dir: &str,
    cfg: &TaskbarConfig,
) -> IconSource {
    let over = cfg.icons.get(&pack.pack.id);
    let custom_file = over
        .filter(|o| o.mode == "custom")
        .and_then(|o| user_icon_file(&o.path));
    let pack_icon = pack
        .ui
        .as_ref()
        .and_then(|ui| ui.taskbar.as_ref())
        .and_then(|tb| tb.icon.as_deref())
        .and_then(|raw| pack_icon_file(pack_dir, raw));
    if let Some(icon) =
        pick_explicit_icon(over, custom_file, pack_icon, pack.device.r#type.as_deref())
    {
        return icon;
    }
    if let Some(kind) = crosshid::hid::detect_kind(pack) {
        return builtin_icon_source(kind);
    }
    IconSource::Builtin("default")
}

/// Render the taskbar icon a pack would currently use as a small PNG data URL,
/// for the device-list preview. This uses the same priority as the native strip:
/// manual override > pack icon > device type > HID usage > default.
pub fn icon_preview_data_url(state: &crate::State, pack_id: &str) -> Result<String, String> {
    let (pack, dir) = {
        let packs = state.packs.lock().unwrap();
        let loaded = packs
            .iter()
            .find(|p| p.pack.pack.id == pack_id)
            .ok_or_else(|| format!("未知设备包: {pack_id}"))?;
        (loaded.pack.clone(), loaded.dir.clone())
    };
    let cfg = load_config();
    let icon = resolve_icon(&pack, &dir, &cfg);
    let img = load_icon_rgba(&icon, 32, rgb(199, 205, 214))
        .ok_or_else(|| "读取任务栏图标失败".to_string())?;
    rgba_data_url(img)
}

fn rgba_data_url(img: image::RgbaImage) -> Result<String, String> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| format!("编码任务栏图标失败: {e}"))?;
    {
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(cursor.into_inner());
        Ok(format!("data:image/png;base64,{encoded}"))
    }
}

/// Preview data URLs for the concrete icon choices shown in the device icon
/// editor: the five built-in glyphs plus the pack-provided icon when present.
pub fn icon_choices_data_urls(
    state: &crate::State,
    pack_id: &str,
) -> Result<BTreeMap<String, String>, String> {
    let (pack, dir) = {
        let packs = state.packs.lock().unwrap();
        let loaded = packs
            .iter()
            .find(|p| p.pack.pack.id == pack_id)
            .ok_or_else(|| format!("未知设备包: {pack_id}"))?;
        (loaded.pack.clone(), loaded.dir.clone())
    };
    let mut out = BTreeMap::new();
    for kind in ["mouse", "keyboard", "gamepad", "headset", "default"] {
        if let Some(img) = load_icon_rgba(&IconSource::Builtin(kind), 24, rgb(199, 205, 214))
            && let Ok(url) = rgba_data_url(img)
        {
            out.insert(kind.to_string(), url);
        }
    }
    let pack_icon = pack
        .ui
        .as_ref()
        .and_then(|ui| ui.taskbar.as_ref())
        .and_then(|tb| tb.icon.as_deref())
        .and_then(|raw| pack_icon_file(&dir, raw));
    if let Some(path) = pack_icon
        && let Some(img) = load_icon_rgba(&IconSource::File(path), 24, rgb(199, 205, 214))
        && let Ok(url) = rgba_data_url(img)
    {
        out.insert("pack".into(), url);
    }
    Ok(out)
}

struct DeviceSnapshot {
    fresh: Vec<Chip>,
    connected: BTreeSet<String>,
}

/// Debug-only test hook: feed deterministic `pack=pct,charging` lines through
/// `CROSSHID_TEST_BATTERY_FILE` so full-charge/low-battery alert transitions
/// can be exercised without waiting for a physical battery. Never compiled
/// into release builds.
#[cfg(debug_assertions)]
fn apply_test_battery_override_text(devices: &mut [Chip], text: &str) {
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((pack, spec)) = line.split_once('=') else {
            continue;
        };
        let mut parts = spec.split(',');
        let Some(pct) = parts.next().and_then(|s| s.trim().parse::<i64>().ok()) else {
            continue;
        };
        let charging = matches!(
            parts.next().map(str::trim),
            Some("1" | "true" | "charging" | "on")
        );
        if let Some(chip) = devices.iter_mut().find(|c| c.pack == pack.trim()) {
            chip.pct = pct;
            chip.charging = charging;
            chip.stale = false;
            chip.age_secs = 0;
            chip.low = false;
        }
    }
}

#[cfg(debug_assertions)]
fn apply_test_battery_override(devices: &mut [Chip]) {
    if let Ok(path) = std::env::var("CROSSHID_TEST_BATTERY_FILE")
        && let Ok(text) = std::fs::read_to_string(path)
    {
        apply_test_battery_override_text(devices, &text);
    }
}

#[cfg(not(debug_assertions))]
fn apply_test_battery_override(_devices: &mut [Chip]) {}

fn collect_devices(state: &crate::State, cfg: &TaskbarConfig) -> DeviceSnapshot {
    const PROBE_REFRESH_MS: u64 = 2_000;
    let now = now_ms();
    PROBE_CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let refresh = match &*slot {
            None => true,
            Some((_, last)) => now.saturating_sub(*last) >= PROBE_REFRESH_MS,
        };
        if refresh {
            if let Some((cache, last)) = slot.as_mut() {
                cache.refresh();
                *last = now;
            } else {
                *slot = Some((crosshid::hid::ProbeCache::new(), now));
            }
        }
        let probe = &slot.as_ref().expect("probe cache initialized").0;
        collect_devices_snapshot_with(state, cfg, |pack| probe.is_connected(pack))
    })
}

#[cfg(test)]
fn collect_devices_with(
    state: &crate::State,
    cfg: &TaskbarConfig,
    connected: impl Fn(&crosshid::pack::DevicePack) -> bool,
) -> Vec<Chip> {
    collect_devices_snapshot_with(state, cfg, connected).fresh
}

fn collect_devices_snapshot_with(
    state: &crate::State,
    cfg: &TaskbarConfig,
    connected: impl Fn(&crosshid::pack::DevicePack) -> bool,
) -> DeviceSnapshot {
    // Debug-only test hook: let a no-hardware VM display deterministic chips
    // without pretending real HID devices are connected. Never compiled into
    // release builds.
    let fake_devices =
        cfg!(debug_assertions) && std::env::var_os("CROSSHID_TEST_FAKE_DEVICES").is_some();
    let entries: Vec<(Arc<crosshid::pack::DevicePack>, String, String, String)> = {
        let packs = state.packs.lock().unwrap();
        packs
            .iter()
            .map(|loaded| {
                (
                    loaded.pack.clone(),
                    loaded.pack.pack.name.clone(),
                    loaded.pack.device.model.clone(),
                    loaded.dir.clone(),
                )
            })
            .collect()
    };
    let values = state.current_values().lock().unwrap().clone();
    let now = now_ms();
    let grace_ms = cfg.stale_grace_secs as u64 * 1000;
    let mut out = Vec::new();
    let mut connected_ids = BTreeSet::new();
    for (pack, name, model, dir) in entries {
        if !fake_devices && !connected(&pack) {
            continue;
        }
        let id = pack.pack.id.clone();
        connected_ids.insert(id.clone());
        let ov = cfg.device_overrides.get(&id);
        if ov.is_some_and(|o| o.hidden) {
            continue;
        }
        let mut name = name;
        let mut short = if model.trim().is_empty() {
            name.clone()
        } else {
            model.clone()
        };
        if let Some(custom) = ov.map(|o| o.name.trim()).filter(|s| !s.is_empty()) {
            name = custom.to_string();
            short = custom.to_string();
        }
        let charging = pack.capabilities.iter().find_map(|(key, cap)| {
            if cap.kind == "listen"
                && cap.field.as_ref().and_then(|f| f.unit.as_deref()) == Some("charge")
            {
                values.get(&format!("{id}:{key}")).copied()
            } else {
                None
            }
        }) == Some(2);
        for (key, cap) in &pack.capabilities {
            if cap.kind != "listen"
                || cap.field.as_ref().and_then(|f| f.unit.as_deref()) != Some("%")
            {
                continue;
            }
            let pct = values
                .get(&format!("{id}:{key}"))
                .copied()
                .or_else(|| fake_devices.then_some(50));
            if let Some(pct) = pct {
                let icon = resolve_icon(&pack, &dir, cfg);
                let updated_at = crate::listener::last_update_ms(&format!("{id}:{key}"));
                let (stale, age_secs) = match updated_at {
                    Some(t) if cfg.stale_grace_secs > 0 => {
                        let age = now.saturating_sub(t);
                        (age > grace_ms, age / 1000)
                    }
                    _ => (false, 0),
                };
                out.push(Chip {
                    pack: id.clone(),
                    name: name.clone(),
                    short: short.clone(),
                    pct,
                    stale,
                    age_secs,
                    low: false,
                    charging: charging && !stale,
                    icon,
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                    icon_x: 0,
                    name_x: 0,
                    value_x: 0,
                    stacked: false,
                });
                break;
            }
        }
    }
    match cfg.sort.as_str() {
        "lowest" => out.sort_by_key(|c| c.pct),
        "highest" => out.sort_by_key(|c| std::cmp::Reverse(c.pct)),
        _ => {}
    }
    out.truncate(cfg.max_devices);
    DeviceSnapshot {
        fresh: out,
        connected: connected_ids,
    }
}

/// Composite one straight-alpha pixel over a premultiplied BGRA buffer.
fn blend_pixel_over(dst: &mut [u8], idx: usize, r: u8, g: u8, b: u8, a: u32) {
    if a == 0 || idx + 3 >= dst.len() {
        return;
    }
    let inv = 255 - a;
    let out_b = (b as u32 * a / 255) + (dst[idx] as u32 * inv / 255);
    let out_g = (g as u32 * a / 255) + (dst[idx + 1] as u32 * inv / 255);
    let out_r = (r as u32 * a / 255) + (dst[idx + 2] as u32 * inv / 255);
    let out_a = a + (dst[idx + 3] as u32 * inv / 255);
    dst[idx] = out_b.min(255) as u8;
    dst[idx + 1] = out_g.min(255) as u8;
    dst[idx + 2] = out_r.min(255) as u8;
    dst[idx + 3] = out_a.min(255) as u8;
}

fn fill_buffer_rect(buf: &mut [u8], w: i32, h: i32, rect: (i32, i32, i32, i32), color: COLORREF) {
    let (x, y, rw, rh) = rect;
    let b = ((color >> 16) & 0xff) as u8;
    let g = ((color >> 8) & 0xff) as u8;
    let r = (color & 0xff) as u8;
    for yy in y.max(0)..(y + rh).min(h) {
        for xx in x.max(0)..(x + rw).min(w) {
            let idx = ((yy * w + xx) * 4) as usize;
            buf[idx] = b;
            buf[idx + 1] = g;
            buf[idx + 2] = r;
            buf[idx + 3] = 255;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_mask(
    buf: &mut [u8],
    w: i32,
    h: i32,
    chips: &[Chip],
    font_px: i32,
    font_family: &str,
    fg: COLORREF,
    dim_fg: COLORREF,
    values_only: bool,
) {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let mem = CreateCompatibleDC(std::ptr::null_mut());
        let bmp = CreateDIBSection(
            mem,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if mem.is_null() || bmp.is_null() || bits.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp as _);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            return;
        }
        let old = SelectObject(mem, bmp as _);
        std::ptr::write_bytes(bits as *mut u8, 0, (w * h * 4) as usize);
        let font = make_strip_font(font_family, font_px, true);
        let old_font = SelectObject(mem, font as _);
        SetBkMode(mem, 1);
        SetTextColor(mem, rgb(255, 255, 255));
        for chip in chips {
            let single_row = chip.h > font_px * 2;
            let v_off = if single_row { 1 } else { 0 };
            if !values_only {
                let name = wide(&chip.short);
                let mut rc = RECT {
                    left: chip.name_x,
                    top: chip.y + v_off,
                    right: chip.x + chip.w,
                    bottom: chip.y + chip.h + v_off,
                };
                DrawTextW(
                    mem,
                    name.as_ptr(),
                    (name.len() - 1) as i32,
                    &mut rc,
                    0x20 | 0x4 | 0x800,
                );
            }
            let value = wide(&value_text(chip));
            let (value_top, value_bottom) = if chip.stacked {
                let icon_px = (font_px + 4).clamp(14, 20);
                (chip.y + icon_px + 1, chip.y + chip.h)
            } else {
                (chip.y + v_off, chip.y + chip.h + v_off)
            };
            let mut rv = RECT {
                left: chip.value_x,
                top: value_top,
                right: chip.x + chip.w,
                bottom: value_bottom,
            };
            DrawTextW(
                mem,
                value.as_ptr(),
                (value.len() - 1) as i32,
                &mut rv,
                0x20 | 0x4 | 0x800,
            );
        }
        let mask = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        for chip in chips {
            let color = if chip.stale { dim_fg } else { fg };
            let fr = (color & 0xff) as u8;
            let fg_g = ((color >> 8) & 0xff) as u8;
            let fb = ((color >> 16) & 0xff) as u8;
            for yy in chip.y.max(0)..(chip.y + chip.h).min(h) {
                for xx in chip.x.max(0)..(chip.x + chip.w).min(w) {
                    let off = ((yy * w + xx) * 4) as usize;
                    // GDI ClearType writes subpixel RGB coverage. Recover
                    // luminance alpha the same way TrafficMonitor's GDI path
                    // does, but per chip so stale text can be dimmed.
                    let sum = mask[off] as u32 + mask[off + 1] as u32 + mask[off + 2] as u32;
                    let coverage = ((sum as f32) * 0.334).min(255.0) as u32;
                    if coverage > 0 {
                        blend_pixel_over(buf, off, fr, fg_g, fb, coverage);
                    }
                }
            }
        }
        SelectObject(mem, old_font);
        DeleteObject(font as _);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
    }
}

/// TrafficMonitor's current transparent GDI path paints ClearType text onto
/// the taskbar color and uses that color as the layered-window key. Keep the
/// same RGB subpixel result inside our per-pixel-alpha buffer: draw text with
/// GDI ClearType onto a matte DIB filled with the sampled taskbar color, then
/// expose non-matte pixels as opaque (alpha=255) and matte pixels as the
/// imperceptible alpha=1 hit-test background. This preserves the colored
/// ClearType fringes and stroke weight instead of collapsing them to a gray
/// mask. Returns false if the DIB could not be created so callers can fall
/// back to draw_text_mask.
#[allow(clippy::too_many_arguments)]
fn draw_text_colorkey(
    buf: &mut [u8],
    w: i32,
    h: i32,
    chips: &[Chip],
    font_px: i32,
    font_family: &str,
    fg: COLORREF,
    dim_fg: COLORREF,
    bg: COLORREF,
    dpi: i32,
) -> bool {
    if w <= 0 || h <= 0 || chips.is_empty() {
        return false;
    }
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let mem = CreateCompatibleDC(std::ptr::null_mut());
        let bmp = CreateDIBSection(
            mem,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if mem.is_null() || bmp.is_null() || bits.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp as _);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            return false;
        }
        let mask = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        // Use a neutral luminance matte rather than preserving the wallpaper's
        // blue/warm tint in every ClearType edge. TrafficMonitor's color-key
        // background is likewise near-neutral, which keeps subpixel fringes
        // from looking over-sharp/haloed against a tinted taskbar.
        let avg = ((bg & 0xff) + ((bg >> 8) & 0xff) + ((bg >> 16) & 0xff)) / 3;
        // Slightly below the local taskbar average: TrafficMonitor's sampled
        // color-key background here is ~RGB(210,210,211), while the local
        // translucent wallpaper pixels average ~226. Matching a near-neutral
        // matte just below the average avoids making our antialias fringe
        // lighter/brighter (which reads as extra sharpening) than TM's.
        let matte = (avg * 23 / 25).clamp(0, 255) as u8;
        let matte_r = matte;
        let matte_g = matte;
        let matte_b = matte;
        for px in mask.as_chunks_mut::<4>().0 {
            px[0] = matte_b;
            px[1] = matte_g;
            px[2] = matte_r;
            px[3] = 0;
        }
        let old = SelectObject(mem, bmp as _);
        let font = make_strip_font(font_family, font_px, true);
        let old_font = SelectObject(mem, font as _);
        SetBkMode(mem, 1);
        for chip in chips {
            // Center the visible GDI glyphs in each row at every DPI. The old
            // fixed -1px tweak was tuned at 96 DPI and left two-row layouts
            // ~1.5 logical px high (visible as uneven top/bottom spacing at
            // 200%); scale the optical correction with the current monitor.
            let v_off = dpi_scale(1, dpi).max(1);
            let color = if chip.stale { dim_fg } else { fg };
            SetTextColor(mem, color);
            let name = wide(&chip.short);
            let mut rc = RECT {
                left: chip.name_x,
                top: chip.y + v_off,
                right: chip.x + chip.w,
                bottom: chip.y + chip.h + v_off,
            };
            DrawTextW(
                mem,
                name.as_ptr(),
                (name.len() - 1) as i32,
                &mut rc,
                0x20 | 0x4 | 0x800,
            );
            let value = wide(&value_text(chip));
            let mut rv = RECT {
                left: chip.value_x,
                top: chip.y + v_off,
                right: chip.x + chip.w,
                bottom: chip.y + chip.h + v_off,
            };
            DrawTextW(
                mem,
                value.as_ptr(),
                (value.len() - 1) as i32,
                &mut rv,
                0x20 | 0x4 | 0x800,
            );
        }
        let _ = GdiFlush();
        for (i, px) in mask.as_chunks::<4>().0.iter().enumerate() {
            let off = i * 4;
            let (b, g, r) = (px[0], px[1], px[2]);
            if r == matte_r && g == matte_g && b == matte_b {
                buf[off] = 0;
                buf[off + 1] = 0;
                buf[off + 2] = 0;
                buf[off + 3] = 1;
            } else {
                buf[off] = b;
                buf[off + 1] = g;
                buf[off + 2] = r;
                buf[off + 3] = 255;
            }
        }
        SelectObject(mem, old_font);
        DeleteObject(font as _);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        true
    }
}

fn note_render_failure(ctx: &Arc<Ctx>, stage: &str, error: u32) {
    let now = now_ms();
    let (should_log, count) = {
        let mut ui = ctx.ui.lock().unwrap();
        ui.diag.consecutive_render_failures = ui.diag.consecutive_render_failures.saturating_add(1);
        ui.diag.render_fail_total = ui.diag.render_fail_total.saturating_add(1);
        let should_log =
            now.saturating_sub(ui.diag.last_render_error_log_ms) >= ERROR_LOG_INTERVAL_MS;
        if should_log {
            ui.diag.last_render_error_log_ms = now;
        }
        (should_log, ui.diag.consecutive_render_failures)
    };
    if should_log {
        log_line(
            "ERROR",
            &format!(
                "taskbar render failed at {stage}: error={error}, consecutive_failures={count}"
            ),
        );
    }
}

fn note_render_success(ctx: &Arc<Ctx>, width: i32, height: i32) {
    let now = now_ms();
    let message = {
        let mut ui = ctx.ui.lock().unwrap();
        let previous_failures = ui.diag.consecutive_render_failures;
        let first = ui.diag.awaiting_first_render;
        ui.diag.last_render_ok_ms = now;
        ui.diag.consecutive_render_failures = 0;
        ui.diag.render_ok_total = ui.diag.render_ok_total.saturating_add(1);
        ui.diag.awaiting_first_render = false;
        if previous_failures > 0 {
            Some(format!(
                "UpdateLayeredWindow recovered after {previous_failures} failure(s): {width}x{height}; ok_total={}, fail_total={}, watchdog_recoveries={}",
                ui.diag.render_ok_total, ui.diag.render_fail_total, ui.diag.watchdog_recoveries
            ))
        } else if first {
            Some(format!(
                "first layered frame rendered: {width}x{height}; ok_total={}, watchdog_recoveries={}",
                ui.diag.render_ok_total, ui.diag.watchdog_recoveries
            ))
        } else {
            None
        }
    };
    if let Some(message) = message {
        log_line("INFO", &message);
    }
}

fn blend_premul_over(dst: &mut [u8], idx: usize, b: u8, g: u8, r: u8, a: u8) {
    let inv = 255 - a as u32;
    dst[idx] = (b as u32 + dst[idx] as u32 * inv / 255).min(255) as u8;
    dst[idx + 1] = (g as u32 + dst[idx + 1] as u32 * inv / 255).min(255) as u8;
    dst[idx + 2] = (r as u32 + dst[idx + 2] as u32 * inv / 255).min(255) as u8;
    dst[idx + 3] = (a as u32 + dst[idx + 3] as u32 * inv / 255).min(255) as u8;
}

/// Experimental DirectWrite/Direct2D text path. Returns false on any
/// initialization/draw failure so the caller can fall back to GDI.
#[allow(clippy::too_many_arguments)]
fn draw_text_directwrite_group(
    buf: &mut [u8],
    w: i32,
    h: i32,
    chips: &[&Chip],
    font_px: i32,
    font_family: &str,
    fg: COLORREF,
    values_only: bool,
) -> bool {
    let mut runs: Vec<crate::dw_text::TextRun> = Vec::new();
    for chip in chips {
        let right = chip.x + chip.w;
        if !values_only {
            runs.push(crate::dw_text::TextRun {
                text: chip.short.clone(),
                x: chip.name_x,
                y: chip.y,
                right,
                height: chip.h,
            });
        }
        runs.push(crate::dw_text::TextRun {
            text: value_text(chip),
            x: chip.value_x,
            y: if chip.stacked {
                chip.y + (font_px + 4).clamp(14, 20) + 1
            } else {
                chip.y
            },
            right,
            height: if chip.stacked {
                chip.h - (font_px + 4).clamp(14, 20) - 1
            } else {
                chip.h
            },
        });
    }
    let r = (fg & 0xff) as u8;
    let g = ((fg >> 8) & 0xff) as u8;
    let b = ((fg >> 16) & 0xff) as u8;
    let Some(pixels) =
        crate::dw_text::render_runs(w, h, font_family, font_px, (r, g, b), false, &runs)
    else {
        return false;
    };
    for i in 0..(w * h) as usize {
        let p = &pixels[i * 4..i * 4 + 4];
        if p[3] != 0 {
            blend_premul_over(buf, i * 4, p[0], p[1], p[2], p[3]);
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn draw_text_directwrite(
    buf: &mut [u8],
    w: i32,
    h: i32,
    chips: &[Chip],
    font_px: i32,
    font_family: &str,
    fg: COLORREF,
    dim_fg: COLORREF,
    values_only: bool,
) -> bool {
    let regular: Vec<&Chip> = chips.iter().filter(|chip| !chip.stale).collect();
    let stale: Vec<&Chip> = chips.iter().filter(|chip| chip.stale).collect();
    if !regular.is_empty()
        && !draw_text_directwrite_group(buf, w, h, &regular, font_px, font_family, fg, values_only)
    {
        return false;
    }
    if !stale.is_empty()
        && !draw_text_directwrite_group(
            buf,
            w,
            h,
            &stale,
            font_px,
            font_family,
            dim_fg,
            values_only,
        )
    {
        return false;
    }
    true
}

/// Render both opaque and transparent modes with per-pixel alpha via UpdateLayeredWindow.
/// Transparent pixels get alpha=1 (imperceptible) so the whole strip remains hit-testable.
fn render_layered_strip(hwnd: HWND, ctx: &Arc<Ctx>) {
    let (w, h, font_px, font_family, font_render, fg, dim_fg, bg, chips, style, transparent) = {
        let ui = ctx.ui.lock().unwrap();
        (
            ui.width,
            ui.height,
            ui.font_px,
            ui.config.font_family.clone(),
            ui.config.font_render.clone(),
            ui.fg,
            ui.dim_fg,
            ui.bg,
            ui.chips.clone(),
            ui.config.style.clone(),
            ui.transparent,
        )
    };
    if w <= 0 || h <= 0 {
        return;
    }
    // Use the strip's target taskbar DPI, not GetDpiForWindow(hwnd): on the
    // very first paint the hidden strip window is still at (0,0) on the
    // primary monitor and would otherwise render with the primary DPI.
    let target_taskbar = strip_taskbar(hwnd);
    let strip_dpi = if !target_taskbar.is_null() {
        let d = unsafe { GetDpiForWindow(target_taskbar) } as i32;
        if d > 0 { d } else { screen_dpi(hwnd) }
    } else {
        screen_dpi(hwnd)
    };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    if transparent {
        for i in 0..(w * h) as usize {
            buf[i * 4 + 3] = 1;
        }
    } else {
        fill_buffer_rect(&mut buf, w, h, (0, 0, w, h), bg);
    }
    // Transparent plain-text GDI uses the TrafficMonitor color-key-style
    // ClearType path below; icon matte layers must be prepared inside
    // its DIB rather than as alpha overlays here.
    let has_stacked = chips.iter().any(|chip| chip.stacked);
    let colorkey_text = transparent && style == "text" && font_render != "dwrite" && !has_stacked;
    if !colorkey_text && (style == "icon" || style == "compact" || has_stacked) {
        let icon_px = (font_px + 4).clamp(14, 20);
        // Built-in glyphs have a slightly high optical center against the
        // text line (most visible with lowercase Latin names); nudge only
        // the built-in pack-independent icons, leaving user/pack images as-is.
        let builtin_optical_dy = dpi_scale(1, strip_dpi);
        for chip in &chips {
            let icon_fg = if chip.stale { dim_fg } else { fg };
            let Some(img) = load_icon_rgba(&chip.icon, icon_px as u32, icon_fg) else {
                continue;
            };
            let iy = if chip.stacked {
                chip.y + 1
            } else {
                chip.y
                    + (chip.h - icon_px) / 2
                    + if matches!(&chip.icon, IconSource::Builtin(_)) {
                        builtin_optical_dy
                    } else {
                        0
                    }
            };
            for yy in 0..icon_px {
                for xx in 0..icon_px {
                    let px = img.get_pixel(xx as u32, yy as u32);
                    let x = chip.icon_x + xx;
                    let y = iy + yy;
                    if x >= 0 && x < w && y >= 0 && y < h {
                        blend_pixel_over(
                            &mut buf,
                            ((y * w + x) * 4) as usize,
                            px[0],
                            px[1],
                            px[2],
                            px[3] as u32,
                        );
                    }
                }
            }
        }
    }
    let values_only = style == "compact" || has_stacked;
    {
        let dwrite_ok = font_render == "dwrite"
            && draw_text_directwrite(
                &mut buf,
                w,
                h,
                &chips,
                font_px,
                &font_family,
                fg,
                dim_fg,
                values_only,
            );
        if !dwrite_ok {
            let colorkey_ok = colorkey_text
                && draw_text_colorkey(
                    &mut buf,
                    w,
                    h,
                    &chips,
                    font_px,
                    &font_family,
                    fg,
                    dim_fg,
                    bg,
                    strip_dpi,
                );
            if !colorkey_ok {
                draw_text_mask(
                    &mut buf,
                    w,
                    h,
                    &chips,
                    font_px,
                    &font_family,
                    fg,
                    dim_fg,
                    values_only,
                );
            }
        }
    }
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let mem = CreateCompatibleDC(std::ptr::null_mut());
        let bmp = CreateDIBSection(
            mem,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if mem.is_null() || bmp.is_null() || bits.is_null() {
            let err = windows_sys::Win32::Foundation::GetLastError();
            if !bmp.is_null() {
                DeleteObject(bmp as _);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            note_render_failure(ctx, "CreateDIBSection", err);
            return;
        }
        std::ptr::copy_nonoverlapping(buf.as_ptr(), bits as *mut u8, buf.len());
        let old = SelectObject(mem, bmp as _);
        let screen = GetDC(std::ptr::null_mut());
        let size = SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let injected = take_forced_render_failure();
        let ok = if injected {
            0
        } else {
            UpdateLayeredWindow(
                hwnd,
                screen,
                std::ptr::null(),
                &size,
                mem,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            )
        };
        let err = if ok == 0 {
            if injected {
                5 // ERROR_ACCESS_DENIED, synthetic test-injection error
            } else {
                windows_sys::Win32::Foundation::GetLastError()
            }
        } else {
            0
        };
        enforce_arrow_if_over(hwnd);
        ReleaseDC(std::ptr::null_mut(), screen);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        if ok != 0 {
            note_render_success(ctx, w, h);
        } else {
            note_render_failure(ctx, "UpdateLayeredWindow", err);
        }
    }
}

fn paint_strip(hwnd: HWND, ctx: &Arc<Ctx>) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let _ = BeginPaint(hwnd, &mut ps);
        EndPaint(hwnd, &ps);
    }
    render_layered_strip(hwnd, ctx);
}
struct LeftLimitCtx {
    taskbar: HWND,
    own: HWND,
    tip: HWND,
    pid: u32,
    taskbar_pid: u32,
    top: i32,
    bottom: i32,
    left: i32,
}

unsafe extern "system" fn enum_left_limit(hwnd: HWND, lparam: LPARAM) -> i32 {
    let ctx = unsafe { &mut *(lparam as *mut LeftLimitCtx) };
    if hwnd == ctx.taskbar
        || hwnd == ctx.own
        || hwnd == ctx.tip
        || unsafe { IsWindowVisible(hwnd) } == 0
    {
        return 1;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    // Never let any window of CrossHid itself (including the native tooltip
    // popup, which can be recreated/replaced by comctl32) become a left-limit
    // anchor and push our strip left.
    if pid == ctx.pid {
        return 1;
    }
    // Ignore Explorer's own taskbar children (Start/search/pinned buttons,
    // XAML host, tray, etc.). After a taskbar rebuild some of them are thin
    // enough to pass the geometry filter; treating MSTaskSwWClass as a
    // TrafficMonitor-style widget pushed our strip to the far left and into
    // compact fallback (especially visible after switching to dark theme).
    if pid == ctx.taskbar_pid {
        return 1;
    }
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return 1;
    }
    let h = r.bottom - r.top;
    // Only thin, currently visible windows sitting inside the taskbar band:
    // this catches TrafficMonitor-style widgets without touching normal app
    // windows or flyouts that extend above the taskbar.
    if r.right > r.left
        && h >= 8
        && r.top >= ctx.top
        && r.bottom <= ctx.bottom
        && h <= ctx.bottom - ctx.top - 4
        && r.left < ctx.left
    {
        ctx.left = r.left;
    }
    1
}

/// Left edge of the leftmost visible taskbar-band widget (e.g. TrafficMonitor),
/// so the CrossHid strip sits beside it instead of covering it.
fn left_limit(taskbar: HWND, own: HWND, tip: HWND, taskbar_rect: &RECT, tray_left: i32) -> i32 {
    let mut ctx = LeftLimitCtx {
        taskbar,
        own,
        tip,
        pid: std::process::id(),
        taskbar_pid: {
            let mut pid = 0u32;
            unsafe {
                GetWindowThreadProcessId(taskbar, &mut pid);
            }
            pid
        },
        top: taskbar_rect.top,
        bottom: taskbar_rect.bottom,
        left: tray_left,
    };
    unsafe {
        EnumWindows(Some(enum_left_limit), &mut ctx as *mut _ as isize);
        // TrafficMonitor and some other taskbar widgets are child windows of
        // Shell_TrayWnd; structural taskbar children span its full height and
        // are excluded by the `h <= ... - 4` filter above.
        EnumChildWindows(taskbar, Some(enum_left_limit), &mut ctx as *mut _ as isize);
    }
    ctx.left
}

struct OwnTooltipProbe {
    pid: u32,
    visible: bool,
}

unsafe extern "system" fn enum_own_tooltip(hwnd: HWND, lparam: LPARAM) -> i32 {
    let probe = unsafe { &mut *(lparam as *mut OwnTooltipProbe) };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid != probe.pid || unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut cls = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32) };
    let target = wide("tooltips_class32");
    if n > 0 && cls[..n as usize] == target[..target.len() - 1] {
        probe.visible = true;
        return 0;
    }
    1
}

fn own_tooltip_visible() -> bool {
    let mut probe = OwnTooltipProbe {
        pid: std::process::id(),
        visible: false,
    };
    unsafe {
        EnumWindows(
            Some(enum_own_tooltip),
            &mut probe as *mut OwnTooltipProbe as isize,
        );
    }
    probe.visible
}

fn refresh(ctx: &Arc<Ctx>) {
    let base = load_config();
    let effective = effective_config_for_monitor(&base, &ctx.monitor_id);
    let snapshot = collect_devices(&ctx.state, &effective);
    refresh_with_snapshot(ctx, base, snapshot);
}

fn sort_and_limit(chips: &mut Vec<Chip>, cfg: &TaskbarConfig) {
    match cfg.sort.as_str() {
        "lowest" => chips.sort_by_key(|c| c.pct),
        "highest" => chips.sort_by_key(|c| std::cmp::Reverse(c.pct)),
        _ => {}
    }
    chips.truncate(cfg.max_devices);
}

/// Merge fresh readings with last-known values for devices that went quiet.
/// A quiet device is kept for `stale_grace_secs` (default 300 s); its chip is
/// flagged stale and gets the age of the last real reading. Age is monotonic
/// per cache entry and a fresh reading refreshes `seen_ms` immediately.
fn merge_last_known(
    mut fresh: Vec<Chip>,
    last: &mut BTreeMap<String, LastKnown>,
    cfg: &TaskbarConfig,
    now: u64,
    connected: &BTreeSet<String>,
) -> Vec<Chip> {
    let grace_ms = cfg.stale_grace_secs as u64 * 1000;
    if cfg.stale_grace_secs == 0 {
        last.clear();
        return fresh;
    }
    let fresh_ids: BTreeSet<String> = fresh.iter().map(|c| c.pack.clone()).collect();
    for chip in &fresh {
        // Never retain the stale flag/age from a cached source.
        let mut base = chip.clone();
        base.stale = false;
        base.age_secs = 0;
        last.insert(
            chip.pack.clone(),
            LastKnown {
                chip: base,
                seen_ms: now,
            },
        );
    }
    last.retain(|pack, known| {
        fresh_ids.contains(pack)
            || ((connected.contains(pack) || cfg.keep_disconnected)
                && now.saturating_sub(known.seen_ms) <= grace_ms)
    });
    let mut out: Vec<Chip> = std::mem::take(&mut fresh);
    for (pack, known) in last.iter() {
        if fresh_ids.contains(pack) {
            continue;
        }
        let age_ms = now.saturating_sub(known.seen_ms);
        let mut chip = known.chip.clone();
        chip.stale = true;
        chip.age_secs = age_ms / 1000;
        chip.low = false;
        chip.charging = false;
        out.push(chip);
    }
    sort_and_limit(&mut out, cfg);
    out
}

/// Hysteresis for low-battery alerts. Only fresh 0..=100 readings are eligible;
/// stale values are ignored but their state is kept. A first alert fires once
/// when the level reaches the threshold, then optional 10%/5% reminders follow.
/// It re-arms only after the level climbs more than 10 points above the
/// threshold (or when charging starts; the caller can reset via `rearm`).
fn evaluate_battery_alerts(
    devices: &[Chip],
    cfg: &TaskbarConfig,
    states: &mut BTreeMap<String, BatteryAlertState>,
    charging: &BTreeSet<String>,
) -> Vec<BatteryAlertEvent> {
    if !cfg.low_battery_alert {
        states.clear();
        return Vec::new();
    }
    let mut events = Vec::new();
    for chip in devices {
        if chip.stale || !(0..=100).contains(&chip.pct) {
            continue;
        }
        let ov = cfg.device_overrides.get(&chip.pack);
        if ov.is_some_and(|o| o.alerts_disabled) {
            continue;
        }
        let threshold = ov
            .and_then(|o| o.alert_threshold)
            .unwrap_or(cfg.low_battery_threshold) as i64;
        let state = states.entry(chip.pack.clone()).or_default();
        let is_charging = charging.contains(&chip.pack);
        if is_charging {
            if cfg.full_charge_alert && chip.pct < 100 {
                state.saw_charging_below_full = true;
            }
            if cfg.full_charge_alert
                && chip.pct >= 100
                && state.saw_charging_below_full
                && !state.full_notified
            {
                state.full_notified = true;
                state.saw_charging_below_full = false;
                events.push(BatteryAlertEvent {
                    pack: chip.pack.clone(),
                    name: chip.name.clone(),
                    kind: "full",
                    pct: chip.pct,
                });
            }
        } else {
            // Unplugging starts a new charge cycle. A device first seen already
            // at 100% charging has saw_charging_below_full=false -> no event.
            state.saw_charging_below_full = false;
            state.full_notified = false;
        }
        if is_charging || chip.pct > threshold + 10 {
            state.armed = true;
            state.fired_10 = false;
            state.fired_5 = false;
        }
        if !is_charging && state.armed && chip.pct <= threshold {
            state.armed = false;
            state.fired_10 = chip.pct <= 10;
            state.fired_5 = chip.pct <= 5;
            events.push(BatteryAlertEvent {
                pack: chip.pack.clone(),
                name: chip.name.clone(),
                kind: "low",
                pct: chip.pct,
            });
        } else if !is_charging && !state.armed && cfg.low_battery_followups {
            if !state.fired_10 && chip.pct <= 10 {
                state.fired_10 = true;
                state.fired_5 = chip.pct <= 5;
                events.push(BatteryAlertEvent {
                    pack: chip.pack.clone(),
                    name: chip.name.clone(),
                    kind: "10%",
                    pct: chip.pct,
                });
            } else if !state.fired_5 && chip.pct <= 5 {
                state.fired_5 = true;
                events.push(BatteryAlertEvent {
                    pack: chip.pack.clone(),
                    name: chip.name.clone(),
                    kind: "5%",
                    pct: chip.pct,
                });
            }
        }
    }
    events
}

fn notification_state_is_quiet(state: i32) -> bool {
    matches!(
        state,
        QUNS_NOT_PRESENT
            | QUNS_BUSY
            | QUNS_RUNNING_D3D_FULL_SCREEN
            | QUNS_PRESENTATION_MODE
            | QUNS_QUIET_TIME
    )
}

fn fullscreen_quiet_now() -> bool {
    unsafe {
        let mut state = 0;
        if SHQueryUserNotificationState(&mut state) >= 0 {
            notification_state_is_quiet(state)
        } else {
            false
        }
    }
}

fn notification_state_hides_strip(state: i32) -> bool {
    matches!(
        state,
        QUNS_NOT_PRESENT | QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
    )
}

struct FullscreenCoverCtx {
    taskbar: HWND,
    own: HWND,
    monitor: RECT,
    found: bool,
}

fn rect_covers_monitor(rect: &RECT, monitor: &RECT) -> bool {
    rect.left <= monitor.left
        && rect.top <= monitor.top
        && rect.right >= monitor.right
        && rect.bottom >= monitor.bottom
}

/// True when `hwnd` is a visible non-shell top-level window owned by another
/// process whose rect covers the whole monitor. This handles borderless /
/// windowed-fullscreen games where SHQueryUserNotificationState may not report
/// a busy/fullscreen state even though the foreground app fills the monitor.
unsafe fn window_covers_monitor(hwnd: HWND, taskbar: HWND, own: HWND, monitor: &RECT) -> bool {
    unsafe {
        if hwnd.is_null() || hwnd == taskbar || hwnd == own || IsWindowVisible(hwnd) == 0 {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == std::process::id() {
            return false;
        }
        let mut class_name = [0u16; 64];
        let n = GetClassNameW(hwnd, class_name.as_mut_ptr(), class_name.len() as i32);
        if n > 0 {
            let class = String::from_utf16_lossy(&class_name[..n as usize]);
            if matches!(
                class.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect) != 0 && rect_covers_monitor(&rect, monitor)
    }
}

unsafe extern "system" fn enum_fullscreen_cover(hwnd: HWND, lparam: LPARAM) -> i32 {
    let ctx = unsafe { &mut *(lparam as *mut FullscreenCoverCtx) };
    if ctx.found {
        return 1;
    }
    if unsafe { window_covers_monitor(hwnd, ctx.taskbar, ctx.own, &ctx.monitor) } {
        ctx.found = true;
        return 0;
    }
    1
}

fn monitor_rect_for_window(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        Some(info.rcMonitor)
    }
}

/// Hide only when a visible fullscreen window actually covers the monitor
/// whose taskbar owns this strip. SHQueryUserNotificationState alone is too
/// broad: a fullscreen browser/game on another monitor keeps QUNS_BUSY while
/// the primary desktop/taskbar is fully usable.
fn fullscreen_hides_strip_now(own: HWND, taskbar: HWND) -> bool {
    unsafe {
        if taskbar.is_null() {
            return false;
        }
        let Some(monitor) = monitor_rect_for_window(taskbar) else {
            return false;
        };
        // A foreground window filling this taskbar's monitor is a fullscreen
        // app regardless of whether Windows reports QUNS_BUSY/D3D_FULL_SCREEN
        // (borderless fullscreen games often only report ACCEPTS_NOTIFICATIONS).
        let foreground = GetForegroundWindow();
        let foreground_root = if foreground.is_null() {
            foreground
        } else {
            GetAncestor(foreground, GA_ROOT)
        };
        if window_covers_monitor(foreground_root, taskbar, own, &monitor) {
            return true;
        }
        let mut state = 0;
        if SHQueryUserNotificationState(&mut state) < 0 || !notification_state_hides_strip(state) {
            return false;
        }
        let mut ctx = FullscreenCoverCtx {
            taskbar,
            own,
            monitor,
            found: false,
        };
        EnumWindows(Some(enum_fullscreen_cover), &mut ctx as *mut _ as isize);
        ctx.found
    }
}

/// Keep alert events pending while Windows is in a full-screen / quiet state;
/// once quiet ends, return the pending events plus any new ones exactly once.
fn emit_or_defer_alerts(
    pending: &mut Vec<BatteryAlertEvent>,
    events: Vec<BatteryAlertEvent>,
    quiet: bool,
) -> Vec<BatteryAlertEvent> {
    if quiet {
        for event in events {
            if !pending.contains(&event) {
                pending.push(event);
            }
        }
        Vec::new()
    } else {
        let mut out = std::mem::take(pending);
        for event in events {
            if !out.contains(&event) {
                out.push(event);
            }
        }
        out
    }
}

static NOTIFY_ICON_ADDED: AtomicBool = AtomicBool::new(false);
const NOTIFY_ICON_UID: u32 = 0x4358;

fn copy_wide(dst: &mut [u16], text: &str) {
    dst.fill(0);
    for (to, ch) in dst.iter_mut().zip(text.encode_utf16()) {
        *to = ch;
    }
}

fn toast_alert_text(event: &BatteryAlertEvent) -> (String, String, bool) {
    if event.kind == "full" {
        (
            "CrossHid · 已充满".into(),
            format!("{} 已充满（{}%）", event.name, event.pct),
            false,
        )
    } else if event.kind == "low" {
        (
            "CrossHid · 低电量".into(),
            format!("{} 电量 {}%（已达到告警阈值）", event.name, event.pct),
            true,
        )
    } else {
        (
            "CrossHid · 低电量".into(),
            format!("{} 电量 {}%（{}）", event.name, event.pct, event.kind),
            true,
        )
    }
}

/// Show a Windows notification-area balloon. The first call registers a
/// dedicated hidden tray icon for the strip window; later calls reuse it.
/// Returns false when Shell_NotifyIconW rejects the request.
fn show_taskbar_toast(hwnd: HWND, title: &str, body: &str, warning: bool) -> bool {
    if hwnd.is_null() {
        return false;
    }
    unsafe {
        if !NOTIFY_ICON_ADDED.load(Ordering::SeqCst) {
            let mut add: NOTIFYICONDATAW = std::mem::zeroed();
            add.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            add.hWnd = hwnd;
            add.uID = NOTIFY_ICON_UID;
            add.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            add.uCallbackMessage = 0x8000 + NOTIFY_ICON_UID;
            add.hIcon = LoadIconW(std::ptr::null_mut(), IDI_INFORMATION);
            copy_wide(&mut add.szTip, "CrossHid 电量提醒");
            let mut ok = Shell_NotifyIconW(NIM_ADD, &add) != 0;
            if !ok {
                let mut modify = add;
                modify.uFlags = NIF_ICON | NIF_TIP;
                ok = Shell_NotifyIconW(NIM_MODIFY, &modify) != 0;
            }
            if !ok {
                return false;
            }
            NOTIFY_ICON_ADDED.store(true, Ordering::SeqCst);
        }
        let mut info: NOTIFYICONDATAW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        info.hWnd = hwnd;
        info.uID = NOTIFY_ICON_UID;
        info.uFlags = NIF_INFO;
        copy_wide(&mut info.szInfo, body);
        copy_wide(&mut info.szInfoTitle, title);
        info.dwInfoFlags = if warning {
            NIIF_WARNING | NIIF_NOSOUND
        } else {
            NIIF_INFO | NIIF_NOSOUND
        };
        info.Anonymous.uTimeout = 5000;
        Shell_NotifyIconW(NIM_MODIFY, &info) != 0
    }
}

fn remove_taskbar_toast(hwnd: HWND) {
    if !NOTIFY_ICON_ADDED.swap(false, Ordering::SeqCst) || hwnd.is_null() {
        return;
    }
    unsafe {
        let mut delete: NOTIFYICONDATAW = std::mem::zeroed();
        delete.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        delete.hWnd = hwnd;
        delete.uID = NOTIFY_ICON_UID;
        Shell_NotifyIconW(NIM_DELETE, &delete);
    }
}

#[cfg(test)]
fn refresh_with_devices(ctx: &Arc<Ctx>, cfg: TaskbarConfig, devices: Vec<Chip>) {
    // Test/back-compat helper: every device passed here is treated as still
    // connected. Production uses collect_devices + refresh_with_snapshot.
    let connected = devices.iter().map(|c| c.pack.clone()).collect();
    refresh_with_snapshot(
        ctx,
        cfg,
        DeviceSnapshot {
            fresh: devices,
            connected,
        },
    );
}

/// Generic visual occupancy scan for any taskbar (primary or secondary,
/// horizontal or vertical). Captures the taskbar's center band, treats
/// high-contrast column/row groups as content (icons, text, clock, widgets),
/// filters tiny noise, ignores CrossHid's own strip, and returns the free
/// spans along the taskbar's long axis in absolute screen coordinates.
/// Returns None on capture failure so callers can fall back to HWND-based
/// geometry; no process names, clock text or language are hardcoded here.
fn detect_taskbar_free_spans(
    taskbar: HWND,
    taskbar_rect: &RECT,
    own_rect: &RECT,
    vertical: bool,
) -> Option<Vec<(i32, i32)>> {
    unsafe {
        let w = taskbar_rect.right - taskbar_rect.left;
        let h = taskbar_rect.bottom - taskbar_rect.top;
        if w <= 0 || h <= 0 {
            return None;
        }
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return None;
        }
        let mem = CreateCompatibleDC(screen);
        if mem.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen);
            return None;
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(
            mem,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if bmp.is_null() || bits.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp as _);
            }
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            return None;
        }
        let old = SelectObject(mem, bmp as _);
        // PrintWindow renders the taskbar itself, so our own overlaid strip
        // (a separate top-level window) is not in the captured image and can
        // never hide taskbar content behind it. Fall back to screen BitBlt
        // (with own-rect exclusion) if PrintWindow is unsupported/fails.
        let print_ok = !taskbar.is_null() && PrintWindow(taskbar, mem, PW_RENDERFULLCONTENT) != 0;
        let copied = print_ok
            || BitBlt(
                mem,
                0,
                0,
                w,
                h,
                screen,
                taskbar_rect.left,
                taskbar_rect.top,
                SRCCOPY,
            ) != 0;
        let exclude_own = !print_ok;
        let mut spans: Vec<(i32, i32)> = Vec::new();
        let mut captured = false;
        if copied {
            let data = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            let long_len = if vertical { h } else { w };
            let axis_start = if vertical {
                taskbar_rect.top
            } else {
                taskbar_rect.left
            };
            let own_overlaps = own_rect.right > taskbar_rect.left
                && own_rect.left < taskbar_rect.right
                && own_rect.bottom > taskbar_rect.top
                && own_rect.top < taskbar_rect.bottom;
            let mut occupied = vec![false; long_len as usize];
            let short0 = if vertical {
                (w / 4).max(3)
            } else {
                (h / 4).max(3)
            };
            let short1 = if vertical {
                (w * 3 / 4).min(w - 3)
            } else {
                (h * 3 / 4).min(h - 3)
            };
            for pos in 0..long_len {
                let global = axis_start + pos;
                let is_own = exclude_own
                    && own_overlaps
                    && if vertical {
                        global >= own_rect.top && global < own_rect.bottom
                    } else {
                        global >= own_rect.left && global < own_rect.right
                    };
                if is_own {
                    continue;
                }
                let mut min_lum = 255u32;
                let mut max_lum = 0u32;
                for s in short0..short1 {
                    let (x, y) = if vertical { (s, pos) } else { (pos, s) };
                    let off = ((y * w + x) * 4) as usize;
                    let b = data[off] as u32;
                    let g = data[off + 1] as u32;
                    let r = data[off + 2] as u32;
                    let lum = (r * 299 + g * 587 + b * 114) / 1000;
                    min_lum = min_lum.min(lum);
                    max_lum = max_lum.max(lum);
                }
                occupied[pos as usize] = max_lum.saturating_sub(min_lum) >= 45;
            }
            let mut cursor = 0i32;
            let mut x = 0usize;
            let mut had_cluster = false;
            while x < occupied.len() {
                if !occupied[x] {
                    x += 1;
                    continue;
                }
                let start = x;
                let mut last = x;
                let mut count = 0usize;
                while x < occupied.len() {
                    if occupied[x] {
                        count += 1;
                        last = x;
                        x += 1;
                    } else if x - last <= 6 {
                        x += 1;
                    } else {
                        break;
                    }
                }
                if count >= 4 && last - start >= 6 {
                    had_cluster = true;
                    if start as i32 > cursor {
                        spans.push((axis_start + cursor, axis_start + start as i32));
                    }
                    cursor = (last + 1) as i32;
                }
            }
            // If PrintWindow succeeded but produced no recognizable taskbar
            // content, treat it as a capture failure rather than "all blank":
            // during taskbar layout/rotation transitions PrintWindow can
            // briefly return an empty surface, which would otherwise place the
            // strip at the taskbar end (and overlap the clock on secondary bars).
            if print_ok && !had_cluster {
                captured = false;
            } else {
                if cursor < long_len {
                    spans.push((axis_start + cursor, axis_start + long_len));
                }
                if spans.is_empty() {
                    spans.push((axis_start, axis_start + long_len));
                }
                captured = true;
            }
        }
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        if captured { Some(spans) } else { None }
    }
}

/// Pick a position inside the free spans for the configured anchor.
/// `prefer_end_for_tray` is true when the tray/clock is at the high-coordinate
/// end (right for horizontal taskbars, bottom for vertical), false when it is
/// at the low-coordinate end (top for vertical).
fn choose_free_span_position(
    spans: &[(i32, i32)],
    width_or_height: i32,
    anchor: &str,
    gap: i32,
    offset: i32,
    prefer_end_for_tray: bool,
) -> Option<i32> {
    let fits = |pos: i32, span: (i32, i32)| pos >= span.0 && pos + width_or_height <= span.1;
    match anchor {
        "taskbar-left" => spans.iter().find_map(|&span| {
            let pos = span.0 + gap + offset;
            fits(pos, span).then_some(pos)
        }),
        "taskbar-right" => spans.iter().rev().find_map(|&span| {
            let pos = span.1 - width_or_height - gap - offset;
            fits(pos, span).then_some(pos)
        }),
        _ if prefer_end_for_tray => spans.iter().rev().find_map(|&span| {
            let pos = span.1 - width_or_height - gap - offset;
            fits(pos, span).then_some(pos)
        }),
        _ => spans.iter().find_map(|&span| {
            let pos = span.0 + gap + offset;
            fits(pos, span).then_some(pos)
        }),
    }
}

fn refresh_with_snapshot(ctx: &Arc<Ctx>, cfg: TaskbarConfig, snapshot: DeviceSnapshot) {
    let mut ui = ctx.ui.lock().unwrap();
    let base_cfg = cfg;
    let monitor_selected = monitor_selected_in(&base_cfg, &ctx.monitor_id);
    let cfg = effective_config_for_monitor(&base_cfg, &ctx.monitor_id);
    let selected_taskbar = if cfg.enabled {
        taskbar_for_monitor_exact(&ctx.monitor_id)
    } else {
        std::ptr::null_mut()
    };
    update_strip_taskbar(ui.hwnd, selected_taskbar);
    let (fresh_now, stale_now): (Vec<Chip>, Vec<Chip>) =
        snapshot.fresh.into_iter().partition(|c| !c.stale);
    let mut devices = fresh_now;
    ui.config = cfg.clone();
    if cfg.enabled {
        let now = now_ms();
        for chip in &stale_now {
            ui.last_known.remove(&chip.pack);
        }
        devices = merge_last_known(devices, &mut ui.last_known, &cfg, now, &snapshot.connected);
        devices.extend(stale_now);
        apply_test_battery_override(&mut devices);
        sort_and_limit(&mut devices, &cfg);
        devices.retain(|c| !cfg.device_overrides.get(&c.pack).is_some_and(|o| o.hidden));
        ui.last_known
            .retain(|pack, _| !cfg.device_overrides.get(pack).is_some_and(|o| o.hidden));
        for chip in &mut devices {
            let ov = cfg.device_overrides.get(&chip.pack);
            let threshold = ov
                .and_then(|o| o.alert_threshold)
                .unwrap_or(cfg.low_battery_threshold) as i64;
            chip.low = cfg.low_battery_alert
                && !ov.is_some_and(|o| o.alerts_disabled)
                && !chip.stale
                && !chip.charging
                && (0..=100).contains(&chip.pct)
                && chip.pct <= threshold;
        }
        let charging: BTreeSet<String> = devices
            .iter()
            .filter(|c| !c.stale && c.charging)
            .map(|c| c.pack.clone())
            .collect();
        if ctx.is_leader {
            let events = evaluate_battery_alerts(&devices, &cfg, &mut ui.alert_states, &charging);
            let quiet = cfg.quiet_fullscreen && fullscreen_quiet_now();
            let events = emit_or_defer_alerts(&mut ui.pending_alerts, events, quiet);
            for event in &events {
                log_line(
                    "WARN",
                    &format!(
                        "battery alert: {} {} {}%",
                        event.kind, event.name, event.pct
                    ),
                );
            }
            if !events.is_empty() && cfg.low_battery_sound {
                unsafe {
                    MessageBeep(0x30); // MB_ICONWARNING
                }
            }
            if cfg.toast_notifications && !events.is_empty() {
                let hwnd = ui.hwnd;
                for event in &events {
                    let (title, body, warning) = toast_alert_text(event);
                    if !show_taskbar_toast(hwnd, &title, &body, warning) {
                        log_line(
                            "WARN",
                            &format!(
                                "toast notification failed: kind={} pack={}",
                                event.kind, event.pack
                            ),
                        );
                    } else {
                        log_line(
                            "INFO",
                            &format!(
                                "toast notification shown: kind={} pack={}",
                                event.kind, event.pack
                            ),
                        );
                    }
                }
            }
        }
        if cfg.history_enabled {
            if !ui.history_loaded {
                ui.history = crate::battery_history::load();
                ui.history_loaded = true;
            }
            if ctx.is_leader {
                let unix = now_ms() / 1000;
                let mut changed = false;
                for chip in &devices {
                    if !chip.stale
                        && (0..=100).contains(&chip.pct)
                        && crate::battery_history::record_sample(
                            &mut ui.history,
                            &chip.pack,
                            unix,
                            chip.pct,
                            chip.charging,
                        )
                    {
                        changed = true;
                    }
                }
                if changed && let Err(e) = crate::battery_history::save(&ui.history) {
                    log_line("WARN", &format!("battery history save failed: {e}"));
                }
            }
        }
    } else {
        ui.last_known.clear();
        ui.alert_states.clear();
    }
    if cfg.enabled && !monitor_selected {
        ui.chips.clear();
        clear_native_tooltips(&mut ui);
        ui.shown = false;
        unsafe {
            ShowWindow(ui.hwnd, SW_HIDE);
        }
        set_diag_state(
            &mut ui,
            "INFO",
            "hidden:monitor-unselected",
            "strip hidden: this monitor is not selected for display",
        );
        return;
    }
    if cfg.enabled && selected_taskbar.is_null() {
        ui.chips.clear();
        clear_native_tooltips(&mut ui);
        ui.shown = false;
        unsafe {
            ShowWindow(ui.hwnd, SW_HIDE);
        }
        set_diag_state(
            &mut ui,
            "WARN",
            "hidden:no-taskbar",
            "strip hidden: taskbar for the assigned monitor is not available",
        );
        return;
    }
    if cfg.enabled
        && cfg.hide_in_fullscreen
        && fullscreen_hides_strip_now(ui.hwnd, selected_taskbar)
    {
        clear_native_tooltips(&mut ui);
        ui.shown = false;
        unsafe {
            ShowWindow(ui.hwnd, SW_HIDE);
        }
        set_diag_state(
            &mut ui,
            "INFO",
            "hidden:fullscreen",
            "strip hidden: fullscreen window covers this taskbar monitor",
        );
        return;
    }
    if !strip_visible(cfg.enabled, devices.len()) {
        ui.chips.clear();
        clear_native_tooltips(&mut ui);
        ui.shown = false;
        unsafe {
            ShowWindow(ui.hwnd, SW_HIDE);
        }
        if !cfg.enabled {
            set_diag_state(
                &mut ui,
                "INFO",
                "hidden:disabled",
                "strip hidden: enabled=false",
            );
        } else {
            set_diag_state(
                &mut ui,
                "INFO",
                "hidden:no-battery",
                "strip hidden: no device with a readable battery percentage",
            );
        }
        return;
    }
    unsafe {
        let taskbar = if selected_taskbar.is_null() {
            FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null())
        } else {
            selected_taskbar
        };
        if taskbar.is_null() {
            clear_native_tooltips(&mut ui);
            ui.shown = false;
            ShowWindow(ui.hwnd, SW_HIDE);
            let err = windows_sys::Win32::Foundation::GetLastError();
            set_diag_state(
                &mut ui,
                "WARN",
                "hidden:taskbar-missing",
                &format!("strip hidden: Shell_TrayWnd not found (GetLastError={err})"),
            );
            return;
        }
        let mut tr = RECT::default();
        GetWindowRect(taskbar, &mut tr);
        let task_w = (tr.right - tr.left).max(1);
        let task_h = (tr.bottom - tr.top).max(1);
        let vertical = task_w < task_h;
        // Resolve DPI from the target taskbar/monitor, not from ui.hwnd:
        // a newly created secondary strip still sits at (0,0) on the primary
        // monitor until its first layout/move, so using the window DPI would
        // produce one undersized first frame before the next 1s refresh.
        let dpi = {
            let d = GetDpiForWindow(taskbar) as i32;
            if d > 0 { d } else { screen_dpi(ui.hwnd) }
        };
        let transparent = cfg.background == "none";
        let own_hwnd = ui.hwnd;
        let tip_hwnd = ui.tip_hwnd;
        let tray = FindWindowExW(
            taskbar,
            std::ptr::null_mut(),
            wide("TrayNotifyWnd").as_ptr(),
            std::ptr::null(),
        );
        let mut tray_rect = RECT::default();
        let tray_exists = !tray.is_null() && GetWindowRect(tray, &mut tray_rect) != 0;
        let own_rect = RECT {
            left: ui.x,
            top: ui.y,
            right: ui.x + ui.width,
            bottom: ui.y + ui.height,
        };
        let free_spans = detect_taskbar_free_spans(taskbar, &tr, &own_rect, vertical);
        let h;
        let row_h;
        let rows;
        let effective_font;
        let x;
        let y;
        let width;
        let laid_out;
        let mut used_compact = cfg.style == "compact";
        if vertical {
            let (out, w, hh, font) = layout_chips_vertical(&devices, &cfg, task_w, task_h, dpi);
            if out.is_empty() {
                ui.shown = false;
                clear_native_tooltips(&mut ui);
                ShowWindow(ui.hwnd, SW_HIDE);
                let msg = format!("strip hidden: vertical taskbar too narrow (thickness={task_w})");
                set_diag_state(
                    &mut ui,
                    "WARN",
                    &format!("hidden:no-room:vertical:{task_w}"),
                    &msg,
                );
                return;
            }
            laid_out = out;
            width = w;
            h = hh;
            effective_font = font;
            row_h = laid_out.first().map(|c| c.h).unwrap_or(h);
            rows = laid_out.len();
            x = tr.left + (task_w - width) / 2;
            let gap = cfg.anchor_gap.max(0);
            let taskbar_dpi = (GetDpiForWindow(taskbar) as i32).max(96);
            let mut vertical_class = [0u16; 64];
            let vertical_class_len = GetClassNameW(
                taskbar,
                vertical_class.as_mut_ptr(),
                vertical_class.len() as i32,
            );
            let is_secondary_vertical = vertical_class_len > 0
                && String::from_utf16_lossy(&vertical_class[..vertical_class_len as usize])
                    == "Shell_SecondaryTrayWnd";
            let tray_prefers_end = if tray_exists {
                let tray_center = (tray_rect.top + tray_rect.bottom) / 2;
                let task_center = (tr.top + tr.bottom) / 2;
                tray_center > task_center
            } else {
                true
            };
            let pixel_y = free_spans.as_ref().and_then(|spans| {
                choose_free_span_position(
                    spans,
                    h,
                    &cfg.anchor,
                    gap,
                    cfg.offset_x,
                    tray_prefers_end,
                )
            });
            y = pixel_y.unwrap_or_else(|| match cfg.anchor.as_str() {
                "taskbar-left" => tr.top + gap + cfg.offset_x,
                "taskbar-right" => tr.bottom - h - gap - cfg.offset_x,
                _ => {
                    if tray_exists {
                        let tray_center = (tray_rect.top + tray_rect.bottom) / 2;
                        let task_center = (tr.top + tr.bottom) / 2;
                        if tray_center > task_center {
                            tray_rect.top - h - gap - cfg.offset_x
                        } else {
                            tray_rect.bottom + gap + cfg.offset_x
                        }
                    } else if is_secondary_vertical {
                        // Secondary vertical taskbars have no TrayNotifyWnd;
                        // reserve the bottom clock/date area (~40 DIP) instead
                        // of falling back onto the clock on the first frame.
                        tr.bottom - dpi_scale(40, taskbar_dpi) - h - gap - cfg.offset_x
                    } else {
                        tr.bottom - h - gap - cfg.offset_x
                    }
                }
            });
            // Vertical layout is already the compact stacked icon+value form.
            used_compact = false;
        } else {
            rows = devices.len().div_ceil(cfg.per_line.max(1)).max(1);
            let metrics = strip_metrics(task_h, rows, &cfg, dpi);
            h = metrics.height;
            row_h = metrics.row_h;
            effective_font = metrics.font_px;
            y = tr.top + (task_h - h) / 2;
            let taskbar_dpi = (GetDpiForWindow(taskbar) as i32).max(96);
            let mut class_buf = [0u16; 64];
            let class_len = GetClassNameW(taskbar, class_buf.as_mut_ptr(), class_buf.len() as i32);
            let is_secondary_taskbar = class_len > 0
                && String::from_utf16_lossy(&class_buf[..class_len as usize])
                    == "Shell_SecondaryTrayWnd";
            // Fallback geometry when pixel occupancy capture is unavailable:
            // secondary taskbars have no TrayNotifyWnd HWND (only the clock/date
            // region), so reserve ~72 DIP; primary keeps the legacy estimate
            // and prefers TrayNotifyWnd/left_limit below.
            let mut tray_left = if is_secondary_taskbar {
                tr.right - dpi_scale(72, taskbar_dpi)
            } else {
                tr.right - 190
            };
            if tray_exists && tray_rect.left > tr.left && tray_rect.left < tr.right {
                tray_left = tray_rect.left;
            }
            let anchor_x = |width: i32, anchor: &str, offset_x: i32| -> i32 {
                match anchor {
                    "taskbar-left" => tr.left + cfg.anchor_gap.max(0) + offset_x,
                    "taskbar-right" => tr.right - width - cfg.anchor_gap.max(0) - offset_x,
                    _ => {
                        let limit = left_limit(taskbar, own_hwnd, tip_hwnd, &tr, tray_left);
                        limit - width - cfg.anchor_gap.max(0) - offset_x
                    }
                }
            };
            let (mut out, mut w) = layout_chips(&devices, &cfg, effective_font, row_h);
            let choose_x = |width: i32, c: &TaskbarConfig| -> i32 {
                free_spans
                    .as_ref()
                    .and_then(|spans| {
                        choose_free_span_position(
                            spans,
                            width,
                            &c.anchor,
                            c.anchor_gap.max(0),
                            c.offset_x,
                            true,
                        )
                    })
                    .unwrap_or_else(|| anchor_x(width, &c.anchor, c.offset_x))
            };
            let mut computed_x = choose_x(w, &cfg);
            if !taskbar_room_ok(computed_x, w, tr.left, tr.right) && cfg.style != "compact" {
                // BatteryHub-like graceful fallback: first try the narrower
                // icon+value style before giving up and hiding the strip.
                let mut compact_cfg = cfg.clone();
                compact_cfg.style = "compact".into();
                let (compact_out, compact_width) =
                    layout_chips(&devices, &compact_cfg, effective_font, row_h);
                let compact_x = choose_x(compact_width, &compact_cfg);
                if taskbar_room_ok(compact_x, compact_width, tr.left, tr.right) {
                    out = compact_out;
                    w = compact_width;
                    computed_x = compact_x;
                    used_compact = true;
                }
            }
            laid_out = out;
            width = w;
            x = computed_x;
        }
        devices = laid_out;
        if used_compact {
            // render_layered_strip reads ui.config.style; the saved config is
            // untouched and the next refresh resets ui.config from disk.
            ui.config.style = "compact".into();
        }
        let room_ok = if vertical {
            let margin = 4;
            x >= tr.left + margin
                && x + width <= tr.right - margin
                && y >= tr.top + margin
                && y + h <= tr.bottom - margin
        } else {
            taskbar_room_ok(x, width, tr.left, tr.right)
                && y >= tr.top + 3
                && y + h <= tr.bottom - 3
        };
        if !room_ok {
            ui.shown = false;
            clear_native_tooltips(&mut ui);
            ShowWindow(ui.hwnd, SW_HIDE);
            let msg = format!(
                "strip hidden: insufficient taskbar room (needed {width}x{h}, at ({x},{y}), taskbar=[{},{})-({},{})), orientation={}",
                tr.left,
                tr.top,
                tr.right,
                tr.bottom,
                if vertical { "vertical" } else { "horizontal" }
            );
            set_diag_state(
                &mut ui,
                "WARN",
                &format!("hidden:no-room:{}:{}:{}:{}", width, x, tr.left, tr.right),
                &msg,
            );
            return;
        }
        // While our native tooltip is visible (including its close animation),
        // GetPixel at the strip location can see the tooltip's light surface or
        // shadow instead of the taskbar. That makes contrast_color pick dark
        // text for the dark taskbar and the strip briefly looks unreadable.
        // Keep the last valid taskbar-derived colors until the tooltip is gone.
        let mut sampled = if ui.shown && ui.bg != 0 && own_tooltip_visible() {
            ui.bg
        } else {
            let screen = GetDC(std::ptr::null_mut());
            // Sample the taskbar color at the strip's own location (top margin,
            // above the glyphs) instead of the far-left edge of the taskbar. The
            // wallpaper/taskbar tint varies horizontally; a far-left sample gave
            // the ClearType matte a distinctly bluer/lighter value than the
            // pixels actually behind the strip, which made our edges look
            // over-sharp with a light halo.
            let sample_points = [
                (x + 2, y + 2),
                (x + width / 2, y + 2),
                (x + width - 3, y + 2),
            ];
            let mut sum_r = 0u32;
            let mut sum_g = 0u32;
            let mut sum_b = 0u32;
            let mut valid_samples = 0u32;
            for (sx, sy) in sample_points {
                let c = GetPixel(screen, sx, sy);
                if c != u32::MAX {
                    sum_r += c & 0xff;
                    sum_g += (c >> 8) & 0xff;
                    sum_b += (c >> 16) & 0xff;
                    valid_samples += 1;
                }
            }
            let sampled = match (
                sum_r.checked_div(valid_samples),
                sum_g.checked_div(valid_samples),
                sum_b.checked_div(valid_samples),
            ) {
                (Some(r), Some(g), Some(b)) => rgb(r as u8, g as u8, b as u8),
                _ => u32::MAX,
            };
            ReleaseDC(std::ptr::null_mut(), screen);
            sampled
        };
        if sampled == u32::MAX {
            sampled = rgb(243, 243, 243);
            if !ui.diag.invalid_sample_logged {
                ui.diag.invalid_sample_logged = true;
                log_line(
                    "WARN",
                    "GetPixel for taskbar background returned CLR_INVALID; using #f3f3f3 fallback",
                );
            }
        } else {
            ui.diag.invalid_sample_logged = false;
        }
        let (bg, fg) = if transparent {
            let fg = contrast_color(sampled);
            (sampled, fg)
        } else if let Some(custom) = parse_hex_color(&cfg.background) {
            let fg = contrast_color(custom);
            (custom, fg)
        } else {
            let fg = contrast_color(sampled);
            (sampled, fg)
        };
        let moved = !ui.shown || ui.x != x || ui.y != y || ui.width != width || ui.height != h;
        ui.chips = devices;
        ui.width = width;
        ui.height = h;
        ui.font_px = effective_font;
        ui.x = x;
        ui.y = y;
        ui.bg = bg;
        ui.fg = fg;
        ui.dim_fg = if cfg.dim_sleeping {
            blend(fg, bg, 0.45)
        } else {
            fg
        };
        ui.transparent = transparent;
        sync_native_tooltips(&mut ui);
        let mut show_error = None;
        if moved {
            let ok = SetWindowPos(
                ui.hwnd,
                HWND_TOPMOST,
                x,
                y,
                width,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            if ok != 0 {
                ui.shown = true;
            } else {
                let err = windows_sys::Win32::Foundation::GetLastError();
                ui.shown = false;
                let now = now_ms();
                if now.saturating_sub(ui.diag.last_render_error_log_ms) >= ERROR_LOG_INTERVAL_MS {
                    ui.diag.last_render_error_log_ms = now;
                    show_error = Some(err);
                }
            }
        }
        if ui.shown && taskbar_occludes_strip(ui.hwnd, taskbar) {
            // Do not fight the taskbar while the user is opening its right-click
            // context menu: raising/attaching during that gesture can dismiss
            // or swallow the first menu invocation.
            let right_button_down = GetAsyncKeyState(0x02) < 0;
            if !right_button_down
                && raise_strip_above_taskbar(ui.hwnd)
                && !ui.diag.taskbar_occluded_repair_open
            {
                ui.diag.taskbar_occluded_repair_open = true;
                log_line(
                    "WARN",
                    &format!(
                        "strip was occluded by taskbar despite WS_EX_TOPMOST; raised to topmost ({width}x{h} at {x},{y})"
                    ),
                );
            }
        } else if ui.diag.taskbar_occluded_repair_open {
            ui.diag.taskbar_occluded_repair_open = false;
            log_line(
                "INFO",
                &format!("strip is no longer occluded by taskbar ({width}x{h} at {x},{y})"),
            );
        }
        let names = ui
            .chips
            .iter()
            .map(|c| {
                if c.stale {
                    format!("{}*", c.pack)
                } else {
                    c.pack.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let device_desc = ui
            .chips
            .iter()
            .map(|c| {
                if c.stale {
                    format!("{}={}% stale{}s", c.short, c.pct, c.age_secs)
                } else {
                    format!("{}={}%", c.short, c.pct)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let active_style = ui.config.style.clone();
        let state_key = format!(
            "shown:{}x{}@{}:{}:row{}:font{}:bg{}:style{}:{names}",
            width, h, x, y, row_h, effective_font, cfg.background, active_style
        );
        let state_msg = format!(
            "strip shown: {width}x{h} at ({x},{y}); rows={rows}, row_h={row_h}, font={effective_font}px, background={}, style={active_style}, devices=[{device_desc}]",
            cfg.background
        );
        set_diag_state(&mut ui, "INFO", &state_key, &state_msg);
        if let Some(err) = show_error {
            log_line(
                "ERROR",
                &format!("SetWindowPos failed (GetLastError={err})"),
            );
        }
        InvalidateRect(ui.hwnd, std::ptr::null(), 1);
        enforce_arrow_if_over(ui.hwnd);
    }
}

fn strip_visible(enabled: bool, device_count: usize) -> bool {
    enabled && device_count > 0
}

/// True when the taskbar is above our topmost strip at its centre point.
/// Some shell/desktop transitions can re-order topmost windows while our
/// WS_EX_TOPMOST style remains set; the strip window is then visible but
/// completely covered by Shell_TrayWnd.
fn taskbar_occludes_strip(hwnd: HWND, taskbar: HWND) -> bool {
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect) == 0 || rect.right <= rect.left || rect.bottom <= rect.top
        {
            return false;
        }
        let point = POINT {
            x: rect.left + (rect.right - rect.left) / 2,
            y: rect.top + (rect.bottom - rect.top) / 2,
        };
        let top = WindowFromPoint(point);
        !top.is_null() && GetAncestor(top, GA_ROOT) == taskbar
    }
}

fn raise_strip_above_taskbar(hwnd: HWND) -> bool {
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        ) != 0
    }
}

/// Temporarily make the strip an owned window of Shell_TrayWnd. Owned
/// windows are always above their owner, so activating/clicking the taskbar
/// cannot cover the strip during the few frames in which Explorer promotes
/// the taskbar. The original owner (normally none) is restored when the
/// topmost boost ends, so an Explorer restart cannot destroy the strip.
fn attach_strip_owner(hwnd: HWND, taskbar: HWND) -> bool {
    if taskbar.is_null() {
        return false;
    }
    let owners = STRIP_OWNERS.get_or_init(|| Mutex::new(BTreeMap::new()));
    let key = hwnd as isize;
    {
        let mut map = owners.lock().unwrap();
        if map.contains_key(&key) {
            return false;
        }
        // Reserve the slot, then release the map lock before calling
        // SetWindowLongPtrW: changing the owner sends synchronous window
        // messages to the strip thread, which may itself call
        // restore/attach from WM_TIMER or WM_APP. Holding STRIP_OWNERS across
        // that call deadlocks both threads and freezes the taskbar strip.
        map.insert(key, 0);
    }
    let previous = unsafe { SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, taskbar as isize) };
    let still_reserved = {
        let mut map = owners.lock().unwrap();
        match map.entry(key) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry.insert(previous);
                true
            }
            std::collections::btree_map::Entry::Vacant(_) => false,
        }
    };
    if !still_reserved {
        // restore_strip_owner raced while SetWindowLongPtrW was in flight;
        // undo our late attach without holding the lock.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, previous);
        }
        return false;
    }
    true
}

fn restore_strip_owner(hwnd: HWND) {
    let Some(owners) = STRIP_OWNERS.get() else {
        return;
    };
    let previous = owners.lock().unwrap().remove(&(hwnd as isize));
    if let Some(previous) = previous {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, previous);
        }
    }
}

fn taskbar_room_ok(x: i32, width: i32, taskbar_left: i32, taskbar_right: i32) -> bool {
    let margin = 4;
    x >= taskbar_left + margin && x + width <= taskbar_right - margin
}

fn chip_at(ui: &Ui, pt: &POINT) -> Option<usize> {
    ui.chips
        .iter()
        .position(|c| pt.x >= c.x && pt.x < c.x + c.w && pt.y >= c.y && pt.y < c.y + c.h)
}

fn age_text(secs: u64) -> String {
    if secs < 60 {
        format!("{secs} 秒前")
    } else if secs < 3600 {
        format!("{} 分钟前", secs / 60)
    } else {
        format!("{} 小时前", secs / 3600)
    }
}

/// Native tooltip line: always include the base device name and battery level,
/// then append the most relevant state/supplemental detail.
fn native_tip_text(ui: &Ui, chip: &Chip) -> String {
    let base = format!("{} · 电量 {}%", chip.name, chip.pct);
    if chip.stale {
        return format!(
            "{} · 上次读数 {} · 电量 {}%（可能休眠或暂无新读数）",
            chip.name,
            age_text(chip.age_secs),
            chip.pct
        );
    }
    if chip.charging {
        return format!("{base} · 充电中");
    }
    if (1..100).contains(&chip.pct)
        && ui.config.history_enabled
        && let Some(minutes) = crate::battery_history::estimate_remaining_minutes(
            &ui.history,
            &chip.pack,
            now_ms() / 1000,
        )
    {
        return format!(
            "{base} · 预计还可 {}",
            crate::battery_history::eta_text(minutes)
        );
    }
    base
}

fn make_tool_info(strip: HWND, tool: &mut NativeTipTool) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_SUBCLASS,
        hwnd: strip,
        uId: tool.uid,
        rect: tool.rect,
        hinst: unsafe { GetModuleHandleW(std::ptr::null()) },
        lpszText: tool.text.as_mut_ptr(),
        lParam: 0,
        lpReserved: std::ptr::null_mut(),
    }
}

/// Like TrafficMonitor, register one native tooltip tool for the whole strip
/// (not one tiny tool rect per row). A whole-strip rect lets the system place
/// the tooltip above the taskbar strip instead of inside the row band where it
/// would cover the strip itself or neighboring taskbar widgets. Only
/// every visible chip contributes a base line (plus state/ETA when available);
/// with no chips, the tool is removed entirely.
fn sync_native_tooltips(ui: &mut Ui) {
    let tip = ui.tip_hwnd;
    if tip.is_null() {
        return;
    }
    let strip = ui.hwnd;
    let lines = native_tip_lines(ui);
    let mut desired: BTreeMap<String, (RECT, String)> = BTreeMap::new();
    if !lines.is_empty() {
        desired.insert(
            "strip".to_string(),
            (
                RECT {
                    left: 0,
                    top: 0,
                    right: ui.width.max(1),
                    bottom: ui.height.max(1),
                },
                lines.join("\r\n"),
            ),
        );
    }
    let obsolete: Vec<String> = ui
        .tip_tools
        .keys()
        .filter(|k| !desired.contains_key(*k))
        .cloned()
        .collect();
    for pack in obsolete {
        if let Some(mut tool) = ui.tip_tools.remove(&pack) {
            let mut info = make_tool_info(strip, &mut tool);
            unsafe {
                SendMessageW(
                    tip,
                    TTM_DELTOOLW,
                    0,
                    &mut info as *mut TTTOOLINFOW as LPARAM,
                );
            }
        }
    }
    for (pack, (rect, text)) in desired {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        if let Some(tool) = ui.tip_tools.get_mut(&pack) {
            let rect_changed = tool.rect.left != rect.left
                || tool.rect.top != rect.top
                || tool.rect.right != rect.right
                || tool.rect.bottom != rect.bottom;
            let text_changed = tool.text != wide;
            if rect_changed {
                tool.rect = rect;
            }
            if text_changed {
                tool.text = wide;
            }
            if rect_changed || text_changed {
                let mut info = make_tool_info(strip, tool);
                unsafe {
                    if rect_changed {
                        SendMessageW(
                            tip,
                            TTM_NEWTOOLRECTW,
                            0,
                            &mut info as *mut TTTOOLINFOW as LPARAM,
                        );
                    }
                    if text_changed {
                        SendMessageW(
                            tip,
                            TTM_UPDATETIPTEXTW,
                            0,
                            &mut info as *mut TTTOOLINFOW as LPARAM,
                        );
                    }
                }
            }
        } else {
            let uid = ui.tip_next_uid;
            ui.tip_next_uid += 1;
            let mut tool = NativeTipTool {
                uid,
                rect,
                text: wide,
            };
            let mut info = make_tool_info(strip, &mut tool);
            unsafe {
                let ok = SendMessageW(
                    tip,
                    TTM_ADDTOOLW,
                    0,
                    &mut info as *mut TTTOOLINFOW as LPARAM,
                );
                if ok == 0 {
                    log_line(
                        "WARN",
                        &format!(
                            "native tooltip TTM_ADDTOOLW failed for {pack} (uid={uid}, tip={tip:?}, strip={strip:?})"
                        ),
                    );
                } else {
                    log_line(
                        "INFO",
                        &format!(
                            "native tooltip registered for {pack} (uid={uid}, rect={},{},{})",
                            rect.left, rect.top, rect.right
                        ),
                    );
                }
            }
            ui.tip_tools.insert(pack, tool);
        }
    }
}

fn native_tip_lines(ui: &Ui) -> Vec<String> {
    ui.chips
        .iter()
        .map(|chip| native_tip_text(ui, chip))
        .collect()
}

fn clear_native_tooltips(ui: &mut Ui) {
    let tip = ui.tip_hwnd;
    let strip = ui.hwnd;
    let tools: Vec<NativeTipTool> = std::mem::take(&mut ui.tip_tools).into_values().collect();
    if tip.is_null() {
        return;
    }
    for mut tool in tools {
        let mut info = make_tool_info(strip, &mut tool);
        unsafe {
            SendMessageW(
                tip,
                TTM_DELTOOLW,
                0,
                &mut info as *mut TTTOOLINFOW as LPARAM,
            );
        }
    }
    unsafe {
        SendMessageW(tip, TTM_POP, 0, 0);
    }
}

/// Keep the arrow cursor while the pointer is over the layered strip. Some
/// compositor updates reset it to the previous window's AppStarting cursor.
fn enforce_arrow_if_over(hwnd: HWND) {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt) == 0 {
            return;
        }
        windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc) == 0 {
            return;
        }
        if pt.x >= 0 && pt.y >= 0 && pt.x < rc.right && pt.y < rc.bottom {
            SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW));
        }
    }
}

/// Same-thread repaint watchdog. Normally every WM_TIMER tick already paints
/// directly; if no successful layered render has happened for 3 seconds while
/// the strip should be visible, force a hide/show/resize and repaint once,
/// rate-limited to one recovery per 5 seconds. Every decision is logged.
fn watchdog_due(now: u64, last_render_ok_ms: u64, last_watchdog_ms: u64, visible: bool) -> bool {
    let stale =
        last_render_ok_ms == 0 || now.saturating_sub(last_render_ok_ms) >= WATCHDOG_STALE_MS;
    let cooled = now.saturating_sub(last_watchdog_ms) >= WATCHDOG_COOLDOWN_MS;
    visible && stale && cooled
}

fn watchdog_tick(hwnd: HWND, ctx: &Arc<Ctx>) {
    let now = now_ms();
    let (last_ok, recoveries, bounds) = {
        let mut ui = ctx.ui.lock().unwrap();
        let visible = ui.shown && !ui.chips.is_empty();
        let last_ok = ui.diag.last_render_ok_ms;
        if !watchdog_due(now, last_ok, ui.diag.last_watchdog_ms, visible) {
            return;
        }
        ui.diag.last_watchdog_ms = now;
        ui.diag.watchdog_recoveries = ui.diag.watchdog_recoveries.saturating_add(1);
        let bounds = (ui.x, ui.y, ui.width, ui.height);
        // Let the next refresh go through SetWindowPos(SWP_SHOWWINDOW) again.
        ui.shown = false;
        (last_ok, ui.diag.watchdog_recoveries, bounds)
    };
    let (x, y, width, height) = bounds;
    let stale_for = if last_ok == 0 {
        "never".to_string()
    } else {
        format!("{}ms", now.saturating_sub(last_ok))
    };
    log_line(
        "WARN",
        &format!(
            "watchdog: no successful layered render for {stale_for}; forcing reset at ({x},{y}) {width}x{height}; recoveries={recoveries}"
        ),
    );
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
    paint_strip(hwnd, ctx);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeartbeatAction {
    None,
    Warn { stale_ms: u64 },
    Recovered { downtime_ms: u64 },
}

fn heartbeat_action(now: u64, heartbeat: u64, last_warn: u64) -> HeartbeatAction {
    if heartbeat == 0 {
        return HeartbeatAction::None;
    }
    let age = now.saturating_sub(heartbeat);
    if age >= HEARTBEAT_STALE_MS {
        if last_warn == 0 || now.saturating_sub(last_warn) >= HEARTBEAT_WARN_COOLDOWN_MS {
            HeartbeatAction::Warn { stale_ms: age }
        } else {
            HeartbeatAction::None
        }
    } else if last_warn != 0 {
        HeartbeatAction::Recovered {
            downtime_ms: now.saturating_sub(last_warn),
        }
    } else {
        HeartbeatAction::None
    }
}

/// Independent monitor thread. The same-thread watchdog above cannot run if
/// the taskbar message loop stalls; this thread only reads atomics, logs a
/// stale heartbeat, and posts WM_TIMER in case the timer notification was lost.
/// It never blocks on the taskbar UI mutex.
fn wake_topmost_guard() {
    let event = GUARD_EVENT.load(Ordering::Relaxed) as HANDLE;
    if !event.is_null() {
        unsafe {
            SetEvent(event);
        }
    }
}

/// Independent 5ms poll of the physical left button/cursor while it is inside
/// Shell_TrayWnd. This cannot be starved by HID probes on the taskbar thread:
/// the moment a click begins, the guard attaches owner + repeatedly raises the
/// strip for 700ms, closing the sub-tick blank frames that the taskbar-thread
/// boost timer still left when that thread was busy in refresh().
fn start_topmost_guard() {
    if TOPMOST_GUARD_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
    if !event.is_null() {
        GUARD_EVENT.store(event as isize, Ordering::SeqCst);
    }
    let _ = std::thread::Builder::new()
        .name("crosshid-taskbar-topmost-guard".into())
        .spawn(move || {
            loop {
                let mut active = false;
                let now = now_ms();
                let mut boost_active = now <= TOPMOST_BOOST_UNTIL_MS.load(Ordering::Relaxed);
                let strips = strips_snapshot();
                unsafe {
                    let mut point = POINT::default();
                    let have_point = GetCursorPos(&mut point) != 0;
                    let left_down = GetAsyncKeyState(0x01) < 0;
                    for strip in strips {
                        let hwnd = strip.hwnd as HWND;
                        let taskbar = strip.taskbar as HWND;
                        if hwnd.is_null() || taskbar.is_null() {
                            continue;
                        }
                        let mut rect = RECT::default();
                        let inside_taskbar = have_point
                            && GetWindowRect(taskbar, &mut rect) != 0
                            && point.x >= rect.left
                            && point.x < rect.right
                            && point.y >= rect.top
                            && point.y < rect.bottom;
                        if inside_taskbar && left_down {
                            TOPMOST_BOOST_UNTIL_MS.store(now + TOPMOST_BOOST_MS, Ordering::Relaxed);
                            boost_active = true;
                        }
                        if (inside_taskbar && left_down) || boost_active {
                            if attach_strip_owner(hwnd, taskbar) {
                                raise_strip_above_taskbar(hwnd);
                            }
                        } else {
                            restore_strip_owner(hwnd);
                        }
                        active = active || boost_active || (inside_taskbar && left_down);
                    }
                }
                // 5ms only while a click/boost needs protection. Otherwise
                // sleep on an auto-reset event (with a 200ms safety timeout);
                // mouse/foreground hooks signal it immediately when needed.
                let wait_ms: u32 = if active { 5 } else { 200 };
                let event = GUARD_EVENT.load(Ordering::Relaxed) as HANDLE;
                if !event.is_null() {
                    unsafe {
                        WaitForSingleObject(event, wait_ms);
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(wait_ms as u64));
                }
            }
        });
}

fn start_external_watchdog() {
    if EXTERNAL_WATCHDOG_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("crosshid-taskbar-watchdog".into())
        .spawn(move || {
            let mut last_warn = 0u64;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = now_ms();
                let heartbeat = TASKBAR_HEARTBEAT_MS.load(Ordering::Relaxed);
                match heartbeat_action(now, heartbeat, last_warn) {
                    HeartbeatAction::None => {}
                    HeartbeatAction::Warn { stale_ms } => {
                        last_warn = now;
                        let strips = strips_snapshot();
                        log_line(
                            "WARN",
                            &format!(
                                "external watchdog: taskbar heartbeat stale for {stale_ms}ms (last={heartbeat}); posting WM_TIMER to {} strip(s)",
                                strips.len()
                            ),
                        );
                        for strip in strips {
                            let hwnd = strip.hwnd as HWND;
                            if !hwnd.is_null() {
                                unsafe {
                                    PostMessageW(hwnd, WM_TIMER, 0, 0);
                                }
                            }
                        }
                    }
                    HeartbeatAction::Recovered { downtime_ms } => {
                        last_warn = 0;
                        log_line(
                            "INFO",
                            &format!(
                                "external watchdog: taskbar heartbeat recovered after {downtime_ms}ms (heartbeat={heartbeat})"
                            ),
                        );
                    }
                }
            }
        });
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let message = wparam as u32;
        if message == WM_LBUTTONDOWN || message == WM_LBUTTONUP {
            let strips = strips_snapshot();
            if !strips.is_empty() {
                unsafe {
                    // Keep the low-level hook thread latency near zero: only
                    // arm the boost and post work to the strip thread. Calling
                    // SetWindowLongPtr/SetWindowPos synchronously here could
                    // stall all system mouse movement while the strip thread
                    // is busy probing HID devices.
                    TOPMOST_BOOST_UNTIL_MS.store(now_ms() + TOPMOST_BOOST_MS, Ordering::Relaxed);
                    wake_topmost_guard();
                    for strip in strips {
                        let hwnd = strip.hwnd as HWND;
                        if !hwnd.is_null() {
                            PostMessageW(hwnd, WM_APP_TASKBAR_BOOST, 0, 0);
                        }
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn start_mouse_hook() {
    let _ = std::thread::Builder::new()
        .name("crosshid-taskbar-mouse-hook".into())
        .spawn(move || unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), module, 0);
            if hook.is_null() {
                let err = windows_sys::Win32::Foundation::GetLastError();
                log_line(
                    "WARN",
                    &format!("taskbar mouse hook install failed: error={err}"),
                );
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            UnhookWindowsHookEx(hook);
        });
}

/// Lightweight fullscreen sync used by WinEvent hooks and foreground changes:
/// hide immediately when a fullscreen foreground window covers this strip's
/// monitor, or restore cached content + refresh as soon as fullscreen ends.
fn sync_fullscreen_visibility(hwnd: HWND, ctx: &Arc<Ctx>) {
    unsafe {
        let taskbar = strip_taskbar(hwnd);
        if taskbar.is_null() {
            return;
        }
        let (was_hidden_fullscreen, enabled, hide_in_fullscreen, can_show) = {
            let ui = ctx.ui.lock().unwrap();
            (
                ui.diag.last_state == "hidden:fullscreen",
                ui.config.enabled,
                ui.config.hide_in_fullscreen,
                !ui.chips.is_empty(),
            )
        };
        let hide_now = enabled && hide_in_fullscreen && fullscreen_hides_strip_now(hwnd, taskbar);
        if hide_now {
            let mut ui = ctx.ui.lock().unwrap();
            if ui.shown || ui.diag.last_state != "hidden:fullscreen" {
                clear_native_tooltips(&mut ui);
                ui.shown = false;
                ShowWindow(hwnd, SW_HIDE);
                set_diag_state(
                    &mut ui,
                    "INFO",
                    "hidden:fullscreen",
                    "strip hidden: fullscreen window covers this taskbar monitor",
                );
            }
            return;
        }
        if was_hidden_fullscreen {
            {
                let mut ui = ctx.ui.lock().unwrap();
                if enabled && can_show {
                    ui.shown = true;
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    InvalidateRect(hwnd, std::ptr::null(), 1);
                }
            }
            if enabled && can_show {
                paint_strip(hwnd, ctx);
            }
            refresh(ctx);
        }
    }
}

unsafe extern "system" fn location_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event != EVENT_OBJECT_LOCATIONCHANGE || hwnd.is_null() {
        return;
    }
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_null() {
            return;
        }
        let foreground_root = GetAncestor(foreground, GA_ROOT);
        let event_root = GetAncestor(hwnd, GA_ROOT);
        if foreground_root.is_null() || event_root != foreground_root {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(event_root, &mut pid);
        if pid == std::process::id() {
            return;
        }
        let now = now_ms();
        if now.saturating_sub(LAST_LOCATION_NOTIFY_MS.load(Ordering::Relaxed)) < 50 {
            return;
        }
        LAST_LOCATION_NOTIFY_MS.store(now, Ordering::Relaxed);
        for strip in strips_snapshot() {
            let h = strip.hwnd as HWND;
            if !h.is_null() {
                PostMessageW(h, WM_APP_FULLSCREEN_SYNC, 0, 0);
            }
        }
    }
}

unsafe extern "system" fn foreground_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let strips = strips_snapshot();
    if strips.is_empty() {
        return;
    }
    unsafe {
        // A foreground change can promote a Shell_TrayWnd above our topmost
        // strip or enter/leave a fullscreen app. Raise each affected strip
        // synchronously first: refresh() probes HID devices and can take tens
        // or hundreds of ms, during which the taskbar would visibly cover it.
        let foreground = GetForegroundWindow();
        let foreground_root = if foreground.is_null() {
            foreground
        } else {
            GetAncestor(foreground, GA_ROOT)
        };
        let right_button_down = GetAsyncKeyState(0x02) < 0;
        for strip in strips {
            let hwnd = strip.hwnd as HWND;
            let taskbar = strip.taskbar as HWND;
            if hwnd.is_null() || IsWindowVisible(hwnd) == 0 {
                continue;
            }
            // The taskbar gets promoted to the top of the topmost band when it
            // is clicked. At that instant WindowFromPoint may still report our
            // strip, so waiting for the occlusion check is too late -> a flash.
            // Raise synchronously whenever the taskbar becomes foreground.
            // A right-click that promotes a taskbar must not trigger owner
            // attach / topmost raise: doing so can swallow or dismiss the
            // taskbar's first context-menu invocation. Only left-click / normal
            // foreground changes get the synchronous anti-flicker boost.
            let taskbar_rise = !right_button_down
                && ((!taskbar.is_null() && foreground_root == taskbar)
                    || (!taskbar.is_null() && taskbar_occludes_strip(hwnd, taskbar)));
            if taskbar_rise {
                attach_strip_owner(hwnd, taskbar);
                raise_strip_above_taskbar(hwnd);
                // Explorer may promote Shell_TrayWnd again a few milliseconds
                // after the foreground event. Re-assert rapidly for a short
                // window instead of only once, otherwise the strip still
                // disappears for a frame and appears to flash.
                TOPMOST_BOOST_UNTIL_MS.store(now_ms() + TOPMOST_BOOST_MS, Ordering::Relaxed);
                wake_topmost_guard();
                SetTimer(hwnd, TIMER_ID_BOOST, TOPMOST_BOOST_INTERVAL_MS, None);
                // Do NOT queue the heavy refresh here: HID probes run on this
                // same thread and can block 100s of ms, starving the 15ms boost
                // timer exactly while Explorer is still re-promoting taskbar.
                // The normal 1s timer handles refresh after the boost settles.
            } else if !right_button_down {
                // Entering/leaving fullscreen or another app: hide/show from
                // cached layout immediately; a full refresh follows only when
                // coming back from the fullscreen-hidden state.
                PostMessageW(hwnd, WM_APP_FULLSCREEN_SYNC, 0, 0);
            }
        }
    }
}

extern "system" fn strip_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(ctx) = ctx_for_hwnd(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        WM_APP_TASKBAR_BOOST => {
            unsafe {
                let taskbar = {
                    let taskbar = strip_taskbar(hwnd);
                    if taskbar.is_null() {
                        FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null())
                    } else {
                        taskbar
                    }
                };
                if !taskbar.is_null() {
                    attach_strip_owner(hwnd, taskbar);
                    SetTimer(hwnd, TIMER_ID_BOOST, TOPMOST_BOOST_INTERVAL_MS, None);
                    raise_strip_above_taskbar(hwnd);
                }
            }
            0
        }
        WM_APP_FULLSCREEN_SYNC => {
            sync_fullscreen_visibility(hwnd, &ctx);
            0
        }
        WM_TIMER => {
            if wparam == TIMER_ID_BOOST {
                if now_ms() <= TOPMOST_BOOST_UNTIL_MS.load(Ordering::Relaxed) {
                    // Owner protection (set before this timer is armed, and
                    // kept alive by the 5ms guard thread) already keeps us
                    // above Shell_TrayWnd. Do not call SetWindowPos every
                    // 15ms: only call it on the attach transition.
                } else {
                    restore_strip_owner(hwnd);
                    unsafe {
                        KillTimer(hwnd, TIMER_ID_BOOST);
                    }
                }
                return 0;
            }
            TASKBAR_HEARTBEAT_MS.store(now_ms(), Ordering::Relaxed);
            if ctx.is_leader {
                // WM_DISPLAYCHANGE can arrive before Explorer creates the new
                // secondary taskbar. Reconcile every timer tick so a late
                // taskbar still gets its strip thread (hidden unless selected).
                ensure_strips_for_monitors(ctx.state.clone());
            }
            refresh(&ctx);
            // Also paint directly on the tick: a freshly shown layered window
            // could otherwise stay visually blank until the next invalidation
            // is dispatched in some compositor states.
            let visible = {
                let ui = ctx.ui.lock().unwrap();
                ui.shown && !ui.chips.is_empty()
            };
            if visible {
                paint_strip(hwnd, &ctx);
                watchdog_tick(hwnd, &ctx);
            }
            0
        }
        WM_PAINT => {
            paint_strip(hwnd, &ctx);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SETCURSOR => {
            let cursor = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
            unsafe { SetCursor(cursor) };
            1
        }
        WM_LBUTTONDBLCLK => {
            let mut pt = POINT::default();
            let pack = {
                let ui = ctx.ui.lock().unwrap();
                unsafe {
                    GetCursorPos(&mut pt);
                    windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
                }
                chip_at(&ui, &pt).map(|i| ui.chips[i].pack.clone())
            };
            if let Some(pack) = pack
                && let Ok(mut p) = pending_select().lock()
            {
                *p = Some(pack);
            }
            let title = wide("CrossHid");
            unsafe {
                let main = FindWindowW(std::ptr::null(), title.as_ptr());
                if !main.is_null() {
                    ShowWindow(main, SW_SHOWNOACTIVATE);
                    SetForegroundWindow(main);
                }
            }
            0
        }
        WM_DESTROY => {
            if ctx.is_leader {
                remove_taskbar_toast(hwnd);
            }
            unsafe { PostQuitMessage(0) };
            0
        }
        WM_CLOSE => 0,
        WM_DISPLAYCHANGE => {
            // Broadcast to top-level windows when monitor count/resolution/
            // topology changes. The registry check is idempotent and cheap;
            // then let this strip re-resolve its own taskbar immediately.
            ensure_strips_for_monitors(ctx.state.clone());
            refresh(&ctx);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe fn run_strip_thread(ctx: Arc<Ctx>) {
    unsafe {
        // State loading starts this thread before NSH may finish setting up
        // its own DPI context; an unaware strip window is bitmap-stretched
        // by DWM at 125%+ and looks blurry. Opt this thread into PMv2 so
        // the layered strip is rendered at native pixels with the real DPI.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        log_line(
            "INFO",
            &format!(
                "taskbar thread started; monitor={} leader={}; log={}",
                ctx.monitor_id,
                ctx.is_leader,
                log_path().display()
            ),
        );
        TASKBAR_HEARTBEAT_MS.store(now_ms(), Ordering::Relaxed);
        let module = GetModuleHandleW(std::ptr::null());
        let cls = wide("CrossHidTaskbarStrip");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            cls.as_ptr(),
            wide("CrossHid battery strip").as_ptr(),
            WS_POPUP,
            0,
            0,
            10,
            10,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            module,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            log_line(
                "WARN",
                &format!(
                    "taskbar strip window creation failed for monitor={}",
                    ctx.monitor_id
                ),
            );
            return;
        }
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        };
        InitCommonControlsEx(&icc);
        let tip = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            std::ptr::null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            hwnd,
            std::ptr::null_mut(),
            module,
            std::ptr::null(),
        );
        if !tip.is_null() {
            SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, 420);
        }
        {
            let mut ui = ctx.ui.lock().unwrap();
            ui.hwnd = hwnd;
            ui.tip_hwnd = tip;
            ui.tip_next_uid = 1;
        }
        register_strip(hwnd, ctx.clone());
        // WinEvent hooks serve every strip: foreground changes handle taskbar
        // boost/fullscreen transitions, while object location changes catch
        // F11 / borderless fullscreen state changes without waiting for the 1s
        // timer. Only the first strip thread installs the hooks.
        let (foreground_hook, location_hook) =
            if !FOREGROUND_HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
                (
                    SetWinEventHook(
                        EVENT_SYSTEM_FOREGROUND,
                        EVENT_SYSTEM_FOREGROUND,
                        std::ptr::null_mut(),
                        Some(foreground_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    ),
                    SetWinEventHook(
                        EVENT_OBJECT_LOCATIONCHANGE,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        std::ptr::null_mut(),
                        Some(location_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    ),
                )
            } else {
                (std::ptr::null_mut(), std::ptr::null_mut())
            };
        SetTimer(hwnd, TIMER_ID, 1000, None);
        refresh(&ctx);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !foreground_hook.is_null() {
            UnhookWinEvent(foreground_hook);
        }
        if !location_hook.is_null() {
            UnhookWinEvent(location_hook);
        }
        if !foreground_hook.is_null() || !location_hook.is_null() {
            FOREGROUND_HOOK_INSTALLED.store(false, Ordering::SeqCst);
        }
        restore_strip_owner(hwnd);
        unregister_strip(hwnd);
        DestroyWindow(hwnd);
        if !tip.is_null() {
            DestroyWindow(tip);
        }
        if strips_snapshot().is_empty() {
            TASKBAR_HEARTBEAT_MS.store(0, Ordering::Relaxed);
        }
        log_line(
            "INFO",
            &format!("taskbar thread exited; monitor={}", ctx.monitor_id),
        );
    }
}

fn spawn_strip_for_monitor(state: Arc<crate::State>, monitor_id: String) -> bool {
    let key = monitor_id.to_ascii_lowercase();
    {
        let started = STARTED_MONITORS.get_or_init(|| Mutex::new(BTreeSet::new()));
        if !started.lock().unwrap().insert(key.clone()) {
            return false;
        }
    }
    let index = strips_snapshot().len();
    let ctx = Arc::new(Ctx {
        state,
        ui: Mutex::new(Ui::default()),
        is_leader: monitor_id.eq_ignore_ascii_case("primary"),
        monitor_id,
    });
    if std::thread::Builder::new()
        .name(format!("crosshid-strip-{index}"))
        .spawn(move || unsafe { run_strip_thread(ctx) })
        .is_err()
    {
        if let Some(started) = STARTED_MONITORS.get() {
            started.lock().unwrap().remove(&key);
        }
        return false;
    }
    true
}

fn register_strip_class() {
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let cls = wide("CrossHidTaskbarStrip");
        if !STRIP_CLASS_REGISTERED.swap(true, Ordering::SeqCst) {
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(strip_wnd_proc),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hInstance: module,
                lpszClassName: cls.as_ptr(),
                ..Default::default()
            };
            RegisterClassW(&wc);
        }
    }
}

/// Ensure a hidden-or-visible strip thread exists for every taskbar currently
/// present. The primary taskbar's thread always exists as the alert/history
/// leader (even if its window is hidden because primary is not selected).
/// A newly connected monitor gets a thread only when this is called (display
/// change broadcast or UI refresh); it stays hidden unless config selects it.
pub fn ensure_strips_for_monitors(state: Arc<crate::State>) {
    register_strip_class();
    let mut ids: Vec<String> = vec!["primary".into()];
    for monitor in list_taskbar_monitors() {
        if !monitor.id.eq_ignore_ascii_case("primary") {
            ids.push(monitor.id);
        }
    }
    for id in ids {
        spawn_strip_for_monitor(state.clone(), id);
    }
}

/// Start the native strip threads and global hooks. Safe to call once after
/// `State::load`.
pub fn start(state: Arc<crate::State>) {
    if TASKBAR_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    ensure_strips_for_monitors(state);
    start_external_watchdog();
    start_mouse_hook();
    start_topmost_guard();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn config_defaults_to_transparent_and_trafficmonitor_font() {
        let cfg = TaskbarConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.style, "text");
        assert_eq!(cfg.per_line, 2);
        assert_eq!(cfg.background, "none");
        assert_eq!(cfg.font_family, "Microsoft YaHei");
        assert_eq!(cfg.font_render, "gdi");
        assert_eq!(cfg.font_unit, "pt");
        assert_eq!(cfg.font_pt, 9);
        assert_eq!(cfg.font_px, 12);
        assert_eq!(cfg.item_gap, 6);
        assert_eq!(cfg.monitor, "primary");
        assert_eq!(cfg.device_gap, 8);
        assert_eq!(cfg.anchor_gap, 8);
        assert!(cfg.dim_sleeping);
        assert_eq!(cfg.stale_grace_secs, 300);
        assert!(!cfg.keep_disconnected);
        assert!(cfg.low_battery_alert);
        assert_eq!(cfg.low_battery_threshold, 20);
        assert!(!cfg.low_battery_sound);
        assert!(cfg.low_battery_followups);
        assert!(cfg.full_charge_alert);
        assert!(cfg.quiet_fullscreen);
        assert!(cfg.hide_in_fullscreen);
        assert!(!cfg.toast_notifications);
        assert!(cfg.history_enabled);
        assert!(cfg.icons.is_empty());
    }

    #[test]
    fn monitor_multi_select_and_overrides_are_effective() {
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "\\\\.\\DISPLAY1".into(),
            MonitorOverride {
                enabled: Some(true),
                anchor: Some("taskbar-left".into()),
                offset_x: Some(12),
                per_line: Some(3),
                max_devices: Some(6),
                ..Default::default()
            },
        );
        let mut base = TaskbarConfig {
            monitors: vec!["primary".into(), "\\\\.\\DISPLAY1".into()],
            monitor_overrides: overrides,
            ..Default::default()
        };
        assert!(monitor_selected_in(&base, "primary"));
        assert!(monitor_selected_in(&base, "\\\\.\\DISPLAY1"));
        assert!(!monitor_selected_in(&base, "\\\\.\\DISPLAY2"));

        let primary = effective_config_for_monitor(&base, "primary");
        assert_eq!(primary.monitor, "primary");
        assert_eq!(primary.anchor, "tray-left");
        let secondary = effective_config_for_monitor(&base, "\\\\.\\DISPLAY1");
        assert_eq!(secondary.monitor, "\\\\.\\DISPLAY1");
        assert_eq!(secondary.anchor, "taskbar-left");
        assert_eq!(secondary.offset_x, 12);
        assert_eq!(secondary.per_line, 3);
        assert_eq!(secondary.max_devices, 6);

        base.monitor_overrides
            .get_mut("\\\\.\\DISPLAY1")
            .unwrap()
            .enabled = Some(false);
        assert!(!monitor_selected_in(&base, "\\\\.\\DISPLAY1"));

        // Legacy single-monitor config (no `monitors` list) still selects only
        // the legacy `monitor` id.
        let legacy = TaskbarConfig {
            monitor: "\\\\.\\DISPLAY1".into(),
            ..Default::default()
        };
        assert!(monitor_selected_in(&legacy, "\\\\.\\DISPLAY1"));
        assert!(!monitor_selected_in(&legacy, "primary"));
    }

    #[test]
    fn config_parses_defaults_for_missing_fields() {
        let cfg: TaskbarConfig = toml::from_str("enabled = true\nfont_pt = 9\n").unwrap();
        assert_eq!(cfg.background, "none");
        assert_eq!(cfg.font_family, "Microsoft YaHei");
        assert_eq!(cfg.font_unit, "pt");
        assert_eq!(cfg.font_px, 12);
        assert_eq!(cfg.item_gap, 6);
        assert_eq!(cfg.per_line, 2);
        assert!(cfg.dim_sleeping);
        assert_eq!(cfg.stale_grace_secs, 300);
        assert_eq!(cfg.low_battery_threshold, 20);
        assert!(cfg.history_enabled);
        let legacy: TaskbarConfig = toml::from_str("rows = 3\n").unwrap();
        assert_eq!(legacy.normalized().per_line, 3);
        let mon: TaskbarConfig = toml::from_str("monitor = '  \\\\.\\DISPLAY2  '\n").unwrap();
        assert_eq!(mon.normalized().monitor, "\\\\.\\DISPLAY2");
    }

    #[test]
    fn config_normalization_clamps_every_knob() {
        let mut icons = BTreeMap::new();
        icons.insert(
            "pack".to_string(),
            IconOverride {
                mode: "not-a-type".into(),
                path: "  icon.png  ".into(),
            },
        );
        let cfg = TaskbarConfig {
            style: "bogus".into(),
            max_devices: 99,
            sort: "bogus".into(),
            anchor: "bogus".into(),
            offset_x: -5000,
            per_line: 99,
            font_pt: 1,
            font_px: 99,
            font_unit: "em".into(),
            font_family: "   ".into(),
            background: "#abcdef".into(),
            name_align: "center".into(),
            value_align: "top".into(),
            item_gap: 999,
            stale_grace_secs: 99999,
            low_battery_threshold: 100,
            icons,
            ..Default::default()
        }
        .normalized();
        assert_eq!(cfg.style, "text");
        assert_eq!(cfg.max_devices, 8);
        assert_eq!(cfg.sort, "pack");
        assert_eq!(cfg.anchor, "tray-left");
        assert_eq!(cfg.offset_x, -1000);
        assert_eq!(cfg.per_line, 4);
        assert_eq!(cfg.font_pt, 5);
        assert_eq!(cfg.font_px, 32);
        assert_eq!(cfg.font_unit, "pt");
        assert_eq!(cfg.font_family, "Microsoft YaHei");
        assert_eq!(cfg.background, "#ABCDEF");
        assert_eq!(cfg.name_align, "left");
        assert_eq!(cfg.value_align, "left");
        assert_eq!(cfg.item_gap, 80);
        assert_eq!(cfg.stale_grace_secs, 3600);
        assert_eq!(cfg.low_battery_threshold, 100);
        assert_eq!(cfg.icons["pack"].mode, "auto");
        assert_eq!(cfg.icons["pack"].path, "icon.png");

        let low = TaskbarConfig {
            max_devices: 0,
            offset_x: 5000,
            per_line: 0,
            font_pt: -3,
            font_px: 1,
            item_gap: -1,
            ..Default::default()
        }
        .normalized();
        assert_eq!(low.max_devices, 1);
        assert_eq!(low.per_line, 1);
        assert_eq!(low.offset_x, 1000);
        assert_eq!(low.font_pt, 5);
        assert_eq!(low.font_px, 6);
        assert_eq!(low.item_gap, 0);
    }

    #[test]
    fn last_known_survives_quiet_devices_then_expires() {
        let cfg = TaskbarConfig {
            background: "none".into(),
            ..Default::default()
        };
        let chips = sample_chips();
        let mut last = BTreeMap::new();
        let t0 = 1_000u64;
        let connected: BTreeSet<String> = [chips[0].pack.clone(), chips[1].pack.clone()]
            .into_iter()
            .collect();
        let fresh = merge_last_known(
            vec![chips[0].clone(), chips[1].clone()],
            &mut last,
            &cfg,
            t0,
            &connected,
        );
        assert_eq!(fresh.len(), 2);
        assert!(fresh.iter().all(|c| !c.stale && c.age_secs == 0));

        // One device goes quiet: its last value is retained as stale with age.
        let quiet = merge_last_known(
            vec![chips[0].clone()],
            &mut last,
            &cfg,
            t0 + 10_000,
            &connected,
        );
        assert_eq!(quiet.len(), 2);
        let retained = quiet.iter().find(|c| c.pack == chips[1].pack).unwrap();
        assert!(retained.stale);
        assert_eq!(retained.pct, chips[1].pct);
        assert_eq!(retained.age_secs, 10);
        let current = quiet.iter().find(|c| c.pack == chips[0].pack).unwrap();
        assert!(!current.stale);
        assert_eq!(current.age_secs, 0);

        // A fresh reading after being stale re-arms the stored value.
        let back = merge_last_known(
            vec![chips[0].clone(), chips[1].clone()],
            &mut last,
            &cfg,
            t0 + 20_000,
            &connected,
        );
        assert!(back.iter().all(|c| !c.stale && c.age_secs == 0));

        // Nothing fresh at grace exactly -> still retained; one ms past -> gone.
        let at_limit = merge_last_known(vec![], &mut last, &cfg, t0 + 20_000 + 300_000, &connected);
        assert_eq!(at_limit.len(), 2);
        assert!(at_limit.iter().all(|c| c.stale));
        let expired = merge_last_known(vec![], &mut last, &cfg, t0 + 20_000 + 300_001, &connected);
        assert!(expired.is_empty());
        assert!(last.is_empty());
    }

    #[test]
    fn last_known_grace_zero_disables_retention() {
        let mut last = BTreeMap::new();
        let cfg = TaskbarConfig {
            stale_grace_secs: 0,
            ..Default::default()
        };
        let chips = sample_chips();
        let connected: BTreeSet<String> = [chips[0].pack.clone()].into_iter().collect();
        assert_eq!(
            merge_last_known(vec![chips[0].clone()], &mut last, &cfg, 1, &connected).len(),
            1
        );
        assert!(merge_last_known(vec![], &mut last, &cfg, 2, &connected).is_empty());
    }

    #[test]
    fn age_text_formats_seconds_minutes_and_hours() {
        assert_eq!(age_text(0), "0 秒前");
        assert_eq!(age_text(59), "59 秒前");
        assert_eq!(age_text(300), "5 分钟前");
        assert_eq!(age_text(7_200), "2 小时前");
    }

    #[test]
    fn native_tip_text_always_has_base_and_appends_status() {
        let ui = Ui::default();
        let mut chip = sample_chips()[0].clone();
        assert_eq!(native_tip_text(&ui, &chip), "Device 0 · 电量 54%");
        chip.charging = true;
        let charging = native_tip_text(&ui, &chip);
        assert!(charging.contains("电量 54%"), "{charging}");
        assert!(charging.contains("充电中"), "{charging}");
        chip.charging = false;
        chip.low = true;
        assert_eq!(native_tip_text(&ui, &chip), "Device 0 · 电量 54%");
        chip.stale = true;
        chip.age_secs = 300;
        let text = native_tip_text(&ui, &chip);
        assert!(text.contains("上次读数 5 分钟前"), "{text}");
        assert!(text.contains("54%"), "{text}");
    }

    #[test]
    fn native_tip_text_shows_eta_when_history_qualifies() {
        let now = now_ms() / 1000;
        let mut ui = Ui {
            config: TaskbarConfig::default(),
            ..Ui::default()
        };
        ui.history.devices.insert(
            "pack0".into(),
            crate::battery_history::DeviceHistory {
                samples: vec![
                    crate::battery_history::HistorySample {
                        t: now - 3 * 3600,
                        pct: 80,
                        charging: false,
                    },
                    crate::battery_history::HistorySample {
                        t: now - 2 * 3600,
                        pct: 79,
                        charging: false,
                    },
                    crate::battery_history::HistorySample {
                        t: now - 3600,
                        pct: 78,
                        charging: false,
                    },
                    crate::battery_history::HistorySample {
                        t: now - 60,
                        pct: 77,
                        charging: false,
                    },
                ],
            },
        );
        let chip = sample_chips()[0].clone();
        let text = native_tip_text(&ui, &chip);
        assert!(text.contains("电量 54%"), "{text}");
        assert!(text.contains("预计还可 约"), "{text}");
        let mut full = chip;
        full.pct = 100;
        assert_eq!(native_tip_text(&ui, &full), "Device 0 · 电量 100%");
    }

    #[test]
    fn native_tip_lines_aggregates_all_devices_with_state_details() {
        let mut chips = sample_chips();
        let mut ui = Ui {
            config: TaskbarConfig::default(),
            ..Ui::default()
        };
        chips[0].stale = true;
        chips[0].age_secs = 120;
        chips[1].charging = true;
        chips[2].low = true;
        ui.chips = chips;
        let lines = native_tip_lines(&ui);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].contains("上次读数 2 分钟前"), "{lines:?}");
        assert!(lines[1].contains("充电中"), "{lines:?}");
        assert_eq!(lines[2], "Device 2 · 电量 56%");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn debug_test_battery_override_updates_only_known_packs() {
        let mut chips = sample_chips();
        apply_test_battery_override_text(
            &mut chips,
            "pack0=100,1 # charging full\npack1=9,0\nmissing.pack=50,true\n",
        );
        assert_eq!(chips.len(), 3);
        assert_eq!(chips[0].pct, 100);
        assert!(chips[0].charging);
        assert_eq!(chips[1].pct, 9);
        assert!(!chips[1].charging);
        assert_eq!(chips[2].pct, 56);
    }

    #[test]
    fn disconnected_devices_drop_unless_keep_disconnected_is_enabled() {
        let chips = sample_chips();
        let mut cfg = TaskbarConfig::default();
        let mut last = BTreeMap::new();
        let now = 10_000u64;
        let connected: BTreeSet<String> = [chips[0].pack.clone()].into_iter().collect();
        let first = merge_last_known(
            vec![chips[0].clone(), chips[1].clone()],
            &mut last,
            &cfg,
            now,
            &connected,
        );
        assert_eq!(first.len(), 2);

        // Device 1 is still connected but quiet; device 2 is gone entirely.
        let second = merge_last_known(
            vec![chips[0].clone()],
            &mut last,
            &cfg,
            now + 10_000,
            &connected,
        );
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].pack, chips[0].pack);
        assert!(!last.contains_key(&chips[1].pack));

        cfg.keep_disconnected = true;
        let first = merge_last_known(
            vec![chips[0].clone(), chips[1].clone()],
            &mut last,
            &cfg,
            now,
            &connected,
        );
        assert_eq!(first.len(), 2);
        let kept = merge_last_known(
            vec![chips[0].clone()],
            &mut last,
            &cfg,
            now + 20_000,
            &connected,
        );
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().any(|c| c.pack == chips[1].pack && c.stale));
        let expired = merge_last_known(
            vec![chips[0].clone()],
            &mut last,
            &cfg,
            now + 20_000 + 300_001,
            &connected,
        );
        assert_eq!(expired.len(), 1);
        assert!(!last.contains_key(&chips[1].pack));
    }

    #[test]
    fn battery_alert_fires_once_then_followups_and_rearms_with_hysteresis() {
        let cfg = TaskbarConfig {
            low_battery_threshold: 20,
            low_battery_alert: true,
            low_battery_followups: true,
            ..Default::default()
        };
        let mut chip = sample_chips().remove(0);
        let mut states = BTreeMap::new();
        let no_charge = BTreeSet::new();
        let mut tick = |pct: i64| {
            chip.pct = pct;
            evaluate_battery_alerts(std::slice::from_ref(&chip), &cfg, &mut states, &no_charge)
        };

        assert!(tick(25).is_empty());
        assert_eq!(tick(20)[0].kind, "low");
        assert!(tick(20).is_empty(), "same discharge must not alert twice");
        assert_eq!(tick(10)[0].kind, "10%");
        assert!(tick(10).is_empty());
        assert_eq!(tick(5)[0].kind, "5%");
        assert!(tick(4).is_empty());

        // Still disarmed until strictly more than 10 points above threshold.
        assert!(tick(30).is_empty());
        assert!(tick(20).is_empty());
        assert!(tick(31).is_empty(), "31 only re-arms");
        assert_eq!(tick(20)[0].kind, "low");
        assert!(tick(20).is_empty());
    }

    #[test]
    fn battery_alert_ignores_stale_and_charging_and_resets_when_disabled() {
        let cfg = TaskbarConfig {
            low_battery_threshold: 20,
            low_battery_alert: true,
            low_battery_followups: true,
            ..Default::default()
        };
        let mut chip = sample_chips().remove(0);
        chip.pct = 10;
        let mut states = BTreeMap::new();
        let mut charging = BTreeSet::new();
        let mut stale = chip.clone();
        stale.stale = true;
        assert!(
            evaluate_battery_alerts(std::slice::from_ref(&stale), &cfg, &mut states, &charging)
                .is_empty()
        );
        charging.insert(chip.pack.clone());
        assert!(
            evaluate_battery_alerts(std::slice::from_ref(&chip), &cfg, &mut states, &charging)
                .is_empty()
        );
        // Start charging re-arms; once on battery at low level it alerts again.
        charging.clear();
        assert_eq!(
            evaluate_battery_alerts(std::slice::from_ref(&chip), &cfg, &mut states, &charging)[0]
                .kind,
            "low"
        );
        let disabled = TaskbarConfig {
            low_battery_alert: false,
            ..cfg.clone()
        };
        assert!(
            evaluate_battery_alerts(
                std::slice::from_ref(&chip),
                &disabled,
                &mut states,
                &charging
            )
            .is_empty()
        );
        assert!(states.is_empty());
        // Invalid fresh readings are ignored and never arm/alert.
        let mut invalid = chip.clone();
        invalid.pct = 101;
        assert!(
            evaluate_battery_alerts(std::slice::from_ref(&invalid), &cfg, &mut states, &charging)
                .is_empty()
        );
    }

    #[test]
    fn full_charge_alert_fires_once_after_seen_below_full() {
        let cfg = TaskbarConfig {
            full_charge_alert: true,
            ..Default::default()
        };
        let mut chip = sample_chips().remove(0);
        let mut states = BTreeMap::new();
        let mut charging = BTreeSet::new();
        let mut tick =
            |pct: i64, charge: bool, states: &mut BTreeMap<String, BatteryAlertState>| {
                chip.pct = pct;
                if charge {
                    charging.insert(chip.pack.clone());
                } else {
                    charging.remove(&chip.pack);
                }
                evaluate_battery_alerts(std::slice::from_ref(&chip), &cfg, states, &charging)
            };
        assert!(tick(90, true, &mut states).is_empty());
        assert_eq!(tick(100, true, &mut states)[0].kind, "full");
        assert!(tick(100, true, &mut states).is_empty());
        assert!(tick(99, true, &mut states).is_empty());
        assert!(
            tick(100, true, &mut states).is_empty(),
            "still the same charge"
        );
        assert!(tick(80, false, &mut states).is_empty());
        assert!(tick(90, true, &mut states).is_empty());
        assert_eq!(
            tick(100, true, &mut states)[0].kind,
            "full",
            "new charge cycle alerts again"
        );

        // A device first seen already full while charging must not fire.
        let mut fresh_full = sample_chips().remove(1);
        fresh_full.pct = 100;
        let mut charging = BTreeSet::new();
        charging.insert(fresh_full.pack.clone());
        assert!(
            evaluate_battery_alerts(
                std::slice::from_ref(&fresh_full),
                &cfg,
                &mut states,
                &charging
            )
            .is_empty()
        );
        // Disabling full-charge notifications suppresses the event.
        let disabled = TaskbarConfig {
            full_charge_alert: false,
            ..cfg.clone()
        };
        let mut other = sample_chips().remove(2);
        other.pct = 90;
        let mut states = BTreeMap::new();
        let mut charging = BTreeSet::new();
        charging.insert(other.pack.clone());
        assert!(
            evaluate_battery_alerts(
                std::slice::from_ref(&other),
                &disabled,
                &mut states,
                &charging
            )
            .is_empty()
        );
        other.pct = 100;
        assert!(
            evaluate_battery_alerts(
                std::slice::from_ref(&other),
                &disabled,
                &mut states,
                &charging
            )
            .is_empty()
        );
    }

    #[test]
    fn quiet_notification_states_defer_and_then_flush_alerts_once() {
        for state in [
            QUNS_NOT_PRESENT,
            QUNS_BUSY,
            QUNS_RUNNING_D3D_FULL_SCREEN,
            QUNS_PRESENTATION_MODE,
            QUNS_QUIET_TIME,
        ] {
            assert!(notification_state_is_quiet(state), "state={state}");
        }
        for state in [0, 5, 7, 99] {
            assert!(!notification_state_is_quiet(state), "state={state}");
        }
        let event = |pct| BatteryAlertEvent {
            pack: "p".into(),
            name: "P".into(),
            kind: "low",
            pct,
        };
        let mut pending = Vec::new();
        assert!(emit_or_defer_alerts(&mut pending, vec![event(20)], true).is_empty());
        assert!(emit_or_defer_alerts(&mut pending, vec![event(20)], true).is_empty());
        assert!(emit_or_defer_alerts(&mut pending, vec![event(10)], true).is_empty());
        assert_eq!(
            pending.len(),
            2,
            "duplicate pending event is not added twice"
        );
        let flushed = emit_or_defer_alerts(&mut pending, vec![event(10)], false);
        assert_eq!(flushed.len(), 2);
        assert!(pending.is_empty());
        assert!(emit_or_defer_alerts(&mut pending, Vec::new(), false).is_empty());
    }

    #[test]
    fn fullscreen_states_hide_the_strip_but_quiet_time_does_not() {
        for state in [
            QUNS_NOT_PRESENT,
            QUNS_BUSY,
            QUNS_RUNNING_D3D_FULL_SCREEN,
            QUNS_PRESENTATION_MODE,
        ] {
            assert!(notification_state_hides_strip(state), "state={state}");
        }
        for state in [0, 5, 6, 7, 99] {
            assert!(!notification_state_hides_strip(state), "state={state}");
        }
    }

    #[test]
    fn fullscreen_cover_must_span_the_whole_taskbar_monitor() {
        let primary = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let secondary = RECT {
            left: 2560,
            top: 0,
            right: 4271,
            bottom: 1067,
        };
        let fullscreen_primary = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        assert!(rect_covers_monitor(&fullscreen_primary, &primary));
        assert!(!rect_covers_monitor(&fullscreen_primary, &secondary));
        // Fullscreen browser/game on the secondary monitor must not hide a
        // strip anchored to the primary taskbar.
        let fullscreen_secondary = RECT {
            left: 2560,
            top: 0,
            right: 4271,
            bottom: 1067,
        };
        assert!(rect_covers_monitor(&fullscreen_secondary, &secondary));
        assert!(!rect_covers_monitor(&fullscreen_secondary, &primary));
        // A normal maximized window leaving the taskbar exposed is not fullscreen.
        let maximized = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1392,
        };
        assert!(!rect_covers_monitor(&maximized, &primary));
        // Observed Chrome window on the secondary monitor did not cover its bottom.
        let observed_chrome = RECT {
            left: 2555,
            top: -5,
            right: 4272,
            bottom: 1024,
        };
        assert!(!rect_covers_monitor(&observed_chrome, &secondary));
    }

    #[test]
    fn toast_text_distinguishes_low_followup_and_full_events() {
        let event = |kind| BatteryAlertEvent {
            pack: "p".into(),
            name: "Mouse".into(),
            kind,
            pct: if kind == "full" { 100 } else { 10 },
        };
        let (title, body, warning) = toast_alert_text(&event("low"));
        assert!(title.contains("低电量"));
        assert!(body.contains("Mouse") && body.contains("10%"));
        assert!(warning);
        let (_, body, warning) = toast_alert_text(&event("10%"));
        assert!(body.contains("10%"));
        assert!(warning);
        let (title, body, warning) = toast_alert_text(&event("full"));
        assert!(title.contains("已充满"));
        assert!(body.contains("Mouse") && body.contains("100%"));
        assert!(!warning);
    }

    #[test]
    fn background_aliases_and_invalid_values() {
        let norm = |background: &str| {
            TaskbarConfig {
                background: background.into(),
                ..Default::default()
            }
            .normalized()
            .background
        };
        assert_eq!(norm("auto"), "auto");
        assert_eq!(norm(" AUTO "), "auto");
        assert_eq!(norm("none"), "none");
        assert_eq!(norm("transparent"), "none");
        assert_eq!(norm("#a1b2c3"), "#A1B2C3");
        assert_eq!(norm("#12345"), "none");
        assert_eq!(norm("#gggggg"), "none");
        assert_eq!(norm("red"), "none");
    }

    #[test]
    fn font_family_is_trimmed_and_bounded() {
        let cfg = TaskbarConfig {
            font_family: "  Segoe UI  ".into(),
            ..Default::default()
        }
        .normalized();
        assert_eq!(cfg.font_family, "Segoe UI");
        let long = "x".repeat(81);
        let cfg = TaskbarConfig {
            font_family: long,
            ..Default::default()
        }
        .normalized();
        assert_eq!(cfg.font_family, "Microsoft YaHei");
    }

    #[test]
    fn font_render_only_accepts_gdi_or_dwrite() {
        let norm = |value: &str| {
            TaskbarConfig {
                font_render: value.into(),
                ..Default::default()
            }
            .normalized()
            .font_render
        };
        assert_eq!(norm("gdi"), "gdi");
        assert_eq!(norm("dwrite"), "dwrite");
        assert_eq!(norm("directwrite"), "gdi");
        assert_eq!(norm(""), "gdi");
    }

    #[test]
    fn directwrite_experimental_compositor_blends_into_strip_buffer() {
        let cfg = TaskbarConfig {
            background: "none".into(),
            font_render: "dwrite".into(),
            ..Default::default()
        };
        let chips = sample_chips();
        let (chips, width) = layout_chips(&chips[..1], &cfg, 12, 32);
        let w = width;
        let h = 32;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            buf[i * 4] = 242;
            buf[i * 4 + 1] = 234;
            buf[i * 4 + 2] = 232;
            buf[i * 4 + 3] = 1;
        }
        let before = buf.clone();
        let ok = draw_text_directwrite(
            &mut buf,
            w,
            h,
            &chips,
            12,
            &cfg.font_family,
            rgb(31, 31, 31),
            rgb(120, 120, 120),
            false,
        );
        assert!(ok, "DirectWrite experimental path should initialize");
        assert_ne!(
            buf, before,
            "text pixels must be blended into the strip buffer"
        );
        assert!(
            buf.as_chunks::<4>().0.iter().any(|p| p[3] > 1),
            "blended text should raise alpha above the transparent baseline"
        );
    }

    #[test]
    fn requested_font_pixels_scales_points_with_dpi() {
        let cfg = TaskbarConfig::default();
        for dpi in [96, 120, 144, 192] {
            let expected = match dpi {
                96 => 12,
                120 => 15,
                144 => 18,
                192 => 24,
                _ => unreachable!(),
            };
            assert_eq!(requested_font_px(&cfg, dpi), expected, "dpi={dpi}");
        }
        let px_cfg = TaskbarConfig {
            font_unit: "px".into(),
            font_px: 10,
            ..Default::default()
        };
        for dpi in [96, 120, 144, 192] {
            assert_eq!(requested_font_px(&px_cfg, dpi), 10);
        }
    }

    #[test]
    fn strip_metrics_follow_trafficmonitor_layout_at_dpi() {
        let cfg = TaskbarConfig::default();
        let cases = [
            (96, 48, 32, 16, 12, 8),
            (120, 60, 40, 20, 15, 8),
            (144, 72, 48, 24, 18, 8),
            (192, 96, 64, 32, 24, 8),
        ];
        for (dpi, task_h, height, row_h, font_px, item_space) in cases {
            assert_eq!(
                strip_metrics(task_h, 2, &cfg, dpi),
                StripMetrics {
                    height,
                    row_h,
                    font_px,
                    item_space
                },
                "dpi={dpi}"
            );
        }
    }

    #[test]
    fn strip_metrics_three_rows_clamp_large_font() {
        let cfg = TaskbarConfig::default();
        assert_eq!(
            strip_metrics(48, 3, &cfg, 96),
            StripMetrics {
                height: 42,
                row_h: 14,
                font_px: 12,
                item_space: 8
            }
        );
        let big = TaskbarConfig {
            font_pt: 24,
            ..Default::default()
        };
        assert_eq!(strip_metrics(48, 2, &big, 96).font_px, 14);
        let px10 = TaskbarConfig {
            font_unit: "px".into(),
            font_px: 10,
            ..Default::default()
        };
        let metrics = strip_metrics(72, 2, &px10, 144);
        assert_eq!(metrics.height, 48);
        assert_eq!(metrics.row_h, 24);
        assert_eq!(metrics.font_px, 10);
    }

    #[test]
    fn icon_priority_is_explicit_and_falls_through() {
        let custom = PathBuf::from("C:/icons/custom.png");
        let pack = PathBuf::from("C:/packs/device/ui/icon.png");
        let custom_override = IconOverride {
            mode: "custom".into(),
            path: "custom.png".into(),
        };
        assert_eq!(
            pick_explicit_icon(
                Some(&custom_override),
                Some(custom.clone()),
                Some(pack.clone()),
                Some("keyboard")
            ),
            Some(IconSource::File(custom))
        );
        // Missing custom file falls through to the pack icon.
        assert_eq!(
            pick_explicit_icon(
                Some(&custom_override),
                None,
                Some(pack.clone()),
                Some("keyboard")
            ),
            Some(IconSource::File(pack.clone()))
        );
        let keyboard_override = IconOverride {
            mode: "keyboard".into(),
            path: String::new(),
        };
        assert_eq!(
            pick_explicit_icon(
                Some(&keyboard_override),
                None,
                Some(pack.clone()),
                Some("mouse")
            ),
            Some(IconSource::Builtin("keyboard"))
        );
        let auto_override = IconOverride {
            mode: "auto".into(),
            path: String::new(),
        };
        assert_eq!(
            pick_explicit_icon(
                Some(&auto_override),
                None,
                Some(pack.clone()),
                Some("mouse")
            ),
            Some(IconSource::File(pack))
        );
        assert_eq!(
            pick_explicit_icon(None, None, None, Some("gamepad")),
            Some(IconSource::Builtin("gamepad"))
        );
        assert_eq!(pick_explicit_icon(None, None, None, Some("bogus")), None);
        assert_eq!(pick_explicit_icon(None, None, None, None), None);
        assert_eq!(
            builtin_icon_source("headset"),
            IconSource::Builtin("headset")
        );
        assert_eq!(
            builtin_icon_source("unknown"),
            IconSource::Builtin("default")
        );
    }

    fn sample_chips() -> Vec<Chip> {
        ["T88", "VT9 PRO", "Device C"]
            .into_iter()
            .enumerate()
            .map(|(i, short)| Chip {
                pack: format!("pack{i}"),
                name: format!("Device {i}"),
                short: short.into(),
                pct: 54 + i as i64,
                stale: false,
                age_secs: 0,
                low: false,
                charging: false,
                icon: IconSource::Builtin("mouse"),
                x: 0,
                y: 0,
                w: 0,
                h: 0,
                icon_x: 0,
                name_x: 0,
                value_x: 0,
                stacked: false,
            })
            .collect()
    }

    fn fake_pack(id: &str, name: &str, model: &str, unit: &str) -> Arc<crosshid::pack::DevicePack> {
        let src = format!(
            r#"
[pack]
id = "{id}"
name = "{name}"

[device]
model = "{model}"
type = "mouse"

[match]
vid = 1
pid = 2

[capabilities.battery]
kind = "listen"

[capabilities.battery.field]
offset = 0
type = "u8"
unit = "{unit}"
"#
        );
        Arc::new(toml::from_str(&src).unwrap())
    }

    #[test]
    fn fake_device_values_feed_taskbar_chips_offline() {
        let state = crate::taskbar_test_state_with(vec![
            (String::new(), fake_pack("fake.a", "Fake A", "FAKE A", "%")),
            (String::new(), fake_pack("fake.b", "Fake B", "FAKE B", "%")),
            (
                String::new(),
                fake_pack("fake.temp", "Fake Temp", "TEMP", "C"),
            ),
        ]);
        let cfg = TaskbarConfig::default();
        let connected = |_: &crosshid::pack::DevicePack| true;
        assert!(collect_devices_with(&state, &cfg, connected).is_empty());

        state
            .current_values()
            .lock()
            .unwrap()
            .insert("fake.a:battery".into(), 42);
        let one = collect_devices_with(&state, &cfg, connected);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].pack, "fake.a");
        assert_eq!(one[0].name, "Fake A");
        assert_eq!(one[0].short, "FAKE A");
        assert_eq!(one[0].pct, 42);
        assert_eq!(one[0].icon, IconSource::Builtin("mouse"));

        state
            .current_values()
            .lock()
            .unwrap()
            .insert("fake.b:battery".into(), 17);
        state
            .current_values()
            .lock()
            .unwrap()
            .insert("fake.temp:battery".into(), 99);
        // listen capability with unit "C" is not a battery percentage.
        let all = collect_devices_with(&state, &cfg, connected);
        assert_eq!(
            all.iter().map(|c| c.pack.as_str()).collect::<Vec<_>>(),
            ["fake.a", "fake.b"]
        );
        let lowest = TaskbarConfig {
            sort: "lowest".into(),
            ..Default::default()
        };
        assert_eq!(
            collect_devices_with(&state, &lowest, connected)
                .iter()
                .map(|c| c.pack.as_str())
                .collect::<Vec<_>>(),
            ["fake.b", "fake.a"]
        );
        let one_only = TaskbarConfig {
            max_devices: 1,
            ..Default::default()
        };
        let limited = collect_devices_with(&state, &one_only, connected);
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].pack, "fake.a");
        // A disconnected fake device contributes no chip even with a stale value.
        let none_connected = |_: &crosshid::pack::DevicePack| false;
        assert!(collect_devices_with(&state, &cfg, none_connected).is_empty());
    }

    #[test]
    fn charging_listen_capability_with_charge_unit_sets_chip_flag() {
        let src = r#"
[pack]
id = "fake.charge"
name = "Fake Charge"

[device]
model = "CHARGE"

[match]
vid = 1
pid = 2

[capabilities.battery]
kind = "listen"

[capabilities.battery.field]
offset = 0
type = "u8"
unit = "%"

[capabilities.charging]
kind = "listen"

[capabilities.charging.field]
offset = 1
type = "u8"
unit = "charge"
"#;
        let pack: crosshid::pack::DevicePack = toml::from_str(src).unwrap();
        let state = crate::taskbar_test_state_with(vec![(String::new(), Arc::new(pack))]);
        let cfg = TaskbarConfig::default();
        let connected = |_: &crosshid::pack::DevicePack| true;
        {
            let values = state.current_values();
            let mut values = values.lock().unwrap();
            values.insert("fake.charge:battery".into(), 42);
            values.insert("fake.charge:charging".into(), 2);
        }
        let chip = collect_devices_with(&state, &cfg, connected).remove(0);
        assert!(chip.charging);
        assert_eq!(value_text(&chip), "42% ⚡");

        state
            .current_values()
            .lock()
            .unwrap()
            .insert("fake.charge:charging".into(), 1);
        let chip = collect_devices_with(&state, &cfg, connected).remove(0);
        assert!(!chip.charging);
        assert_eq!(value_text(&chip), "42%");

        // unit=charge is not a percentage and cannot be mistaken for battery.
        state
            .current_values()
            .lock()
            .unwrap()
            .remove("fake.charge:battery");
        assert!(collect_devices_with(&state, &cfg, connected).is_empty());
    }

    #[test]
    fn device_override_renames_hides_and_sets_alert_policy() {
        let state = crate::taskbar_test_state_with(vec![(
            String::new(),
            fake_pack("fake.ov", "Fake OV", "FAKE OV", "%"),
        )]);
        state
            .current_values()
            .lock()
            .unwrap()
            .insert("fake.ov:battery".into(), 25);
        let connected = |_: &crosshid::pack::DevicePack| true;
        let mut cfg = TaskbarConfig::default();
        cfg.device_overrides.insert(
            "fake.ov".into(),
            DeviceOverride {
                hidden: false,
                name: "  My Mouse  ".into(),
                alert_threshold: Some(30),
                alerts_disabled: false,
            },
        );
        let mut cfg = cfg.normalized();
        assert_eq!(cfg.device_overrides["fake.ov"].name, "My Mouse");
        let chip = collect_devices_with(&state, &cfg, connected).remove(0);
        assert_eq!(chip.name, "My Mouse");
        assert_eq!(chip.short, "My Mouse");

        let mut states = BTreeMap::new();
        let no_charge = BTreeSet::new();
        // Global threshold is 20, but this device's threshold is 30.
        assert_eq!(
            evaluate_battery_alerts(std::slice::from_ref(&chip), &cfg, &mut states, &no_charge)
                .len(),
            1
        );
        let mut muted = cfg.clone();
        muted
            .device_overrides
            .get_mut("fake.ov")
            .unwrap()
            .alerts_disabled = true;
        states.clear();
        assert!(
            evaluate_battery_alerts(std::slice::from_ref(&chip), &muted, &mut states, &no_charge)
                .is_empty()
        );

        cfg.device_overrides.get_mut("fake.ov").unwrap().hidden = true;
        assert!(collect_devices_with(&state, &cfg, connected).is_empty());
    }

    #[test]
    fn layout_respects_alignment_bounds_and_columns() {
        let chips = sample_chips();
        for (name_align, value_align) in [
            ("left", "left"),
            ("left", "right"),
            ("right", "left"),
            ("right", "right"),
        ] {
            let cfg = TaskbarConfig {
                name_align: name_align.into(),
                value_align: value_align.into(),
                ..Default::default()
            };
            let (out, width) = layout_chips(&chips[..2], &cfg, 12, 16);
            assert_eq!(out.len(), 2);
            assert!(width > 0);
            unsafe {
                let dc = GetDC(std::ptr::null_mut());
                let font = make_strip_font(&cfg.font_family, 12, true);
                let old = SelectObject(dc, font as _);
                for chip in &out {
                    let name_w = measure_text(dc, &chip.short);
                    let value_w = measure_text(dc, &value_text(chip));
                    assert!(chip.x >= 0 && chip.x + chip.w <= width);
                    assert!(chip.y >= 0 && chip.y + chip.h <= 32);
                    assert!(chip.name_x >= chip.x && chip.name_x + name_w <= chip.x + chip.w);
                    assert!(chip.value_x >= chip.x && chip.value_x + value_w <= chip.x + chip.w);
                    match (name_align, value_align) {
                        ("left", "left") => {
                            assert_eq!(chip.name_x, chip.x);
                            assert!(chip.value_x >= chip.name_x + name_w + cfg.item_gap);
                        }
                        ("left", "right") => {
                            assert_eq!(chip.name_x, chip.x);
                            assert_eq!(chip.value_x + value_w, chip.x + chip.w);
                        }
                        ("right", "left") => {
                            assert_eq!(chip.value_x, chip.x);
                            assert_eq!(chip.name_x + name_w, chip.x + chip.w);
                        }
                        ("right", "right") => {
                            assert_eq!(chip.value_x + value_w, chip.x + chip.w);
                            assert_eq!(chip.name_x + name_w + cfg.item_gap, chip.value_x);
                        }
                        _ => unreachable!(),
                    }
                }
                assert_eq!(out[0].y, 0);
                assert_eq!(out[1].y, 0);
                assert!(out[1].x > out[0].x);
                SelectObject(dc, old);
                DeleteObject(font as _);
                ReleaseDC(std::ptr::null_mut(), dc);
            }
        }

        let cfg = TaskbarConfig::default();
        let (out, width) = layout_chips(&chips, &cfg, 12, 16);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].y, 0);
        assert_eq!(out[1].y, 0);
        assert_eq!(out[2].y, 16);
        assert!(out[1].x > out[0].x);
        assert_eq!(out[2].x, out[0].x);
        assert_eq!(out[0].x, dpi_scale(8, screen_dpi(std::ptr::null_mut())));
        assert!(out.iter().all(|c| c.x + c.w <= width));
    }

    #[test]
    fn taskbar_room_rejects_strips_that_would_overhang_the_bar() {
        assert!(!taskbar_room_ok(0, 100, 0, 1920));
        assert!(!taskbar_room_ok(3, 100, 0, 1920)); // needs 4px margin at the left
        assert!(taskbar_room_ok(4, 100, 0, 1920));
        assert!(taskbar_room_ok(8, 100, 0, 1920));
        assert!(taskbar_room_ok(1812, 100, 0, 1920));
        assert!(!taskbar_room_ok(1817, 100, 0, 1920));
        assert!(!taskbar_room_ok(1700, 300, 0, 1920));
        // Right-side anchors with negative offsets that pull the strip off-screen.
        assert!(!taskbar_room_ok(-50, 300, 0, 1920));
        // Secondary taskbar not starting at zero.
        assert!(taskbar_room_ok(1928, 100, 1920, 3840));
        assert!(!taskbar_room_ok(1910, 100, 1920, 3840));
    }

    #[test]
    fn compact_style_shows_icon_and_battery_and_stays_narrower_than_text() {
        let chips = sample_chips();
        let compact_cfg = TaskbarConfig {
            style: "compact".into(),
            ..Default::default()
        };
        let (out, width) = layout_chips(&chips, &compact_cfg, 12, 16);
        let (_, text_width) = layout_chips(&chips, &TaskbarConfig::default(), 12, 16);
        assert_eq!(out.len(), 3);
        assert!(width < text_width, "compact={width}, text={text_width}");
        assert!(out.iter().all(|c| c.x + c.w <= width));
        assert!(out.iter().all(|c| c.w > 20));
        assert!(out.iter().all(|c| c.icon_x == c.x));
        assert!(out.iter().all(|c| c.value_x > c.icon_x));
        assert_eq!(out[0].y, 0);
        assert_eq!(out[1].y, 0);
        assert_eq!(out[2].y, 16);
        assert_eq!(
            compact_cfg.normalized().style,
            "compact",
            "compact must survive config normalization"
        );
    }

    #[test]
    fn vertical_layout_stacks_icon_and_battery_and_falls_back_to_one_column() {
        let chips = sample_chips();
        let cfg = TaskbarConfig::default();
        // A typical vertical taskbar is only 48px thick: two columns of cells
        // would not fit, so all three devices stay in one column.
        let (out, width, height, font_px) = layout_chips_vertical(&chips, &cfg, 48, 1080, 96);
        assert_eq!(out.len(), 3);
        assert!(font_px >= 8);
        assert!(
            width <= 40,
            "vertical width={width} must leave margins in 48px"
        );
        assert!(height > 3 * 20, "height={height}");
        assert!(out.iter().all(|c| c.stacked));
        assert!(
            out.iter()
                .all(|c| c.icon_x >= c.x && c.icon_x + 14 <= c.x + c.w + 1)
        );
        assert!(out.iter().all(|c| c.value_x >= c.x));
        assert_eq!(out[0].x, out[1].x);
        assert_eq!(out[1].x, out[2].x);
        assert!(out[1].y > out[0].y);
        assert!(out[2].y > out[1].y);
        // Wide vertical taskbar can fit both columns when per_line=2.
        let (wide, wide_width, _, _) = layout_chips_vertical(&chips, &cfg, 120, 1080, 96);
        assert_eq!(wide.len(), 3);
        assert!(wide_width > width);
        assert!(wide[2].x > wide[0].x);
        assert_eq!(wide[2].y, wide[0].y);
    }

    #[test]
    fn configurable_gaps_and_padding_affect_horizontal_and_vertical_layouts() {
        let chips = sample_chips();
        let cfg = TaskbarConfig {
            device_gap: 20,
            row_gap: 4,
            pad_left: 5,
            pad_right: 7,
            pad_top: 3,
            pad_bottom: 2,
            ..Default::default()
        };
        let (out, width) = layout_chips(&chips, &cfg, 12, 16);
        assert_eq!(out[0].x, 5);
        assert_eq!(out[0].y, 3);
        assert_eq!(out[1].x, out[0].x + out[0].w + 20);
        assert_eq!(out[1].y, 3);
        assert_eq!(out[2].y, 3 + 16 + 4);
        assert_eq!(width, out[1].x + out[1].w + 7);
        let metrics = strip_metrics(96, 2, &cfg, 96);
        assert_eq!(metrics.height, 3 + 2 + metrics.row_h * 2 + 4);

        let vcfg = TaskbarConfig {
            per_line: 4,
            ..cfg.clone()
        };
        let (vout, vwidth, vheight, _) = layout_chips_vertical(&chips, &vcfg, 120, 800, 96);
        assert_eq!(vout.len(), 3);
        assert_eq!(vout[0].x, 5);
        assert_eq!(vout[0].y, 3);
        assert_eq!(vout[1].y, vout[0].y + vout[0].h + 4);
        assert_eq!(vwidth, 5 + vout[0].w + 7);
        assert_eq!(vheight, 3 + 2 + vout[0].h * 3 + 4 * 2);
    }

    #[test]
    fn watchdog_due_only_when_visible_stale_and_cooled_down() {
        assert!(!watchdog_due(10_000, 0, 0, false));
        assert!(!watchdog_due(1_000, 0, 0, true));
        assert!(!watchdog_due(5_000, 5_000, 0, true));
        assert!(watchdog_due(10_000, 0, 0, true));
        assert!(watchdog_due(10_000, 6_000, 0, true));
        assert!(!watchdog_due(10_000, 6_000, 6_000, true));
        assert!(watchdog_due(11_000, 6_000, 6_000, true));
        assert!(watchdog_due(10_000, 7_000, 0, true));
        assert!(!watchdog_due(10_000, 7_001, 0, true));
    }

    #[test]
    fn external_heartbeat_warns_cools_down_and_reports_recovery() {
        let now = 1_000_000u64;
        assert_eq!(heartbeat_action(now, 0, 0), HeartbeatAction::None);
        assert_eq!(heartbeat_action(now, now - 999, 0), HeartbeatAction::None);
        assert_eq!(
            heartbeat_action(now, now - HEARTBEAT_STALE_MS, 0),
            HeartbeatAction::Warn {
                stale_ms: HEARTBEAT_STALE_MS
            }
        );
        // Already warned 10s ago: stay quiet during the 30s cooldown.
        assert_eq!(
            heartbeat_action(now, now - HEARTBEAT_STALE_MS, now - 10_000),
            HeartbeatAction::None
        );
        // Cooldown elapsed: warn again.
        assert_eq!(
            heartbeat_action(now, now - HEARTBEAT_STALE_MS, now - 30_000),
            HeartbeatAction::Warn {
                stale_ms: HEARTBEAT_STALE_MS
            }
        );
        // Fresh heartbeat after a warning reports recovery and resets.
        assert_eq!(
            heartbeat_action(now, now - 1_000, now - 10_000),
            HeartbeatAction::Recovered {
                downtime_ms: 10_000
            }
        );
    }

    #[test]
    fn free_span_anchor_choice_respects_gaps_offsets_and_direction() {
        let spans = [(0, 100), (150, 500), (520, 600)];
        assert_eq!(
            choose_free_span_position(&spans, 100, "taskbar-left", 8, 0, true),
            Some(158)
        );
        assert_eq!(
            choose_free_span_position(&spans, 100, "taskbar-right", 8, 0, true),
            Some(392)
        );
        assert_eq!(
            choose_free_span_position(&spans, 100, "tray-left", 8, 0, true),
            Some(392)
        );
        assert_eq!(
            choose_free_span_position(&spans, 100, "tray-left", 8, 0, false),
            Some(158)
        );
        // The rightmost span (80px) fits a 60px item with gap 8.
        assert_eq!(
            choose_free_span_position(&spans, 60, "tray-left", 8, 0, true),
            Some(532)
        );
        // Nothing can overlap content when no span fits.
        assert_eq!(
            choose_free_span_position(&spans, 1000, "tray-left", 8, 0, true),
            None
        );
    }

    #[test]
    fn zero_single_and_multi_device_states() {
        assert!(!strip_visible(false, 0));
        assert!(!strip_visible(false, 3));
        assert!(!strip_visible(true, 0)); // enabled but no readable battery -> hidden
        assert!(strip_visible(true, 1));
        assert!(strip_visible(true, 3));

        let mut ui = Ui::default();
        let point = |x, y| POINT { x, y };
        assert_eq!(chip_at(&ui, &point(0, 0)), None);
        let chips = sample_chips();
        let cfg = TaskbarConfig::default();
        let (out, _) = layout_chips(&chips, &cfg, 12, 16);
        ui.chips = out;
        for (i, chip) in ui.chips.iter().enumerate() {
            assert_eq!(chip_at(&ui, &point(chip.x + 1, chip.y + 1)), Some(i));
        }
        assert_eq!(chip_at(&ui, &point(0, 0)), None);
        assert_eq!(chip_at(&ui, &point(10_000, 10_000)), None);
    }

    #[test]
    fn fake_devices_refresh_full_display_path() {
        unsafe {
            if FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()).is_null() {
                eprintln!(
                    "skip fake_devices_refresh_full_display_path: no Shell_TrayWnd in this desktop"
                );
                return;
            }
            let module = GetModuleHandleW(std::ptr::null());
            let class_name = wide(&format!("CrossHidTaskbarRefreshTest{}", std::process::id()));
            let wc = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: module,
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&wc), 0);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                wide("CrossHid refresh test strip").as_ptr(),
                WS_POPUP,
                -32000,
                -32000,
                80,
                32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let cfg = TaskbarConfig {
                background: "none".into(),
                font_unit: "px".into(),
                font_px: 12,
                // This old sequence checks immediate hide; last-known grace is
                // covered separately by merge_last_known tests.
                stale_grace_secs: 0,
                // The host desktop may be in a fullscreen game while tests run.
                hide_in_fullscreen: false,
                ..Default::default()
            };
            let ctx = Arc::new(Ctx {
                state: crate::taskbar_test_state(),
                ui: Mutex::new(Ui {
                    hwnd,
                    config: cfg.clone(),
                    ..Default::default()
                }),
                monitor_id: "primary".into(),
                is_leader: true,
            });
            let chips = sample_chips();

            // No readable battery values -> hidden, with the diagnostic state.
            refresh_with_devices(&ctx, cfg.clone(), Vec::new());
            {
                let ui = ctx.ui.lock().unwrap();
                assert!(!ui.shown);
                assert!(ui.chips.is_empty());
                assert_eq!(ui.diag.last_state, "hidden:no-battery");
            }

            // One fake device -> shown, first-frame log is armed.
            refresh_with_devices(&ctx, cfg.clone(), vec![chips[0].clone()]);
            {
                let ui = ctx.ui.lock().unwrap();
                assert!(ui.shown);
                assert_eq!(ui.chips.len(), 1);
                assert!(ui.diag.last_state.starts_with("shown:"));
                assert!(ui.diag.awaiting_first_render);
                assert_eq!(ui.diag.render_ok_total, 0);
            }
            paint_strip(hwnd, &ctx);
            let (first_width, first_height, first_state, first_render_ok) = {
                let ui = ctx.ui.lock().unwrap();
                (
                    ui.width,
                    ui.height,
                    ui.diag.last_state.clone(),
                    ui.diag.render_ok_total,
                )
            };
            if first_render_ok == 0 {
                // GitHub Actions windows-latest runs in a non-interactive
                // desktop session where UpdateLayeredWindow can fail even
                // though Shell_TrayWnd exists. The state machine above was
                // still exercised; only the DWM-backed paint requires a real
                // desktop, so skip the rendering assertions there.
                eprintln!(
                    "skip fake_devices_refresh_full_display_path: UpdateLayeredWindow unavailable in this desktop session"
                );
                ShowWindow(hwnd, SW_HIDE);
                DestroyWindow(hwnd);
                return;
            }
            {
                let ui = ctx.ui.lock().unwrap();
                assert_eq!(ui.diag.render_ok_total, 1);
                assert!(ui.diag.last_render_ok_ms > 0);
                assert!(!ui.diag.awaiting_first_render);
            }

            // Three fake devices -> layout width grows; state transition logs again.
            refresh_with_devices(&ctx, cfg.clone(), chips.clone());
            {
                let ui = ctx.ui.lock().unwrap();
                assert!(ui.shown);
                assert_eq!(ui.chips.len(), 3);
                assert!(
                    ui.width > first_width || ui.height > first_height,
                    "three chips should grow the strip in either taskbar orientation"
                );
                assert!(ui.diag.last_state.starts_with("shown:"));
                assert_ne!(ui.diag.last_state, first_state);
                assert!(ui.diag.awaiting_first_render);
            }
            paint_strip(hwnd, &ctx);
            assert_eq!(ctx.ui.lock().unwrap().diag.render_ok_total, 2);

            // Percentage-only changes keep the same state key (no log spam) and repaint.
            let mut changed = chips.clone();
            changed[0].pct = 5;
            let state_before = ctx.ui.lock().unwrap().diag.last_state.clone();
            refresh_with_devices(&ctx, cfg.clone(), changed);
            {
                let ui = ctx.ui.lock().unwrap();
                assert_eq!(ui.diag.last_state, state_before);
                assert!(!ui.diag.awaiting_first_render);
                assert_eq!(ui.chips[0].pct, 5);
            }
            paint_strip(hwnd, &ctx);
            assert_eq!(ctx.ui.lock().unwrap().diag.render_ok_total, 3);

            // All values gone -> hidden; a device returning arms the first-frame log again.
            refresh_with_devices(&ctx, cfg.clone(), Vec::new());
            {
                let ui = ctx.ui.lock().unwrap();
                assert!(!ui.shown);
                assert!(ui.chips.is_empty());
                assert_eq!(ui.diag.last_state, "hidden:no-battery");
            }
            refresh_with_devices(&ctx, cfg.clone(), vec![chips[0].clone()]);
            {
                let ui = ctx.ui.lock().unwrap();
                assert!(ui.shown);
                assert!(ui.diag.awaiting_first_render);
                assert!(ui.diag.last_state.starts_with("shown:"));
            }
            paint_strip(hwnd, &ctx);
            assert_eq!(ctx.ui.lock().unwrap().diag.render_ok_total, 4);

            ShowWindow(hwnd, SW_HIDE);
            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn watchdog_recovers_after_injected_layered_render_failure() {
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let class_name = wide(&format!("CrossHidTaskbarTest{}", std::process::id()));
            let wc = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: module,
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&wc), 0);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                wide("CrossHid watchdog test strip").as_ptr(),
                WS_POPUP,
                -32000,
                -32000,
                80,
                32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            let cfg = TaskbarConfig {
                background: "none".into(),
                ..Default::default()
            };
            let chips = sample_chips();
            let (chips, width) = layout_chips(&chips[..1], &cfg, 12, 32);
            let ctx = Arc::new(Ctx {
                state: crate::taskbar_test_state(),
                ui: Mutex::new(Ui {
                    hwnd,
                    chips,
                    width,
                    height: 32,
                    font_px: 12,
                    x: -32000,
                    y: -32000,
                    fg: rgb(31, 31, 31),
                    bg: rgb(243, 243, 243),
                    transparent: true,
                    shown: true,
                    config: cfg,
                    ..Default::default()
                }),
                monitor_id: "primary".into(),
                is_leader: true,
            });

            // Probe the real layered-window renderer once. GitHub Actions
            // windows-latest has no interactive DWM desktop, so
            // UpdateLayeredWindow fails there; this test is specifically
            // about the watchdog recovering from an injected failure on a
            // desktop where subsequent renders can succeed. Recover from the
            // synthetic failure is covered by watchdog_due/logic tests even
            // on headless CI.
            render_layered_strip(hwnd, &ctx);
            if ctx.ui.lock().unwrap().diag.render_ok_total == 0 {
                eprintln!(
                    "skip watchdog_recovers_after_injected_layered_render_failure: UpdateLayeredWindow unavailable in this desktop session"
                );
                DestroyWindow(hwnd);
                return;
            }
            {
                let mut ui = ctx.ui.lock().unwrap();
                ui.diag = Diag::default();
                ui.shown = true;
            }

            // Force exactly one UpdateLayeredWindow failure, then let the
            // watchdog's own repaint succeed on the real offscreen HWND.
            TEST_RENDER_FAILURE_CALLS.store(1, Ordering::SeqCst);
            render_layered_strip(hwnd, &ctx);
            {
                let ui = ctx.ui.lock().unwrap();
                assert_eq!(ui.diag.consecutive_render_failures, 1);
                assert_eq!(ui.diag.render_fail_total, 1);
                assert_eq!(ui.diag.render_ok_total, 0);
                assert_eq!(ui.diag.last_render_ok_ms, 0);
            }
            watchdog_tick(hwnd, &ctx);
            {
                let ui = ctx.ui.lock().unwrap();
                assert_eq!(ui.diag.watchdog_recoveries, 1);
                assert_eq!(ui.diag.consecutive_render_failures, 0);
                assert_eq!(ui.diag.render_fail_total, 1);
                assert!(ui.diag.render_ok_total >= 1);
                assert!(ui.diag.last_render_ok_ms > 0);
                // The watchdog leaves SW_SHOWWINDOW to the next refresh tick.
                assert!(!ui.shown);
            }
            // No second recovery while ui.shown is false.
            watchdog_tick(hwnd, &ctx);
            assert_eq!(ctx.ui.lock().unwrap().diag.watchdog_recoveries, 1);

            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn taskbar_log_rotates_at_limit() {
        let dir = std::env::temp_dir().join(format!(
            "crosshid-taskbar-log-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("taskbar.log");
        fs::write(&path, vec![b'x'; LOG_MAX_BYTES as usize]).unwrap();
        append_log(&path, "INFO", "rotation marker");
        assert!(dir.join("taskbar.log.1").exists());
        let body = fs::read_to_string(&path).unwrap();
        assert!(body.contains("rotation marker"), "{body}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn installed_fonts_are_sorted_unique_and_hide_vertical_variants() {
        let fonts = list_installed_fonts();
        assert!(!fonts.is_empty(), "Windows should expose system fonts");
        assert!(fonts.iter().all(|f| !f.starts_with('@')));
        let mut copy = fonts.clone();
        copy.sort_by_key(|name| name.to_lowercase());
        assert_eq!(fonts, copy);
        let mut unique = fonts.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(fonts.len(), unique.len());
    }
}

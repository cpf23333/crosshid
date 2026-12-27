//! Native taskbar battery strip (Windows).
//!
//! TrafficMonitor-style taskbar attachment: a small top-level tool window painted
//! with GDI and anchored over `Shell_TrayWnd` (left of `TrayNotifyWnd` by default).
//! It is intentionally independent of NSH's WebView UI, so no extra WebView or
//! app-overlay window is involved. Explorer/taskbar reflow is handled by
//! re-discovering the taskbar on every refresh.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    BeginPaint, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetPixel,
    GetTextExtentPoint32W, HDC, HFONT, InvalidateRect, PAINTSTRUCT, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows,
    EnumWindows, FindWindowExW, FindWindowW, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowRect, HWND_TOPMOST, IDC_ARROW, IsWindowVisible, LoadCursorW, MSG, PostQuitMessage,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WM_DESTROY,
    WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_MOUSEMOVE, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const CONFIG_FILE: &str = "taskbar.toml";
const TIMER_ID: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarConfig {
    pub enabled: bool,
    pub style: String,
    pub max_devices: usize,
    pub sort: String,
    pub anchor: String,
    pub offset_x: i32,
    pub rows: usize,
    pub font_px: i32,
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
            offset_x: 0,
            rows: 2,
            font_px: 12,
            icons: BTreeMap::new(),
        }
    }
}

impl TaskbarConfig {
    fn normalized(mut self) -> Self {
        if self.style != "text" && self.style != "icon" {
            self.style = "text".into();
        }
        if !["pack", "lowest", "highest"].contains(&self.sort.as_str()) {
            self.sort = "pack".into();
        }
        if !["tray-left", "taskbar-left", "taskbar-right"].contains(&self.anchor.as_str()) {
            self.anchor = "tray-left".into();
        }
        self.max_devices = self.max_devices.clamp(1, 8);
        self.offset_x = self.offset_x.clamp(-1000, 1000);
        self.rows = self.rows.clamp(1, 3);
        self.font_px = self.font_px.clamp(10, 16);
        for icon in self.icons.values_mut() {
            if icon.mode != "custom" && !crosshid::pack::valid_device_type(&icon.mode) {
                icon.mode = "auto".into();
            }
            icon.path = icon.path.trim().to_string();
        }
        self
    }
}

fn config_path() -> PathBuf {
    crosshid::settings::data_dir().join(CONFIG_FILE)
}

pub fn load_config() -> TaskbarConfig {
    std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| toml::from_str::<TaskbarConfig>(&s).ok())
        .unwrap_or_default()
        .normalized()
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

#[derive(Clone)]
struct Chip {
    pack: String,
    name: String,
    short: String,
    pct: i64,
    icon: IconSource,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Clone, Debug)]
enum IconSource {
    Builtin(&'static str),
    File(PathBuf),
}

struct Ctx {
    state: Arc<crate::State>,
    ui: Mutex<Ui>,
}

#[derive(Default)]
struct Ui {
    hwnd: HWND,
    tip_hwnd: HWND,
    chips: Vec<Chip>,
    hover: Option<usize>,
    width: i32,
    height: i32,
    font_px: i32,
    x: i32,
    y: i32,
    bg: COLORREF,
    fg: COLORREF,
    tip_text: String,
    tip_w: i32,
    tip_h: i32,
    config: TaskbarConfig,
}

// HWNDs are only touched on the strip's own window thread; the Arc is shared
// between the thread entry and the WndProc static.
unsafe impl Send for Ui {}

static CTX: OnceLock<Arc<Ctx>> = OnceLock::new();

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn text_for(style: &str, chip: &Chip) -> String {
    if style == "icon" {
        format!("{}%", chip.pct)
    } else {
        format!("{} {}%", chip.short, chip.pct)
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

fn make_font(px: i32) -> HFONT {
    unsafe {
        let face = wide("Microsoft YaHei UI");
        CreateFontW(-px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr())
    }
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

fn draw_icon(hdc: HDC, icon: &IconSource, x: i32, y: i32, px: i32, fg: COLORREF) {
    let Some(img) = load_icon_rgba(icon, px.max(1) as u32, fg) else {
        return;
    };
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: px,
                biHeight: -px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let mem = CreateCompatibleDC(hdc);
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
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (px * px * 4) as usize);
        for (i, p) in img.pixels().enumerate() {
            let a = p[3] as u32;
            pixels[i * 4] = ((p[2] as u32 * a) / 255) as u8;
            pixels[i * 4 + 1] = ((p[1] as u32 * a) / 255) as u8;
            pixels[i * 4 + 2] = ((p[0] as u32 * a) / 255) as u8;
            pixels[i * 4 + 3] = p[3];
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        AlphaBlend(hdc, x, y, px, px, mem, 0, 0, px, px, blend);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
    }
}

fn layout_chips(chips: &[Chip], cfg: &TaskbarConfig, font_px: i32, row_h: i32) -> (Vec<Chip>, i32) {
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let font = make_font(font_px);
        let old = SelectObject(dc, font as _);
        let icon_px = if cfg.style == "icon" {
            (font_px + 4).clamp(14, 20)
        } else {
            0
        };
        let icon_gap = if cfg.style == "icon" { 3 } else { 0 };
        let count = chips.len();
        if count == 0 {
            SelectObject(dc, old);
            DeleteObject(font as _);
            ReleaseDC(std::ptr::null_mut(), dc);
            return (Vec::new(), 40);
        }
        let rows = cfg.rows.min(count).max(1);
        let cols = count.div_ceil(rows);
        let mut widths = vec![0i32; count];
        for (i, chip) in chips.iter().enumerate() {
            let label = text_for(&cfg.style, chip);
            let label_w = label.encode_utf16().collect::<Vec<u16>>();
            let mut sz = SIZE::default();
            GetTextExtentPoint32W(dc, label_w.as_ptr(), label_w.len() as i32, &mut sz);
            widths[i] = 6 + icon_px + icon_gap + sz.cx + 6;
        }
        let mut col_widths = vec![0i32; cols];
        for (i, width) in widths.iter().enumerate() {
            let col = i / rows;
            col_widths[col] = col_widths[col].max(*width);
        }
        let mut out = Vec::with_capacity(count);
        let mut x = 4;
        for (col, col_w) in col_widths.iter().enumerate() {
            for row in 0..rows {
                let i = col * rows + row;
                if i >= count {
                    break;
                }
                let mut c = chips[i].clone();
                c.x = x;
                c.y = 3 + row as i32 * row_h;
                c.w = *col_w;
                c.h = row_h;
                out.push(c);
            }
            x += col_w + 4;
        }
        SelectObject(dc, old);
        DeleteObject(font as _);
        ReleaseDC(std::ptr::null_mut(), dc);
        (out, x)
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

/// Resolve the taskbar icon with precedence:
/// user override > device-pack icon > declared type > HID usage detection > default.
fn resolve_icon(
    pack: &crosshid::pack::DevicePack,
    pack_dir: &str,
    cfg: &TaskbarConfig,
) -> IconSource {
    if let Some(over) = cfg.icons.get(&pack.pack.id) {
        match over.mode.as_str() {
            "custom" => {
                if let Some(path) = user_icon_file(&over.path) {
                    return IconSource::File(path);
                }
                // A missing/broken custom file falls through to automatic sources.
            }
            mode if crosshid::pack::valid_device_type(mode) => {
                return IconSource::Builtin(match mode {
                    "keyboard" => "keyboard",
                    "gamepad" => "gamepad",
                    "headset" => "headset",
                    "default" => "default",
                    _ => "mouse",
                });
            }
            _ => {}
        }
    }
    if let Some(path) = pack
        .ui
        .as_ref()
        .and_then(|ui| ui.taskbar.as_ref())
        .and_then(|tb| tb.icon.as_deref())
        .and_then(|raw| pack_icon_file(pack_dir, raw))
    {
        return IconSource::File(path);
    }
    if let Some(kind) = pack
        .device
        .r#type
        .as_deref()
        .filter(|t| crosshid::pack::valid_device_type(t))
    {
        return IconSource::Builtin(match kind {
            "keyboard" => "keyboard",
            "gamepad" => "gamepad",
            "headset" => "headset",
            "default" => "default",
            _ => "mouse",
        });
    }
    if let Some(kind) = crosshid::hid::detect_kind(pack) {
        return IconSource::Builtin(kind);
    }
    IconSource::Builtin("default")
}

fn collect_devices(state: &crate::State, cfg: &TaskbarConfig) -> Vec<Chip> {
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
    let values = state.values.lock().unwrap().clone();
    let mut out = Vec::new();
    for (pack, name, model, dir) in entries {
        if !matches!(
            crosshid::hid::probe(&pack),
            crosshid::hid::Probe::Connected { .. }
        ) {
            continue;
        }
        let id = pack.pack.id.clone();
        let short = if model.trim().is_empty() {
            name.clone()
        } else {
            model.clone()
        };
        for (key, cap) in &pack.capabilities {
            if cap.kind != "listen"
                || cap.field.as_ref().and_then(|f| f.unit.as_deref()) != Some("%")
            {
                continue;
            }
            if let Some(pct) = values.get(&format!("{id}:{key}")).copied() {
                let icon = resolve_icon(&pack, &dir, cfg);
                out.push(Chip {
                    pack: id.clone(),
                    name: name.clone(),
                    short: short.clone(),
                    pct,
                    icon,
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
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
    out
}

fn paint_strip(hwnd: HWND, ctx: &Arc<Ctx>) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let (width, height, font_px, bg, fg, style, chips, hover) = {
            let ui = ctx.ui.lock().unwrap();
            (
                ui.width,
                ui.height,
                ui.font_px,
                ui.bg,
                ui.fg,
                ui.config.style.clone(),
                ui.chips.clone(),
                ui.hover,
            )
        };
        let bg_brush = CreateSolidBrush(bg);
        FillRect(
            hdc,
            &RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
            bg_brush,
        );
        DeleteObject(bg_brush as _);
        SetBkMode(hdc, 1); // TRANSPARENT
        let font = make_font(font_px);
        let old = SelectObject(hdc, font as _);
        let icon_px = (font_px + 4).clamp(14, 20);
        for (i, chip) in chips.iter().enumerate() {
            if hover == Some(i) {
                let br = CreateSolidBrush(blend(bg, fg, 0.12));
                FillRect(
                    hdc,
                    &RECT {
                        left: chip.x,
                        top: chip.y,
                        right: chip.x + chip.w,
                        bottom: chip.y + chip.h,
                    },
                    br,
                );
                DeleteObject(br as _);
            }
            let mut tx = chip.x + 6;
            if style == "icon" {
                let ix = tx;
                let iy = chip.y + (chip.h - icon_px) / 2;
                draw_icon(hdc, &chip.icon, ix, iy, icon_px, fg);
                tx += icon_px + 3;
            }
            let label = text_for(&style, chip);
            let wlabel = wide(&label);
            SetTextColor(hdc, fg);
            let mut rc = RECT {
                left: tx,
                top: chip.y,
                right: chip.x + chip.w - 6,
                bottom: chip.y + chip.h,
            };
            DrawTextW(
                hdc,
                wlabel.as_ptr(),
                (wlabel.len() - 1) as i32,
                &mut rc,
                0x20 | 0x4 | 0x800,
            );
        }
        SelectObject(hdc, old);
        DeleteObject(font as _);
        EndPaint(hwnd, &ps);
    }
}

fn paint_tip(hwnd: HWND, ctx: &Arc<Ctx>) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let (w, h, text) = {
            let ui = ctx.ui.lock().unwrap();
            (ui.tip_w, ui.tip_h, ui.tip_text.clone())
        };
        let bg = CreateSolidBrush(rgb(30, 30, 30));
        FillRect(
            hdc,
            &RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            bg,
        );
        DeleteObject(bg as _);
        SetBkMode(hdc, 1);
        SetTextColor(hdc, rgb(245, 245, 245));
        let font = make_font(13);
        let old = SelectObject(hdc, font as _);
        let wt = wide(&text);
        let mut rc = RECT {
            left: 8,
            top: 0,
            right: w - 8,
            bottom: h,
        };
        DrawTextW(
            hdc,
            wt.as_ptr(),
            (wt.len() - 1) as i32,
            &mut rc,
            0x20 | 0x4 | 0x800,
        );
        SelectObject(hdc, old);
        DeleteObject(font as _);
        EndPaint(hwnd, &ps);
    }
}

fn measure_tip(text: &str) -> (i32, i32) {
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let font = make_font(13);
        let old = SelectObject(dc, font as _);
        let wt = wide(text);
        let mut sz = SIZE::default();
        GetTextExtentPoint32W(dc, wt.as_ptr(), (wt.len() - 1) as i32, &mut sz);
        SelectObject(dc, old);
        DeleteObject(font as _);
        ReleaseDC(std::ptr::null_mut(), dc);
        (sz.cx + 16, sz.cy + 10)
    }
}

struct LeftLimitCtx {
    taskbar: HWND,
    own: HWND,
    top: i32,
    bottom: i32,
    left: i32,
}

unsafe extern "system" fn enum_left_limit(hwnd: HWND, lparam: LPARAM) -> i32 {
    let ctx = unsafe { &mut *(lparam as *mut LeftLimitCtx) };
    if hwnd == ctx.taskbar || hwnd == ctx.own || unsafe { IsWindowVisible(hwnd) } == 0 {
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
fn left_limit(taskbar: HWND, own: HWND, taskbar_rect: &RECT, tray_left: i32) -> i32 {
    let mut ctx = LeftLimitCtx {
        taskbar,
        own,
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

fn refresh(ctx: &Arc<Ctx>) {
    let cfg = load_config();
    let mut devices = collect_devices(&ctx.state, &cfg);
    let mut ui = ctx.ui.lock().unwrap();
    ui.config = cfg.clone();
    if !cfg.enabled || devices.is_empty() {
        ui.chips.clear();
        ui.hover = None;
        unsafe {
            ShowWindow(ui.hwnd, SW_HIDE);
            ShowWindow(ui.tip_hwnd, SW_HIDE);
        }
        return;
    }
    unsafe {
        let taskbar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if taskbar.is_null() {
            ShowWindow(ui.hwnd, SW_HIDE);
            return;
        }
        let mut tr = RECT::default();
        GetWindowRect(taskbar, &mut tr);
        let task_h = (tr.bottom - tr.top).max(1);
        let rows = cfg.rows.min(devices.len()).max(1);
        let available_h = (task_h - 6).max(20);
        let max_row_h = available_h / rows as i32;
        let row_h = (cfg.font_px + 6).min(max_row_h).max(12);
        let effective_font = cfg.font_px.min((row_h - 2).max(8));
        let h = rows as i32 * row_h + 6;
        let (laid_out, width) = layout_chips(&devices, &cfg, effective_font, row_h);
        devices = laid_out;
        let mut tray_left = tr.right - 190;
        let tray = FindWindowExW(
            taskbar,
            std::ptr::null_mut(),
            wide("TrayNotifyWnd").as_ptr(),
            std::ptr::null(),
        );
        if !tray.is_null() {
            let mut rr = RECT::default();
            GetWindowRect(tray, &mut rr);
            if rr.left > tr.left && rr.left < tr.right {
                tray_left = rr.left;
            }
        }
        let x = match cfg.anchor.as_str() {
            "taskbar-left" => tr.left + 8 + cfg.offset_x,
            "taskbar-right" => tr.right - width - 8 - cfg.offset_x,
            _ => {
                let limit = left_limit(taskbar, ui.hwnd, &tr, tray_left);
                limit - width - 8 - cfg.offset_x
            }
        };
        let y = tr.top + (task_h - h) / 2;
        let screen = GetDC(std::ptr::null_mut());
        let mut bg = GetPixel(screen, tr.left + 12, tr.top + task_h / 2);
        ReleaseDC(std::ptr::null_mut(), screen);
        if bg == u32::MAX {
            bg = rgb(243, 243, 243);
        }
        let r = (bg & 0xff) as i64;
        let g = ((bg >> 8) & 0xff) as i64;
        let b = ((bg >> 16) & 0xff) as i64;
        let fg = if r + g + b > 384 {
            rgb(31, 31, 31)
        } else {
            rgb(240, 240, 240)
        };
        ui.chips = devices;
        ui.hover = None;
        ui.width = width;
        ui.height = h;
        ui.font_px = effective_font;
        ui.x = x;
        ui.y = y;
        ui.bg = bg;
        ui.fg = fg;
        SetWindowPos(
            ui.hwnd,
            HWND_TOPMOST,
            x,
            y,
            width,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(ui.hwnd, std::ptr::null(), 1);
    }
}

fn chip_at(ui: &Ui, pt: &POINT) -> Option<usize> {
    ui.chips
        .iter()
        .position(|c| pt.x >= c.x && pt.x < c.x + c.w && pt.y >= c.y && pt.y < c.y + c.h)
}

fn update_hover(ctx: &Arc<Ctx>, hwnd: HWND) {
    let mut pt = POINT::default();
    unsafe {
        GetCursorPos(&mut pt);
        windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
    }
    let mut ui = ctx.ui.lock().unwrap();
    let next = chip_at(&ui, &pt);
    if next == ui.hover {
        return;
    }
    ui.hover = next;
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
    if let Some(i) = next {
        let chip = ui.chips[i].clone();
        ui.tip_text = format!("{} · 已连接 · 电量 {}%", chip.name, chip.pct);
        let (w, h) = measure_tip(&ui.tip_text);
        ui.tip_w = w;
        ui.tip_h = h;
        let sw = unsafe { GetSystemMetrics(0) };
        let tx = (ui.x + chip.x).clamp(0, (sw - w).max(0));
        let ty = (ui.y - h - 6).max(0);
        let tip = ui.tip_hwnd;
        unsafe {
            SetWindowPos(
                tip,
                HWND_TOPMOST,
                tx,
                ty,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            InvalidateRect(tip, std::ptr::null(), 1);
        }
    } else {
        unsafe {
            ShowWindow(ui.tip_hwnd, SW_HIDE);
        }
    }
    unsafe {
        let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
        tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
        tme.dwFlags = TME_LEAVE;
        tme.hwndTrack = hwnd;
        TrackMouseEvent(&mut tme);
    }
}

extern "system" fn strip_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(ctx) = CTX.get() else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        WM_TIMER => {
            refresh(ctx);
            0
        }
        WM_PAINT => {
            paint_strip(hwnd, ctx);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            update_hover(ctx, hwnd);
            0
        }
        WM_MOUSELEAVE => {
            let mut ui = ctx.ui.lock().unwrap();
            ui.hover = None;
            unsafe {
                ShowWindow(ui.tip_hwnd, SW_HIDE);
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            0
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
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

extern "system" fn tip_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(ctx) = CTX.get() else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        WM_PAINT => {
            paint_tip(hwnd, ctx);
            0
        }
        WM_ERASEBKGND => 1,
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Start the taskbar strip thread. Safe to call once after `State::load`.
pub fn start(state: Arc<crate::State>) {
    let ctx = Arc::new(Ctx {
        state,
        ui: Mutex::new(Ui::default()),
    });
    if CTX.set(ctx.clone()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("crosshid-taskbar-strip".into())
        .spawn(move || unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let cls = wide("CrossHidTaskbarStrip");
            let tip_cls = wide("CrossHidTaskbarTip");
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(strip_wnd_proc),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hInstance: module,
                lpszClassName: cls.as_ptr(),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let tw = WNDCLASSW {
                lpfnWndProc: Some(tip_wnd_proc),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hInstance: module,
                lpszClassName: tip_cls.as_ptr(),
                ..Default::default()
            };
            RegisterClassW(&tw);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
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
            let tip = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                tip_cls.as_ptr(),
                wide("CrossHid battery tip").as_ptr(),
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
            if hwnd.is_null() || tip.is_null() {
                return;
            }
            {
                let mut ui = ctx.ui.lock().unwrap();
                ui.hwnd = hwnd;
                ui.tip_hwnd = tip;
            }
            SetTimer(hwnd, TIMER_ID, 1000, None);
            refresh(&ctx);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            DestroyWindow(hwnd);
            DestroyWindow(tip);
        });
}

//! Native taskbar battery strip (Windows).
//!
//! TrafficMonitor-style taskbar attachment: a small top-level tool window painted
//! with GDI and anchored over `Shell_TrayWnd` (left of `TrayNotifyWnd` by default).
//! It is intentionally independent of NSH's WebView UI, so no extra WebView or
//! app-overlay window is involved. Explorer/taskbar reflow is handled by
//! re-discovering the taskbar on every refresh.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC,
    GetPixel, GetTextExtentPoint32W, HFONT, InvalidateRect, PAINTSTRUCT, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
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
    let config = config.clone().normalized();
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let body = toml::to_string_pretty(&config).map_err(|e| format!("序列化任务栏配置失败: {e}"))?;
    std::fs::write(&path, body).map_err(|e| format!("写入 {} 失败: {e}", path.display()))?;
    Ok(config)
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
    x: i32,
    w: i32,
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

fn battery_color(pct: i64) -> u32 {
    if pct <= 20 {
        rgb(220, 60, 60)
    } else if pct <= 50 {
        rgb(230, 170, 40)
    } else {
        rgb(60, 190, 90)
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

fn measure(chips: &[Chip], style: &str, font_px: i32) -> Vec<Chip> {
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let font = make_font(font_px);
        let old = SelectObject(dc, font as _);
        let icon_w = if style == "icon" { 20 } else { 0 };
        let icon_gap = if style == "icon" { 4 } else { 0 };
        let mut out = Vec::with_capacity(chips.len());
        let mut x = 6i32;
        for chip in chips {
            let label = text_for(style, chip);
            let label_w = label.encode_utf16().collect::<Vec<u16>>();
            let mut sz = SIZE::default();
            GetTextExtentPoint32W(dc, label_w.as_ptr(), label_w.len() as i32, &mut sz);
            let w = 6 + icon_w + icon_gap + sz.cx + 6;
            let mut c = chip.clone();
            c.x = x;
            c.w = w;
            x += w + 4;
            out.push(c);
        }
        SelectObject(dc, old);
        DeleteObject(font as _);
        ReleaseDC(std::ptr::null_mut(), dc);
        out
    }
}

fn collect_devices(state: &crate::State, cfg: &TaskbarConfig) -> Vec<Chip> {
    let entries: Vec<(Arc<crosshid::pack::DevicePack>, String, String)> = {
        let packs = state.packs.lock().unwrap();
        packs
            .iter()
            .map(|loaded| {
                (
                    loaded.pack.clone(),
                    loaded.pack.pack.name.clone(),
                    loaded.pack.device.model.clone(),
                )
            })
            .collect()
    };
    let values = state.values.lock().unwrap().clone();
    let mut out = Vec::new();
    for (pack, name, model) in entries {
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
                out.push(Chip {
                    pack: id.clone(),
                    name: name.clone(),
                    short: short.clone(),
                    pct,
                    x: 0,
                    w: 0,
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
        for (i, chip) in chips.iter().enumerate() {
            if hover == Some(i) {
                let br = CreateSolidBrush(blend(bg, fg, 0.12));
                FillRect(
                    hdc,
                    &RECT {
                        left: chip.x,
                        top: 2,
                        right: chip.x + chip.w,
                        bottom: height - 2,
                    },
                    br,
                );
                DeleteObject(br as _);
            }
            let mut tx = chip.x + 6;
            if style == "icon" {
                let ix = tx;
                let iy = (height - 11) / 2;
                let outline = CreateSolidBrush(fg);
                FillRect(
                    hdc,
                    &RECT {
                        left: ix,
                        top: iy,
                        right: ix + 20,
                        bottom: iy + 11,
                    },
                    outline,
                );
                DeleteObject(outline as _);
                let inner = CreateSolidBrush(bg);
                FillRect(
                    hdc,
                    &RECT {
                        left: ix + 2,
                        top: iy + 2,
                        right: ix + 18,
                        bottom: iy + 9,
                    },
                    inner,
                );
                DeleteObject(inner as _);
                let fill = ((chip.pct.clamp(0, 100) as i32) * 16 / 100).max(if chip.pct >= 0 {
                    1
                } else {
                    0
                });
                if fill > 0 {
                    let cbr = CreateSolidBrush(battery_color(chip.pct));
                    FillRect(
                        hdc,
                        &RECT {
                            left: ix + 2,
                            top: iy + 2,
                            right: ix + 2 + fill,
                            bottom: iy + 9,
                        },
                        cbr,
                    );
                    DeleteObject(cbr as _);
                }
                let term = CreateSolidBrush(fg);
                FillRect(
                    hdc,
                    &RECT {
                        left: ix + 20,
                        top: iy + 3,
                        right: ix + 22,
                        bottom: iy + 8,
                    },
                    term,
                );
                DeleteObject(term as _);
                tx += 20 + 4;
            }
            let label = text_for(&style, chip);
            let wlabel = wide(&label);
            SetTextColor(hdc, fg);
            let mut rc = RECT {
                left: tx,
                top: 0,
                right: chip.x + chip.w - 6,
                bottom: height,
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
        let h = (task_h - 14).clamp(26, 40);
        let font_px = (task_h as f32 * 0.36).clamp(13.0, 22.0) as i32;
        devices = measure(&devices, &cfg.style, font_px);
        let width = devices.last().map(|c| c.x + c.w + 6).unwrap_or(40);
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
        ui.font_px = font_px;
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
        .position(|c| pt.x >= c.x && pt.x < c.x + c.w)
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

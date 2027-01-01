use super::*;

pub(crate) fn install_overlay_handlers(channel: &HostChannel, state: Arc<State>, pack: String) {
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
pub(crate) fn runtime_root() -> std::path::PathBuf {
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
pub(crate) fn main_ui_out(root: &std::path::Path) -> std::path::PathBuf {
    for rel in ["ui", "ui/.nsh/out"] {
        let p = root.join(rel);
        if p.join("bundle.js").is_file() {
            return p;
        }
    }
    root.join("ui/.nsh/out")
}

/// 通用 AppView overlay bundle 目录：安装版 `ui-overlay/`，开发版 `ui-overlay/.nsh/out`。
pub(crate) fn overlay_ui_out(root: &std::path::Path) -> std::path::PathBuf {
    for rel in ["ui-overlay", "ui-overlay/.nsh/out"] {
        let p = root.join(rel);
        if p.join("bundle.js").is_file() {
            return p;
        }
    }
    root.join("ui-overlay/.nsh/out")
}

/// CHDL overlay 窗口的 TSX 外壳 bundle：安装版 `ui-overlay-chdl/`，开发版 `.nsh/out`。
pub(crate) fn chdl_ui_out(root: &std::path::Path) -> std::path::PathBuf {
    for rel in ["ui-overlay-chdl", "ui-overlay-chdl/.nsh/out"] {
        let p = root.join(rel);
        if p.join("bundle.js").is_file() {
            return p;
        }
    }
    root.join("ui-overlay-chdl/.nsh/out")
}

/// 应用 .ico：安装版 `icons/icon.ico`，开发版是 `nsh-gui/icons/icon.ico`。
pub(crate) fn app_icon_path(root: &std::path::Path) -> Option<std::path::PathBuf> {
    let p = root.join("icons/icon.ico");
    p.is_file().then_some(p)
}

pub(crate) fn asset_base(dir: &std::path::Path) -> Option<AssetBase> {
    let assets = dir.join("assets");
    assets.is_dir().then_some(AssetBase::Directory(assets))
}

/// 真实引擎 per-pack AppView 悬浮窗（每个设备包一个顶层透明 AppView + 独立 QuickJS VM/HostChannel）。
/// 从主窗口的「每包 AppView 悬浮窗」按钮按需启动；线程独立跑 Win32 消息循环。
pub(crate) fn spawn_appview_overlays(state: Arc<State>) -> Result<(), String> {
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
pub(crate) fn overlay_bundle_for_pack(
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

pub(crate) fn set_appviews_visible(state: &State, visible: bool) {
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

pub(crate) fn set_appviews_click_through(state: &State, enabled: bool) {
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

pub(crate) fn appview_bounds_path() -> std::path::PathBuf {
    settings::data_dir().join("nsh-overlays.json")
}

pub(crate) fn load_appview_bounds() -> std::collections::BTreeMap<String, [i32; 4]> {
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

pub(crate) fn save_appview_bounds(bounds: &std::collections::BTreeMap<String, [i32; 4]>) {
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

pub(crate) fn watch_appview_bounds(state: Arc<State>) {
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

pub(crate) fn overlay_layout_path() -> std::path::PathBuf {
    settings::data_dir().join(crosshid::overlay_layout::LAYOUT_FILE)
}

pub(crate) const CHDL_JS: &str = include_str!("../shared/chdl.js");
pub(crate) const CHDL_WORKER_JS: &str = include_str!("../shared/overlay-worker.js");
pub(crate) const CHDL_RUNTIME_JS: &str = include_str!("../ui-overlay-chdl/runtime.js");
pub(crate) const CHDL_CSS: &str = include_str!("../shared/overlay.css");

pub(crate) fn chdl_overlay_html() -> String {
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

pub(crate) fn apply_chdl_window(hwnd: usize) {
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
pub(crate) fn spawn_chdl_overlay(state: Arc<State>) -> Result<(), String> {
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

pub(crate) fn overlay_catalog_json(state: &State) -> Vec<serde_json::Value> {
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

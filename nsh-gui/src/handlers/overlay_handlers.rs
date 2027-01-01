use super::*;

pub(crate) fn register(channel: &HostChannel, state: Arc<State>) {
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
}

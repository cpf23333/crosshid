use super::*;

pub(crate) fn register(channel: &HostChannel, state: Arc<State>) {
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
}

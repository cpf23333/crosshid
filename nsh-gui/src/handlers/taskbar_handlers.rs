use super::*;

pub(crate) fn register(channel: &HostChannel, state: Arc<State>) {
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

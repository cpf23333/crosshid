use super::*;

fn test_pack(name: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("crosshid-nsh-html-{name}-{}", std::process::id()));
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
        let input = format!("data_dir: {profile}\\crosshid\nlog: {profile}\\crosshid\\taskbar.log");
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

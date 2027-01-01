use super::*;

pub(crate) fn normalize_theme_accent(raw: &str) -> Result<String, String> {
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

fn add_handlers(channel: &HostChannel) {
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
}

pub(crate) fn register(channel: &HostChannel, _state: Arc<State>) {
    add_handlers(channel);
}

pub(crate) fn inline_mime(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Resolve a relative URL inside the device pack's `ui/` directory; never escape `ui/`.
pub(crate) fn resolve_ui_file(
    ui: &std::path::Path,
    base: &std::path::Path,
    raw: &str,
) -> Option<std::path::PathBuf> {
    let raw = raw.trim().trim_matches(['"', '\'']);
    if raw.is_empty()
        || raw.starts_with('#')
        || raw.starts_with("data:")
        || raw.starts_with("blob:")
        || raw.starts_with("http:")
        || raw.starts_with("https:")
        || raw.starts_with("//")
        || raw.starts_with("asset:")
        || raw.starts_with("nsh:")
    {
        return None;
    }
    let clean = raw.split(['?', '#']).next()?.trim();
    if clean.is_empty() {
        return None;
    }
    let candidate = if std::path::Path::new(clean).is_absolute() {
        std::path::PathBuf::from(clean)
    } else {
        base.join(clean)
    };
    let root = ui.canonicalize().ok()?;
    let resolved = candidate.canonicalize().ok()?;
    (resolved.starts_with(&root) && resolved.is_file()).then_some(resolved)
}

pub(crate) fn data_uri_for(
    ui: &std::path::Path,
    base: &std::path::Path,
    raw: &str,
    max_bytes: u64,
) -> Option<String> {
    let path = resolve_ui_file(ui, base, raw)?;
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    use base64::Engine as _;
    Some(format!(
        "data:{};base64,{}",
        inline_mime(&path),
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

pub(crate) fn attr_value(tag: &str, name: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(
        r#"(?i)\b{}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#,
        regex::escape(name)
    ))
    .ok()?;
    let caps = re.captures(tag)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .or_else(|| caps.get(3))
        .map(|m| m.as_str().to_string())
}

pub(crate) fn inline_css_urls(css: &str, ui: &std::path::Path, base: &std::path::Path) -> String {
    let Ok(re) = regex::Regex::new(r#"(?i)url\(\s*(?:"([^"]*)"|'([^']*)'|([^)\s]+))\s*\)"#) else {
        return css.to_string();
    };
    re.replace_all(css, |caps: &regex::Captures| {
        let raw = caps
            .get(1)
            .or_else(|| caps.get(2))
            .or_else(|| caps.get(3))
            .map(|m| m.as_str())
            .unwrap_or("");
        match data_uri_for(ui, base, raw, 8 * 1024 * 1024) {
            Some(uri) => format!("url(\"{uri}\")"),
            None => caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string(),
        }
    })
    .into_owned()
}

/// Inline the device pack's local HTML assets: linked CSS/JS, CSS `url(...)`, and media `src`.
///
/// Tauri used a `crosshid://` asset origin. NSH's `<WebView html=...>` has no equivalent
/// app-local scheme here, so local static resources are embedded as data URLs. Remote/data
/// URLs and missing files are left untouched; paths escaping `ui/` are rejected.
pub(crate) fn inline_pack_html(dir: &str) -> Result<String, String> {
    let ui = std::path::Path::new(dir).join("ui");
    let html = std::fs::read_to_string(ui.join("index.html"))
        .map_err(|e| format!("读取设备界面失败: {e}"))?;

    // <link rel="stylesheet" href="..."> -> <style>...</style>
    let link_re = regex::Regex::new(r#"(?is)<link\b[^>]*>"#).unwrap();
    let mut html = link_re
        .replace_all(&html, |caps: &regex::Captures| {
            let tag = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let rel = attr_value(tag, "rel")
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !rel.split_whitespace().any(|x| x == "stylesheet") {
                return tag.to_string();
            }
            let Some(href) = attr_value(tag, "href") else {
                return tag.to_string();
            };
            let Some(path) = resolve_ui_file(&ui, &ui, &href) else {
                return tag.to_string();
            };
            let Ok(css) = std::fs::read_to_string(&path) else {
                return tag.to_string();
            };
            let base = path.parent().unwrap_or(&ui);
            let css = inline_css_urls(&css, &ui, base);
            format!("<style>\n{css}\n</style>")
        })
        .into_owned();

    // <style> blocks: resolve CSS url(...) relative to ui/.
    let style_re = regex::Regex::new(r#"(?is)(<style\b[^>]*>)(.*?)(</style>)"#).unwrap();
    html = style_re
        .replace_all(&html, |caps: &regex::Captures| {
            let open = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let body = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let close = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            format!("{open}{}{close}", inline_css_urls(body, &ui, &ui))
        })
        .into_owned();

    // <script src="...">...</script> -> inline local scripts.
    let script_re = regex::Regex::new(r#"(?is)<script\b([^>]*)>(.*?)</script>"#).unwrap();
    html = script_re
        .replace_all(&html, |caps: &regex::Captures| {
            let attrs = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let Some(src) = attr_value(attrs, "src") else {
                return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string();
            };
            let Some(path) = resolve_ui_file(&ui, &ui, &src) else {
                return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string();
            };
            let Ok(js) = std::fs::read_to_string(&path) else {
                return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string();
            };
            let js = js.replace("</script>", "<\\/script>");
            let type_attr = attr_value(attrs, "type")
                .map(|t| format!(" type=\"{t}\""))
                .unwrap_or_default();
            format!("<script{type_attr}>\n{js}\n</script>")
        })
        .into_owned();

    // Media src attributes inside HTML tags: data URI for local files.
    let media_re = regex::Regex::new(r#"(?is)<(?:img|source|video|audio)\b[^>]*>"#).unwrap();
    html = media_re
        .replace_all(&html, |caps: &regex::Captures| {
            let tag = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let src_re =
                regex::Regex::new(r#"(?i)\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap();
            src_re
                .replace(tag, |c: &regex::Captures| {
                    let raw = c
                        .get(1)
                        .or_else(|| c.get(2))
                        .or_else(|| c.get(3))
                        .map(|m| m.as_str())
                        .unwrap_or("");
                    match data_uri_for(&ui, &ui, raw, 8 * 1024 * 1024) {
                        Some(uri) => format!("src=\"{uri}\""),
                        None => c.get(0).map(|m| m.as_str()).unwrap_or("").to_string(),
                    }
                })
                .into_owned()
        })
        .into_owned();

    Ok(html)
}

//! 设备自带 UI 的沙箱宿主（M3）。
//!
//! ## 为什么不能用 iframe
//!
//! Tauri 的 capabilities 是**按窗口/Webview** 授权的，不是按 iframe。
//! init script 会注入子 frame，所以 iframe 里的不可信代码**可能直接拿到 IPC**。
//! `sandbox` 属性只能挡住"访问父页面"，挡不住"调用同源 IPC"。
//!
//! ## 这里怎么做
//!
//! ```text
//! 设备包 ui/index.html
//!        │  由自定义协议 crosshid:// 提供（只映射该设备自己的 ui/ 目录）
//! ┌──────▼──────────────────────────────┐
//! │ 独立 Webview，label = "device-<id>"   │
//! │ 命令只有 dev_caps / dev_get /         │
//! │ dev_set / dev_action                 │
//! └──────────────────────────────────────┘
//! ```
//!
//! 鉴权靠**窗口标签**：`device-*` 窗口只能调 `dev_*`，且目标设备由标签推导，
//! 调用方无法指定别的设备。主窗口的命令反过来拒绝 `device-*` 调用。

use std::path::{Path, PathBuf};

use tauri::http::{Request, Response};

/// 设备窗口的 label 前缀
pub const DEVICE_PREFIX: &str = "device-";

/// 从窗口标签推导设备包 id
pub fn pack_from_label(label: &str) -> Option<&str> {
    label.strip_prefix(DEVICE_PREFIX)
}

/// 自定义协议的 URL 前缀（Windows 与其它平台的写法不同）
pub fn device_base_url() -> String {
    if cfg!(windows) {
        // Windows 上自定义协议映射为 http://<scheme>.localhost
        "http://crosshid.localhost".to_string()
    } else {
        "crosshid://localhost".to_string()
    }
}

pub fn device_url(pack_id: &str, file: &str) -> String {
    format!("{}/device/{}/{}", device_base_url(), pack_id, file)
}

fn mime_of(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// 处理 `crosshid://localhost/device/<pack_id>/<path...>` 请求。
///
/// 只按 **该设备自己的 ui/ 目录** 解析，且拒绝 `..` 越界。
pub fn serve(packs: &[(String, PathBuf)], req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let path = req.uri().path().to_string();
    let mut parts = path.trim_start_matches('/').splitn(3, '/');
    let kind = parts.next().unwrap_or("");
    let pack_id = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("");

    // 只允许 /device/<id>/... 这一种形状
    if kind != "device" || pack_id.is_empty() {
        return not_found("bad path");
    }
    // 路径穿越防护：任何一段是 .. 直接拒绝
    if rest.split('/').any(|seg| seg == "..") {
        return forbidden("path traversal");
    }

    let Some((_, dir)) = packs.iter().find(|(id, _)| id == pack_id) else {
        return not_found("unknown pack");
    };
    let ui_root = dir.join("ui");
    let file = if rest.is_empty() { "index.html" } else { rest };
    let full = ui_root.join(file);

    // 再校验一次规范化后的路径确实在 ui/ 下
    let Ok(canon_root) = ui_root.canonicalize() else {
        return not_found("no ui dir");
    };
    let Ok(canon) = full.canonicalize() else {
        return not_found("file missing");
    };
    if !canon.starts_with(&canon_root) {
        return forbidden("escaped ui dir");
    }

    match std::fs::read(&canon) {
        Ok(body) => Response::builder()
            .status(200)
            .header("Content-Type", mime_of(&canon))
            // 设备 UI 不允许联网、不允许被嵌入
            .header(
                "Content-Security-Policy",
                "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'",
            )
            .body(body)
            .unwrap_or_else(|_| not_found("response build failed")),
        Err(_) => not_found("read failed"),
    }
}

/// 读取设备包 `ui/` 下的一个资源（供悬浮窗 wasm 字节用）。
///
/// 校验与 `serve` 相同：拒绝绝对路径/`..`/冒号，规范化后必须仍在 `ui/` 下。
pub fn asset_bytes(
    packs: &[(String, PathBuf)],
    pack_id: &str,
    rel: &str,
) -> Result<Vec<u8>, String> {
    let raw = rel.trim();
    if raw.is_empty() {
        return Err("asset 路径为空".into());
    }
    let bad_seg = raw
        .split(['/', '\\'])
        .any(|s| s.is_empty() || s == ".." || s == ".");
    if raw.starts_with('/') || raw.starts_with('\\') || raw.contains(':') || bad_seg {
        return Err(format!("非法 asset 路径: {rel}"));
    }

    let (_, dir) = packs
        .iter()
        .find(|(id, _)| id == pack_id)
        .ok_or_else(|| format!("没有设备包 {pack_id}"))?;
    let ui = dir.join("ui");
    let canon_root = ui
        .canonicalize()
        .map_err(|_| format!("设备包没有 ui/ 目录: {}", ui.display()))?;
    let full = ui.join(raw);
    let canon = full
        .canonicalize()
        .map_err(|_| format!("asset 不存在: {rel}"))?;
    if !canon.starts_with(&canon_root) {
        return Err("asset 越出 ui/ 目录".into());
    }
    std::fs::read(&canon).map_err(|e| format!("读取 asset 失败: {e}"))
}

fn not_found(why: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(404)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(why.as_bytes().to_vec())
        .unwrap()
}

fn forbidden(why: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(403)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(why.as_bytes().to_vec())
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_pack(name: &str) -> Vec<(String, PathBuf)> {
        let dir =
            std::env::temp_dir().join(format!("crosshid-asset-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ui/overlay")).unwrap();
        std::fs::write(dir.join("ui/overlay/demo.wasm"), b"\0asm").unwrap();
        std::fs::write(dir.join("device.toml"), b"[pack]\n").unwrap();
        vec![("test.asset".to_string(), dir)]
    }

    #[test]
    fn reads_asset_under_ui() {
        let packs = tmp_pack("ok");
        let bytes = asset_bytes(&packs, "test.asset", "overlay/demo.wasm").unwrap();
        assert_eq!(bytes, b"\0asm");
    }

    #[test]
    fn rejects_traversal() {
        let packs = tmp_pack("traversal");
        assert!(asset_bytes(&packs, "test.asset", "../device.toml").is_err());
        assert!(asset_bytes(&packs, "test.asset", "..\\device.toml").is_err());
        assert!(asset_bytes(&packs, "test.asset", "/etc/passwd").is_err());
    }

    #[test]
    fn rejects_unknown_pack() {
        let packs = tmp_pack("unknown");
        assert!(asset_bytes(&packs, "nope", "overlay/demo.wasm").is_err());
    }
}

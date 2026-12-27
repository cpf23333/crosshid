//! Per-device-pack loopback origin for the device HTML WebView.
//!
//! NSH's WebView supports `html` + `baseUrl` (and `allowOrigin`). Serving a pack's
//! `ui/` from a dedicated `127.0.0.1:<ephemeral port>` origin gives the inline HTML
//! a real base URL, so native relative fetches, dynamic `import()` and
//! `new Worker("relative.js")` work without JS interception. Each pack gets its
//! own port (and so its own origin); requests can only read files inside that
//! pack's `ui/` directory.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const MAX_BODY: usize = 8 * 1024 * 1024;
const MAX_REQUEST: usize = 32 * 1024;

fn servers() -> &'static Mutex<HashMap<String, u16>> {
    static SERVERS: OnceLock<Mutex<HashMap<String, u16>>> = OnceLock::new();
    SERVERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Start (or reuse) the loopback server for `pack_id`, whose `ui/` is under `dir`.
pub fn ensure(pack_id: &str, dir: &str) -> Result<u16, String> {
    let mut map = servers().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(port) = map.get(pack_id) {
        return Ok(*port);
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("绑定设备界面本地端口失败: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取设备界面本地端口失败: {e}"))?
        .port();
    let ui = Path::new(dir).join("ui");
    let pack = pack_id.to_owned();
    std::thread::Builder::new()
        .name(format!("crosshid-device-http-{port}"))
        .spawn(move || accept_loop(listener, ui, pack))
        .map_err(|e| format!("启动设备界面本地服务失败: {e}"))?;
    map.insert(pack_id.to_owned(), port);
    Ok(port)
}

fn accept_loop(listener: TcpListener, ui: PathBuf, pack: String) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        let ui = ui.clone();
        let pack = pack.clone();
        let _ = std::thread::Builder::new()
            .name(format!(
                "crosshid-device-req-{}",
                pack.chars().take(24).collect::<String>()
            ))
            .spawn(move || {
                let _ = serve(stream, &ui);
            });
    }
}

fn serve(mut stream: TcpStream, ui: &Path) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut request = Vec::with_capacity(4096);
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        request.extend_from_slice(&buf[..n]);
        if request.windows(4).any(|w| w == b"\r\n\r\n") || request.len() >= MAX_REQUEST {
            break;
        }
    }
    let head = String::from_utf8_lossy(&request);
    let line = head.lines().next().unwrap_or("");
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    if method != "GET" && method != "HEAD" {
        return respond(
            &mut stream,
            405,
            "text/plain",
            b"Method Not Allowed",
            method == "HEAD",
        );
    }
    let raw_path = target.split(['?', '#']).next().unwrap_or("/");
    let decoded = percent_decode(raw_path.trim_start_matches('/'));
    let rel = if decoded.is_empty() {
        "index.html".to_owned()
    } else {
        decoded
    };
    let Some(file) = super::resolve_ui_file(ui, ui, &rel) else {
        return respond(
            &mut stream,
            404,
            "text/plain",
            b"Not Found",
            method == "HEAD",
        );
    };
    let Ok(bytes) = std::fs::read(&file) else {
        return respond(
            &mut stream,
            500,
            "text/plain",
            b"Read Failed",
            method == "HEAD",
        );
    };
    if bytes.len() > MAX_BODY {
        return respond(
            &mut stream,
            413,
            "text/plain",
            b"Too Large",
            method == "HEAD",
        );
    }
    let mime = super::inline_mime(&file);
    respond(&mut stream, 200, mime, &bytes, method == "HEAD")
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    mime: &str,
    body: &[u8],
    head_only: bool,
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {mime}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !head_only {
        stream.write_all(body)?;
    }
    let _ = stream.flush();
    Ok(())
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn decodes_valid_percent_escapes_and_keeps_bare_percent() {
        assert_eq!(percent_decode("mod.js"), "mod.js");
        assert_eq!(percent_decode("a%20b%2Fc"), "a b/c");
        assert_eq!(percent_decode("bad%ZZ%2"), "bad%ZZ%2");
    }
}

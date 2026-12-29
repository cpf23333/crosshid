//! Per-device-pack loopback origin for the device HTML WebView.
//!
//! NSH's WebView supports `html` + `baseUrl` (and `allowOrigin`). Serving a pack's
//! `ui/` from a dedicated `127.0.0.1:<ephemeral port>` origin gives the inline HTML
//! a real base URL, so native relative fetches, dynamic `import()` and
//! `new Worker("relative.js")` work without JS interception. Each pack gets its
//! own port (and so its own origin); requests can only read files inside that
//! pack's `ui/` directory. The origin is additionally gated by an unguessable
//! per-server path token: callers that do not know the token get 404, so other
//! local processes cannot simply fetch a pack's loopback URL by scanning ports.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const MAX_BODY: usize = 8 * 1024 * 1024;
const MAX_REQUEST: usize = 32 * 1024;

fn servers() -> &'static Mutex<HashMap<String, (u16, String)>> {
    static SERVERS: OnceLock<Mutex<HashMap<String, (u16, String)>>> = OnceLock::new();
    SERVERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn new_access_token() -> String {
    use std::hash::BuildHasher;
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let seed = (now, std::process::id(), seq);
    let a = std::collections::hash_map::RandomState::new().hash_one((seed, 0u8));
    let b = std::collections::hash_map::RandomState::new().hash_one((seed, 1u8));
    format!("{a:016x}{b:016x}")
}

/// Start (or reuse) the loopback server for `pack_id`, whose `ui/` is under `dir`.
/// Returns `(port, access_token)`. Every request path must start with
/// `/<access_token>/`; the token is part of the page's `baseUrl`.
pub fn ensure(pack_id: &str, dir: &str) -> Result<(u16, String), String> {
    let mut map = servers().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = map.get(pack_id) {
        return Ok(existing.clone());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("绑定设备界面本地端口失败: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取设备界面本地端口失败: {e}"))?
        .port();
    let access_token = new_access_token();
    let ui = Path::new(dir).join("ui");
    let pack = pack_id.to_owned();
    let token_for_thread = access_token.clone();
    std::thread::Builder::new()
        .name(format!("crosshid-device-http-{port}"))
        .spawn(move || accept_loop(listener, ui, pack, token_for_thread))
        .map_err(|e| format!("启动设备界面本地服务失败: {e}"))?;
    map.insert(pack_id.to_owned(), (port, access_token.clone()));
    Ok((port, access_token))
}

fn accept_loop(listener: TcpListener, ui: PathBuf, pack: String, access_token: String) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        let ui = ui.clone();
        let pack = pack.clone();
        let access_token = access_token.clone();
        let _ = std::thread::Builder::new()
            .name(format!(
                "crosshid-device-req-{}",
                pack.chars().take(24).collect::<String>()
            ))
            .spawn(move || {
                let _ = serve(stream, &ui, &access_token);
            });
    }
}

fn serve(mut stream: TcpStream, ui: &Path, access_token: &str) -> std::io::Result<()> {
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
    let Some(rel) = route_relative(&decoded, access_token) else {
        return respond(
            &mut stream,
            404,
            "text/plain",
            b"Not Found",
            method == "HEAD",
        );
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

/// Strip the per-server access-token prefix from a decoded request path.
/// Empty path after the token means the pack's `index.html`.
fn route_relative(decoded: &str, access_token: &str) -> Option<String> {
    let prefix = format!("{access_token}/");
    if let Some(rest) = decoded.strip_prefix(&prefix) {
        return Some(if rest.is_empty() {
            "index.html".to_owned()
        } else {
            rest.to_owned()
        });
    }
    if decoded == access_token {
        return Some("index.html".to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{ensure, percent_decode, route_relative};
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn decodes_valid_percent_escapes_and_keeps_bare_percent() {
        assert_eq!(percent_decode("mod.js"), "mod.js");
        assert_eq!(percent_decode("a%20b%2Fc"), "a b/c");
        assert_eq!(percent_decode("bad%ZZ%2"), "bad%ZZ%2");
    }

    #[test]
    fn token_prefix_gates_loopback_paths() {
        let token = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            route_relative(&format!("{token}/index.html"), token).as_deref(),
            Some("index.html")
        );
        assert_eq!(
            route_relative(&format!("{token}/ui/app.js"), token).as_deref(),
            Some("ui/app.js")
        );
        assert_eq!(route_relative(token, token).as_deref(), Some("index.html"));
        assert_eq!(
            route_relative(&format!("{token}/"), token).as_deref(),
            Some("index.html")
        );
        assert_eq!(route_relative("index.html", token), None);
        assert_eq!(route_relative("wrong/index.html", token), None);
        assert_eq!(route_relative("", token), None);
    }

    #[test]
    fn loopback_requires_token_and_serves_pack_ui() {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "crosshid-http-test-{}-{stamp}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("ui")).unwrap();
        std::fs::write(dir.join("ui").join("index.html"), "<html>ok</html>").unwrap();
        let pack_id = format!("test.http-{stamp}-{seq}");
        let (port, token) = ensure(&pack_id, dir.to_str().unwrap()).expect("start loopback");

        let get = |path: &str| {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };

        let ok = get(&format!("/{token}/index.html"));
        assert!(ok.starts_with("HTTP/1.1 200"), "expected 200, got: {ok}");
        assert!(ok.contains("<html>ok</html>"));
        assert!(get("/index.html").starts_with("HTTP/1.1 404"));
        assert!(get(&format!("/{}/index.html", "0".repeat(32))).starts_with("HTTP/1.1 404"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

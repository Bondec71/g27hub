//! Tiny dependency-free HTTP server for the embedded G27 Hub UI and JSON API.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::driver::{self, Shared};

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_CSS: &str = include_str!("../web/app.css");
const APP_JS: &str = include_str!("../web/app.js");

pub fn serve(listener: TcpListener, sh: Arc<Shared>) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let sh = sh.clone();
        thread::spawn(move || {
            let _ = handle_connection(stream, &sh);
        });
    }
}

fn handle_connection(mut stream: TcpStream, sh: &Arc<Shared>) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let Some((method, path, body)) = read_request(&mut stream) else {
        return Ok(());
    };

    let (status, ctype, bytes): (u16, &str, Vec<u8>) = match (method.as_str(), path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => (
            200,
            "text/html; charset=utf-8",
            INDEX_HTML.as_bytes().to_vec(),
        ),
        ("GET", "/app.css") => (200, "text/css; charset=utf-8", APP_CSS.as_bytes().to_vec()),
        ("GET", "/app.js") => (
            200,
            "application/javascript; charset=utf-8",
            APP_JS.as_bytes().to_vec(),
        ),
        ("GET", "/favicon.ico") | ("GET", "/favicon.svg") => (204, "image/x-icon", Vec::new()),
        ("GET", "/api/state") => (
            200,
            "application/json; charset=utf-8",
            serde_json::to_vec(&driver::state_value(sh)).unwrap_or_default(),
        ),
        ("GET", "/api/telemetry") => (
            200,
            "application/json; charset=utf-8",
            serde_json::to_vec(&driver::telemetry_value(sh)).unwrap_or_default(),
        ),
        ("GET", "/api/log") => (
            200,
            "text/plain; charset=utf-8",
            driver::read_log(sh).into_bytes(),
        ),
        ("POST", "/api/action") => {
            let response = handle_action(sh, &body);
            (
                200,
                "application/json; charset=utf-8",
                serde_json::to_vec(&response).unwrap_or_default(),
            )
        }
        ("OPTIONS", _) => (204, "text/plain", Vec::new()),
        _ => (404, "text/plain; charset=utf-8", b"Not found".to_vec()),
    };

    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        reason(status),
        bytes.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&bytes)?;
    let _ = stream.flush();
    Ok(())
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        204 => "No Content",
        404 => "Not Found",
        _ => "OK",
    }
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }
    let header = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let path = target.split('?').next().unwrap_or("/").to_string();

    let mut content_length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    if content_length > 4 * 1024 * 1024 {
        return None;
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);
    Some((method, path, body))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn handle_action(sh: &Arc<Shared>, body: &[u8]) -> Value {
    let req: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => return json!({ "ok": false, "error": "Некорректный JSON запроса" }),
    };
    let action = req.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let value = req.get("value").cloned().unwrap_or(Value::Null);
    if action.is_empty() {
        return json!({ "ok": false, "error": "Не указано действие" });
    }
    match driver::dispatch(sh, action, &value) {
        Ok(message) => json!({
            "ok": true,
            "message": message,
            "state": driver::state_value(sh),
        }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

use crate::core::{Core, ServeError};
use serde_json::json;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type RateLimiter = Arc<Mutex<HashMap<String, (u32, Instant)>>>;
const RATE_LIMIT_MAX: u32 = 10;
const RATE_LIMIT_WINDOW_SECS: u64 = 60;

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn respond<S: Write>(stream: &mut S, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        423 => "Locked",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn fail<S: Write>(stream: &mut S, core: &Core, agent: &str, secret: &str, err: &ServeError) {
    let status_text = format!("{} {}", err.status, err.message);
    // core already logs failures that happen after auth (403, 404); only
    // unauthenticated hits reach here unlogged, so only log those to avoid doubles
    if err.status == 401 {
        core.log_serve_failure(agent, secret, &status_text, err.status);
    }
    respond(stream, err.status, &json!({"error": err.message}).to_string());
}

fn rate_is_limited(limiter: &RateLimiter, source: &str) -> bool {
    let mut map = limiter.lock().unwrap();
    let entry = map.entry(source.to_string()).or_insert((0, Instant::now()));
    if entry.1.elapsed() > Duration::from_secs(RATE_LIMIT_WINDOW_SECS) {
        entry.0 = 0;
        entry.1 = Instant::now();
    }
    entry.0 >= RATE_LIMIT_MAX
}

fn rate_record_failure(limiter: &RateLimiter, source: &str) {
    let mut map = limiter.lock().unwrap();
    let entry = map.entry(source.to_string()).or_insert((0, Instant::now()));
    if entry.1.elapsed() > Duration::from_secs(RATE_LIMIT_WINDOW_SECS) {
        entry.0 = 0;
        entry.1 = Instant::now();
    }
    entry.0 += 1;
}

fn handle<S: Read + Write>(
    mut stream: S,
    core: Arc<Core>,
    hardened: bool,
    port: u16,
    limiter: Option<RateLimiter>,
    source: String,
) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let started = Instant::now();
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 65536 {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let mut lines = text.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    let mut auth = String::new();
    let mut host: Option<String> = None;
    let mut has_origin = false;
    for line in lines {
        if line.is_empty() {
            break;
        }
        let lower = line.to_lowercase();
        if let Some(v) = lower.strip_prefix("authorization:") {
            // value keeps original case for the token itself; the header name
            // match is already case-insensitive via the lowered copy, and
            // Bearer tokens are case-sensitive so re-read from the raw line
            if let Some(colon) = line.find(':') {
                auth = line[colon + 1..].trim().to_string();
            } else {
                let _ = v;
            }
        } else if let Some(v) = lower.strip_prefix("host:") {
            host = Some(v.trim().to_string());
        } else if lower.starts_with("origin:") {
            has_origin = true;
        }
    }
    let token = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")).unwrap_or("").trim().to_string();

    if hardened {
        if has_origin {
            respond(&mut stream, 403, &json!({"error": "origin not allowed"}).to_string());
            return;
        }
        let host_ok = match host.as_deref() {
            Some(h) => h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"),
            None => false,
        };
        if !host_ok {
            respond(&mut stream, 403, &json!({"error": "bad host"}).to_string());
            return;
        }
        if let Some(limiter) = &limiter {
            if rate_is_limited(limiter, &source) {
                respond(&mut stream, 429, &json!({"error": "too many failed attempts"}).to_string());
                return;
            }
        }
        if !core.token_is_valid(&token) {
            if let Some(limiter) = &limiter {
                rate_record_failure(limiter, &source);
            }
            respond(&mut stream, 401, &json!({"error": "invalid token"}).to_string());
            return;
        }
    }

    if method != "GET" {
        respond(&mut stream, 405, &json!({"error": "method not allowed"}).to_string());
        return;
    }

    if path == "/health" {
        let body = json!({
            "status": "ok",
            "vault": if core.serving() { "loaded" } else { "locked" },
            "version": env!("CARGO_PKG_VERSION"),
        });
        respond(&mut stream, 200, &body.to_string());
        return;
    }

    if path == "/v1/secrets" {
        match core.serve_list(&token) {
            Ok(v) => respond(&mut stream, 200, &v.to_string()),
            Err(e) => fail(&mut stream, &core, "unknown", "*", &e),
        }
        return;
    }

    if let Some(name) = path.strip_prefix("/v1/secrets/") {
        let name = url_decode(name);
        // the MCP helper reports the command it is about to run; the daemon
        // checks it against this agent and secret allowlist before serving
        let mut cmd_program: Option<String> = None;
        let mut cmd_args: Vec<String> = Vec::new();
        if let Some((_, query)) = raw_path.split_once('?') {
            for pair in query.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    match url_decode(k).as_str() {
                        "program" => cmd_program = Some(url_decode(v)),
                        "arg" => cmd_args.push(url_decode(v)),
                        _ => {}
                    }
                }
            }
        }
        let command = cmd_program.map(|p| (p, cmd_args));
        let ms = started.elapsed().as_millis() as u64;
        match core.serve_get(&token, &name, ms, command) {
            Ok(v) => respond(&mut stream, 200, &v.to_string()),
            Err(e) => {
                let agent = v_agent_label(&core, &token);
                fail(&mut stream, &core, &agent, &name, &e);
            }
        }
        return;
    }

    respond(&mut stream, 404, &json!({"error": "not found"}).to_string());
}

fn v_agent_label(core: &Core, token: &str) -> String {
    // best effort label for the log; serve_get already recorded successes,
    // this is only used when it failed after auth, so fall back to unknown
    let _ = (core, token);
    "unknown".to_string()
}

pub fn run(core: Arc<Core>, port: u16, shutdown: Arc<AtomicBool>) {
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("latch: cannot bind 127.0.0.1:{port}: {e}");
            return;
        }
    };
    listener.set_nonblocking(true).ok();
    let limiter: RateLimiter = Arc::new(Mutex::new(HashMap::new()));
    eprintln!("latch: serving on 127.0.0.1:{port}");
    loop {
        if shutdown.load(Ordering::Relaxed) {
            eprintln!("latch: listener on {port} stopped");
            return;
        }
        match listener.accept() {
            Ok((stream, peer)) => {
                let core = core.clone();
                let limiter = limiter.clone();
                let source = peer.ip().to_string();
                std::thread::spawn(move || handle(stream, core, true, port, Some(limiter), source));
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(80));
            }
        }
    }
}

pub fn run_unix(core: Arc<Core>, path: std::path::PathBuf, shutdown: Arc<AtomicBool>) {
    use std::os::unix::fs::PermissionsExt as _;
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            eprintln!("latch: cannot create socket dir {}", parent.display());
            return;
        }
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    }
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("latch: cannot bind socket {}: {e}", path.display());
            return;
        }
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    listener.set_nonblocking(true).ok();
    eprintln!("latch: serving agent socket at {}", path.display());
    loop {
        if shutdown.load(Ordering::Relaxed) {
            eprintln!("latch: socket listener stopped");
            let _ = std::fs::remove_file(&path);
            return;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let core = core.clone();
                std::thread::spawn(move || handle(stream, core, false, 0, None, String::new()));
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(80));
            }
        }
    }
}

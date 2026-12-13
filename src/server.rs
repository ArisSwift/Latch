use crate::core::{Core, ServeError};
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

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

fn respond(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        423 => "Locked",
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

fn fail(stream: &mut TcpStream, core: &Core, agent: &str, secret: &str, err: &ServeError) {
    let status_text = format!("{} {}", err.status, err.message);
    // core already logs failures that happen after auth (403, 404); only
    // unauthenticated hits reach here unlogged, so only log those to avoid doubles
    if err.status == 401 {
        core.log_serve_failure(agent, secret, &status_text, err.status);
    }
    respond(stream, err.status, &json!({"error": err.message}).to_string());
}

fn handle(mut stream: TcpStream, core: Arc<Core>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let started = std::time::Instant::now();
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
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some(v) = line.to_lowercase().strip_prefix("authorization:") {
            auth = v.trim().to_string();
        }
    }
    let token = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")).unwrap_or("").trim().to_string();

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
    eprintln!("latch: serving on 127.0.0.1:{port}");
    loop {
        if shutdown.load(Ordering::Relaxed) {
            eprintln!("latch: listener on {port} stopped");
            return;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let core = core.clone();
                std::thread::spawn(move || handle(stream, core));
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

use crate::core::{credential_path, data_dir, scrub_secret_forms};
#[cfg(unix)]
use crate::core::socket_path;
#[cfg(windows)]
use crate::core::read_port;
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::time::Duration;

fn tool_text(text: String, is_error: bool) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": is_error,
    })
}

fn valid_env_var(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn default_env_var(secret_name: &str) -> String {
    let cleaned: String = secret_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_uppercase() } else { '_' })
        .collect();
    if cleaned.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
        format!("_{cleaned}")
    } else if cleaned.is_empty() {
        "LATCH_SECRET".to_string()
    } else {
        cleaned
    }
}

const MAX_OUTPUT_BYTES: usize = 64 * 1024;
const COMMAND_TIMEOUT_SECS: u64 = 30;

fn child_path() -> String {
    #[cfg(target_os = "windows")]
    {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        format!("{root}\\System32;{root};{root}\\System32\\WindowsPowerShell\\v1.0")
    }
    #[cfg(target_os = "macos")]
    {
        "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".to_string()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "/usr/local/bin:/usr/bin:/bin".to_string()
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        String::new()
    }
}

fn url_encode_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn read_capped(mut pipe: impl Read + Send + 'static, cap: usize) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut truncated = false;
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len() < cap {
                        let take = (cap - buf.len()).min(n);
                        buf.extend_from_slice(&chunk[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(_) => break,
            }
        }
        (buf, truncated)
    })
}

struct McpClient {
    // re-read on every call so a token rotation in Latch takes effect in this
    // already-running session without restarting the agent client
    credential_path: std::path::PathBuf,
    #[cfg(unix)]
    socket_path: std::path::PathBuf,
    #[cfg(windows)]
    port: u16,
}

impl McpClient {
    fn token(&self) -> Result<String, String> {
        std::fs::read_to_string(&self.credential_path)
            .map(|t| t.trim().to_string())
            .map_err(|_| "latch credential missing; reconnect this agent in Latch".to_string())
    }

    fn call(&self, path: &str) -> Result<String, String> {
        let token = self.token()?;
        #[cfg(unix)]
        let raw = {
            // agent traffic rides the private Unix socket in the data dir, never
            // the TCP port a website could reach
            let mut stream = std::os::unix::net::UnixStream::connect(&self.socket_path).map_err(|e| {
                format!("cannot reach latch socket {} ({e})", self.socket_path.display())
            })?;
            let request = format!(
                "GET /v1/secrets{path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
            );
            stream
                .write_all(request.as_bytes())
                .map_err(|e| format!("write to latch socket failed: {e}"))?;
            let mut raw = String::new();
            stream
                .read_to_string(&mut raw)
                .map_err(|e| format!("read from latch socket failed: {e}"))?;
            raw
        };
        #[cfg(windows)]
        let raw = {
            // Windows has no Unix socket in std: use the hardened loopback TCP
            // endpoint, which demands this agent's token on every request
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).map_err(|e| {
                format!("cannot reach latch endpoint 127.0.0.1:{} ({e})", self.port)
            })?;
            let request = format!(
                "GET /v1/secrets{path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n",
                self.port
            );
            stream
                .write_all(request.as_bytes())
                .map_err(|e| format!("write to latch endpoint failed: {e}"))?;
            let mut raw = String::new();
            stream
                .read_to_string(&mut raw)
                .map_err(|e| format!("read from latch endpoint failed: {e}"))?;
            raw
        };
        let mut parts = raw.splitn(2, "\r\n\r\n");
        let head = parts.next().unwrap_or("");
        let body = parts.next().unwrap_or("").to_string();
        let status: u16 = head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if status == 200 {
            return Ok(body);
        }
        // surface the daemon's own error wording (names and codes only, never values)
        if let Ok(parsed) = serde_json::from_str::<Value>(&body) {
            if let Some(msg) = parsed.get("error").and_then(|v| v.as_str()) {
                return Err(msg.to_string());
            }
        }
        Err(match status {
            423 => "latch vault is locked; ask Aris to unlock it, then retry".to_string(),
            403 => "latch denied this: the agent token is paused or may not read that secret".to_string(),
            401 => "latch rejected the agent token; it may have been rotated, ask Aris to reconnect".to_string(),
            404 => "latch has no secret with that name".to_string(),
            other => format!("latch returned {other}"),
        })
    }

    fn tools_list(&self) -> Value {
        json!({
            "tools": [
                {
                    "name": "list_secrets",
                    "description": "List the secrets this agent is allowed to read, with names only. Values are never included.",
                    "inputSchema": {"type": "object", "properties": {}}
                },
                {
                    "name": "run_with_secret",
                    "description": "Run a command with one secret injected into an environment variable. The secret value is never returned to the agent; if the command prints it, the value is redacted from the output. Use this whenever a task needs a key, instead of asking for the value itself.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string", "description": "Secret name, exactly as shown by list_secrets"},
                            "command": {"type": "array", "items": {"type": "string"}, "description": "Command argv, for example [\"python3\", \"script.py\"] or [\"sh\", \"-c\", \"curl -H X-Key: $OPENAI_API_KEY ...\"]"},
                            "env_var": {"type": "string", "description": "Environment variable to fill, defaults to the secret name"}
                        },
                        "required": ["name", "command"]
                    }
                }
            ]
        })
    }

    fn fetch_secret_value(&self, secret_name: &str, program: &str, args: &[String]) -> Result<String, String> {
        let encoded = secret_name.replace('%', "%25").replace(' ', "%20").replace('#', "%23");
        let mut path = format!("/{encoded}?program={}", url_encode_component(program));
        for arg in args {
            path.push_str(&format!("&arg={}", url_encode_component(arg)));
        }
        let body = self.call(&path)?;
        let parsed: Value = serde_json::from_str(&body).map_err(|_| "latch returned an unreadable response".to_string())?;
        parsed
            .get("value")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| "latch response had no value".to_string())
    }

    fn run_with_secret(&self, args: &Value) -> Value {
        let secret_name = args.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
        if secret_name.is_empty() {
            return tool_text(json!({"error": "name argument required"}).to_string(), true);
        }
        let command: Vec<String> = args
            .get("command")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        if command.is_empty() {
            return tool_text(json!({"error": "command argument required as an argv array"}).to_string(), true);
        }
        let env_var = args
            .get("env_var")
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
            .map(|v| v.to_string())
            .unwrap_or_else(|| default_env_var(secret_name));
        if !valid_env_var(&env_var) {
            return tool_text(json!({"error": format!("invalid env_var '{env_var}'")}).to_string(), true);
        }

        let secret = match self.fetch_secret_value(secret_name, &command[0], &command[1..]) {
            Ok(v) => v,
            Err(e) => return tool_text(json!({"error": e}).to_string(), true),
        };

        // argv executed directly, never through a shell, in a clean
        // environment: only PATH and the one requested secret are present
        let mut child = match std::process::Command::new(&command[0])
            .args(&command[1..])
            .env_clear()
            .env("PATH", child_path())
            .env(&env_var, &secret)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                return tool_text(
                    json!({"error": format!("could not run command: {e}")}).to_string(),
                    true,
                )
            }
        };
        let out_thread = read_capped(child.stdout.take().unwrap(), MAX_OUTPUT_BYTES);
        let err_thread = read_capped(child.stderr.take().unwrap(), MAX_OUTPUT_BYTES);
        let deadline = std::time::Instant::now() + Duration::from_secs(COMMAND_TIMEOUT_SECS);
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        timed_out = true;
                        let _ = child.kill();
                        break child.wait().ok();
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break None,
            }
        };
        let (stdout_bytes, out_trunc) = out_thread.join().unwrap_or_default();
        let (stderr_bytes, err_trunc) = err_thread.join().unwrap_or_default();
        let truncated = out_trunc || err_trunc;
        let mut stdout_text = String::from_utf8_lossy(&stdout_bytes).to_string();
        let mut stderr_text = String::from_utf8_lossy(&stderr_bytes).to_string();
        if out_trunc {
            stdout_text.push_str("\n[output truncated]");
        }
        if err_trunc {
            stderr_text.push_str("\n[output truncated]");
        }
        let exit_code = status.and_then(|s| s.code());
        // one combined buffer, scrubbed whole before anything returns, so a
        // value split across streams or lines is still caught
        let combined = format!("{stdout_text}{stderr_text}");
        let scrubbed = scrub_secret_forms(&combined, &secret);
        let result = json!({
            "secret": secret_name,
            "env_var": env_var,
            "exit_code": exit_code,
            "timed_out": timed_out,
            "truncated": truncated,
            "output": scrubbed.clone(),
            "stdout": scrubbed,
            "stderr": "",
        });
        tool_text(result.to_string(), timed_out || exit_code != Some(0))
    }

    fn tools_call(&self, params: &Value) -> Value {
        let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        match name {
            "list_secrets" => match self.call("") {
                Ok(body) => tool_text(body, false),
                Err(e) => tool_text(json!({"error": e}).to_string(), true),
            },
            "run_with_secret" => self.run_with_secret(&args),
            "get_secret" => tool_text(
                json!({"error": "get_secret is disabled because secret values must never enter the agent's context. Use run_with_secret instead: it injects the value into the command environment and returns only redacted output."}).to_string(),
                true,
            ),
            _ => tool_text(json!({"error": format!("unknown tool {name}")}).to_string(), true),
        }
    }
}

pub fn run_stdio(agent: String) -> i32 {
    let dir = data_dir();
    let cred_path = credential_path(&dir, &agent);
    if std::fs::read_to_string(&cred_path).is_err() {
        eprintln!("latch-mcp: no credential for agent '{agent}' at {}. Connect the agent in Latch first.", cred_path.display());
        return 1;
    }
    let client = McpClient {
        credential_path: cred_path,
        #[cfg(unix)]
        socket_path: socket_path(&dir),
        #[cfg(windows)]
        port: read_port(&dir),
    };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
        let Some(id) = id else {
            // notification: no response
            continue;
        };
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => Ok(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "latch", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Latch is Aris's personal secret vault. Use list_secrets to see which secret names this agent may read, then run_with_secret with an exact name and a command argv to use a key without ever seeing its value. The value is injected only into that command's environment and is redacted from all output. Never ask for a secret value itself."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(client.tools_list()),
            "tools/call" => Ok(client.tools_call(&params)),
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        let response = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, msg)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}}),
        };
        if writeln!(stdout, "{response}").is_err() {
            break;
        }
        let _ = stdout.flush();
    }
    0
}

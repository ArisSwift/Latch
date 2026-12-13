use crate::core::{credential_path, data_dir, read_port};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::time::Duration;

fn tool_text(text: String, is_error: bool) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": is_error,
    })
}

struct McpClient {
    // re-read on every call so a token rotation in Latch takes effect in this
    // already-running session without restarting the agent client
    credential_path: std::path::PathBuf,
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
        let url = format!("http://127.0.0.1:{}/v1/secrets{}", self.port, path);
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(10)))
                .build(),
        );
        let resp = agent
            .get(&url)
            .header("Authorization", format!("Bearer {}", token))
            .call();
        match resp {
            Ok(mut r) => {
                let body = r.body_mut().read_to_string().map_err(|e| format!("read failed: {e}"))?;
                Ok(body)
            }
            Err(ureq::Error::StatusCode(code)) => Err(match code {
                423 => "latch vault is locked; ask Aris to unlock it, then retry".to_string(),
                403 => "latch denied this: the agent token is paused or may not read that secret".to_string(),
                401 => "latch rejected the agent token; it may have been rotated, ask Aris to reconnect".to_string(),
                404 => "latch has no secret with that name".to_string(),
                other => format!("latch returned {other}"),
            }),
            Err(e) => Err(format!("cannot reach latch at 127.0.0.1:{} ({})", self.port, e)),
        }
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
                    "name": "get_secret",
                    "description": "Fetch one secret value by name. Only works for secrets this agent is allowed to read. The result is a JSON object with key and value fields.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string", "description": "Secret name, exactly as shown by list_secrets"}
                        },
                        "required": ["name"]
                    }
                }
            ]
        })
    }

    fn tools_call(&self, params: &Value) -> Value {
        let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        match name {
            "list_secrets" => match self.call("") {
                Ok(body) => tool_text(body, false),
                Err(e) => tool_text(json!({"error": e}).to_string(), true),
            },
            "get_secret" => {
                let secret = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if secret.is_empty() {
                    return tool_text(json!({"error": "name argument required"}).to_string(), true);
                }
                let encoded = secret.replace('%', "%25").replace(' ', "%20").replace('#', "%23");
                match self.call(&format!("/{encoded}")) {
                    Ok(body) => tool_text(body, false),
                    Err(e) => tool_text(json!({"error": e}).to_string(), true),
                }
            }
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
    let client = McpClient { credential_path: cred_path, port: read_port(&dir) };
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
                "instructions": "Latch is Aris's personal secret vault. Use list_secrets to see which secret names this agent may read, then get_secret with an exact name to fetch a value. Secret values are sensitive: use them only for the task at hand and never repeat them back in chat."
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

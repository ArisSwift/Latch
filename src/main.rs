mod core;
mod mcp;
mod server;
mod tray;

use core::Core;
use gtk4::prelude::*;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use webkit6::prelude::*;

const LOGIN_HTML: &str = include_str!("../web/login.html");
const SECRETS_HTML: &str = include_str!("../web/secrets.html");
const AGENTS_HTML: &str = include_str!("../web/agents.html");
const SETTINGS_HTML: &str = include_str!("../web/settings.html");
const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_CSS: &str = include_str!("../web/app.css");
const APP_JS: &str = include_str!("../web/app.js");
const LATCH_ICON: &[u8] = include_bytes!("../assets/latch.png");

static BACKGROUND: AtomicBool = AtomicBool::new(false);

struct ServerCtl {
    flag: Arc<AtomicBool>,
    unix_flag: Arc<AtomicBool>,
    port: u16,
}

fn start_server(core: Arc<Core>, port: u16) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let f = flag.clone();
    std::thread::spawn(move || server::run(core, port, f));
    flag
}

fn start_unix_server(core: Arc<Core>) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let f = flag.clone();
    let path = core::socket_path(core.dir());
    std::thread::spawn(move || server::run_unix(core, path, f));
    flag
}

fn restart_server(ctl: &Arc<Mutex<ServerCtl>>, core: Arc<Core>, new_port: u16) {
    {
        let guard = ctl.lock().unwrap();
        guard.flag.store(true, Ordering::Relaxed);
        guard.unix_flag.store(true, Ordering::Relaxed);
    }
    let ctl2 = ctl.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let flag = start_server(core.clone(), new_port);
        let unix_flag = start_unix_server(core.clone());
        let mut guard = ctl2.lock().unwrap();
        guard.flag = flag;
        guard.unix_flag = unix_flag;
        guard.port = new_port;
    });
}

fn eval_result(view: &webkit6::WebView, id: i64, ok: bool, payload: &Value) {
    let payload_string = payload.to_string();
    let js = format!(
        "window.__latchResult({}, {}, {})",
        id,
        if ok { "true" } else { "false" },
        serde_json::to_string(&payload_string).unwrap_or_else(|_| "\"{}\"".to_string())
    );
    view.evaluate_javascript(&js, None, None, None::<&gtk4::gio::Cancellable>, |_| {});
}

fn handle_window_action(win: &gtk4::ApplicationWindow, action: &str, _payload: &Value) {
    match action {
        "windowMinimize" => win.minimize(),
        "windowClose" => win.set_visible(false),
        "toggleMaximize" => {
            if win.is_maximized() {
                win.unmaximize();
            } else {
                win.maximize();
            }
        }
        _ => {}
    }
}

fn build_window(
    app: &gtk4::Application,
    core: Arc<Core>,
    tray_rx: std::sync::mpsc::Receiver<String>,
    webhook_rx: std::sync::mpsc::Receiver<(i64, bool, Value)>,
    webhook_tx: std::sync::mpsc::Sender<(i64, bool, Value)>,
    ctl: Arc<Mutex<ServerCtl>>,
) {
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Latch")
        .decorated(false)
        .default_width(1180)
        .default_height(800)
        .build();

    let context = webkit6::WebContext::new();
    if let Some(manager) = context.security_manager() {
        manager.register_uri_scheme_as_secure("latch");
        manager.register_uri_scheme_as_cors_enabled("latch");
    }
    context.register_uri_scheme("latch", move |request: &webkit6::URISchemeRequest| {
        let uri = request.uri().map(|u| u.to_string()).unwrap_or_default();
        let file = uri
            .strip_prefix("latch://app/")
            .or_else(|| uri.strip_prefix("latch://app"))
            .unwrap_or("")
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_string();
        let (bytes, kind): (&[u8], Option<&str>) = match file.as_str() {
            "login.html" | "" => (LOGIN_HTML.as_bytes(), Some("text/html")),
            "secrets.html" => (SECRETS_HTML.as_bytes(), Some("text/html")),
            "agents.html" => (AGENTS_HTML.as_bytes(), Some("text/html")),
            "settings.html" => (SETTINGS_HTML.as_bytes(), Some("text/html")),
            "index.html" => (INDEX_HTML.as_bytes(), Some("text/html")),
            "app.css" => (APP_CSS.as_bytes(), Some("text/css")),
            "app.js" => (APP_JS.as_bytes(), Some("text/javascript")),
            _ => (&[][..], None),
        };
        let stream = gtk4::gio::MemoryInputStream::from_bytes(&gtk4::glib::Bytes::from_static(bytes));
        let response = webkit6::URISchemeResponse::new(&stream, bytes.len() as i64);
        if let Some(kind) = kind {
            response.set_content_type(kind);
        } else {
            response.set_status(404, None);
        }
        let headers =
            webkit6::soup::MessageHeaders::new(webkit6::soup::MessageHeadersType::Response);
        headers.append("Cache-Control", "no-store");
        headers.append(
            "Content-Security-Policy",
            "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'",
        );
        response.set_http_headers(headers);
        request.finish_with_response(&response);
    });

    let content = webkit6::UserContentManager::new();
    content.register_script_message_handler("latch", None);

    let webview = webkit6::WebView::builder()
        .web_context(&context)
        .user_content_manager(&content)
        .build();
    {
        let view = webview.clone();
        let win2 = window.clone();
        let core2 = core.clone();
        let ctl2 = ctl.clone();
        content.connect_script_message_received(Some("latch"), move |_, value| {
            let raw = value.to_str().to_string();
            let Ok(message) = serde_json::from_str::<Value>(&raw) else {
                return;
            };
            let id = message.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            let action = message.get("action").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let payload = message.get("payload").cloned().unwrap_or_else(|| json!({}));

            if matches!(action.as_str(), "windowMinimize" | "windowClose" | "toggleMaximize") {
                handle_window_action(&win2, &action, &payload);
                eval_result(&view, id, true, &json!({"ok": true}));
                return;
            }

            if action == "testWebhook" {
                let core3 = core2.clone();
                let tx = webhook_tx.clone();
                std::thread::spawn(move || {
                    let (ok, result) = match core3.handle_action(&action, &payload) {
                        Ok(v) => (true, v),
                        Err(e) => (false, json!({"error": e})),
                    };
                    let _ = tx.send((id, ok, result));
                });
                return;
            }

            let (ok, result) = match core2.handle_action(&action, &payload) {
                Ok(v) => (true, v),
                Err(e) => (false, json!({"error": e})),
            };
            if ok && action == "restartListener" {
                let new_port = core2.port();
                restart_server(&ctl2, core2.clone(), new_port);
            }
            eval_result(&view, id, ok, &result);
        });
    }

    window.set_child(Some(&webview));
    window.connect_close_request(|window| {
        window.set_visible(false);
        gtk4::glib::Propagation::Stop
    });

    let initial = if !core.exists() || core.ui_locked() {
        "latch://app/login.html"
    } else {
        "latch://app/secrets.html"
    };
    webview.load_uri(initial);

    // tray notes arrive here: present the window, load a page, or quit
    {
        use std::cell::RefCell;
        use std::rc::Rc;
        let rx = Rc::new(RefCell::new(tray_rx));
        let wh_rx = Rc::new(RefCell::new(webhook_rx));
        let win2 = window.clone();
        let view2 = webview.clone();
        let app2 = app.clone();
        let core_poll = core.clone();
        let seen_pending = Rc::new(RefCell::new(std::collections::HashSet::<String>::new()));
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
            {
                let pendings = core_poll.pending_approvals();
                let ids: Vec<String> = pendings
                    .iter()
                    .filter_map(|p| p.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
                    .collect();
                let mut seen = seen_pending.borrow_mut();
                let changed = ids.len() != seen.len() || ids.iter().any(|i| !seen.contains(i));
                if changed {
                    for p in &pendings {
                        let pid = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        if !seen.contains(pid) {
                            let agent = p.get("agent").and_then(|v| v.as_str()).unwrap_or("an agent");
                            let secret = p.get("secret").and_then(|v| v.as_str()).unwrap_or("a secret");
                            let n = gtk4::gio::Notification::new("Latch approval needed");
                            n.set_body(Some(&format!("{agent} wants to use {secret}")));
                            n.set_priority(gtk4::gio::NotificationPriority::Urgent);
                            let target = gtk4::glib::Variant::from(pid);
                            n.add_button_with_target_value("Approve once", "app.approve-once", Some(&target));
                            n.add_button_with_target_value("Approve always", "app.approve-always", Some(&target));
                            n.add_button_with_target_value("Deny", "app.deny-pending", Some(&target));
                            app2.send_notification(Some(&format!("latch-approval-{pid}")), &n);
                        }
                    }
                    *seen = ids.into_iter().collect();
                    drop(seen);
                    view2.evaluate_javascript(
                        "window.__latchPendingChanged && window.__latchPendingChanged()",
                        None,
                        None,
                        None::<&gtk4::gio::Cancellable>,
                        |_| {},
                    );
                }
            }
            loop {
                match wh_rx.borrow().try_recv() {
                    Ok((id, ok, result)) => eval_result(&view2, id, ok, &result),
                    Err(_) => break,
                }
            }
            loop {
                match rx.borrow().try_recv() {
                    Ok(msg) => {
                        if msg == "quit" {
                            app2.quit();
                            return gtk4::glib::ControlFlow::Break;
                        }
                        if let Some(page) = msg.strip_prefix("present:") {
                            win2.present();
                            view2.load_uri(page);
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        return gtk4::glib::ControlFlow::Break
                    }
                }
            }
            gtk4::glib::ControlFlow::Continue
        });
    }

    if !BACKGROUND.load(Ordering::Relaxed) {
        window.present();
    }
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    let mut iter = args.iter();
    while let Some(a) = iter.next() {
        if a == flag {
            return iter.next().cloned();
        }
        if let Some(v) = a.strip_prefix(&format!("{flag}=")) {
            return Some(v.to_string());
        }
    }
    None
}

fn cli_init(core: &Core) -> i32 {
    let password = match std::env::var("LATCH_PASSWORD") {
        Ok(p) if !p.is_empty() => p,
        _ => {
            eprintln!("latch init: set LATCH_PASSWORD in the environment first");
            return 1;
        }
    };
    match core.setup(&password) {
        Ok(()) => {
            println!("vault created at {}", core.dir().display());
            0
        }
        Err(e) => {
            eprintln!("latch init: {e}");
            1
        }
    }
}

fn cli_secret_set(core: &Core, args: &[String]) -> i32 {
    let name = match args.get(2) {
        Some(n) => n.clone(),
        None => {
            eprintln!("usage: latch secret set NAME  (value from LATCH_SECRET_VALUE)");
            return 1;
        }
    };
    let value = match std::env::var("LATCH_SECRET_VALUE") {
        Ok(v) if !v.is_empty() => v,
        _ => {
            eprintln!("latch secret set: set LATCH_SECRET_VALUE first");
            return 1;
        }
    };
    let group = std::env::var("LATCH_SECRET_GROUP").unwrap_or_else(|_| "apps".to_string());
    core.force_unlock_ui_for_cli();
    match core.add_secret(&name, &value, &group) {
        Ok(_) => {
            println!("saved {name}");
            0
        }
        Err(e) => {
            eprintln!("latch secret set: {e}");
            1
        }
    }
}

fn cli_backup(core: &Core, args: &[String]) -> i32 {
    let path = match args.get(1) {
        Some(p) => p.clone(),
        None => {
            eprintln!("usage: latch backup PATH");
            return 1;
        }
    };
    match core.backup_to(std::path::Path::new(&path)) {
        Ok(written) => {
            println!(
                "backed up vault to {} (keystore and keyring are not included; unlock with your master password after restoring)",
                written.display()
            );
            0
        }
        Err(e) => {
            eprintln!("latch backup: {e}");
            1
        }
    }
}

fn cli_restore(core: &Core, args: &[String]) -> i32 {
    use std::io::Write as _;
    let path = match args.get(1) {
        Some(p) => p.clone(),
        None => {
            eprintln!("usage: latch restore PATH");
            return 1;
        }
    };
    print!("Restore vault from {path}? Any current vault is first copied to vault.enc.bak in the data dir. Type yes to continue: ");
    let _ = std::io::stdout().flush();
    use std::io::BufRead as _;
    let mut answer = String::new();
    let mut stdin = std::io::stdin().lock();
    if stdin.read_line(&mut answer).is_err() {
        eprintln!("latch restore: could not read confirmation");
        return 1;
    }
    let answer = answer.trim().to_ascii_lowercase();
    if answer != "yes" && answer != "y" {
        println!("restore cancelled");
        return 1;
    }
    match core.restore_from(std::path::Path::new(&path), true) {
        Ok(()) => {
            println!("restored vault from {path}; unlock it with your master password");
            0
        }
        Err(e) => {
            eprintln!("latch restore: {e}");
            1
        }
    }
}

fn cli_unlock(core: &Core) -> i32 {
    let password = match std::env::var("LATCH_PASSWORD") {
        Ok(p) if !p.is_empty() => p,
        _ => {
            eprintln!("latch unlock: set LATCH_PASSWORD in the environment first");
            return 1;
        }
    };
    match core.unlock(&password) {
        Ok(()) => {
            println!("vault unlocked");
            0
        }
        Err(e) => {
            eprintln!("latch unlock: {e}");
            1
        }
    }
}

fn cli_secret_list(core: &Core) -> i32 {
    core.force_unlock_ui_for_cli();
    let state = core.snapshot();
    match state.get("secrets").and_then(|v| v.as_array()) {
        Some(list) => {
            for s in list {
                println!(
                    "{} {} hits={}",
                    s.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                    s.get("masked").and_then(|v| v.as_str()).unwrap_or(""),
                    s.get("hits").and_then(|v| v.as_u64()).unwrap_or(0)
                );
            }
            0
        }
        None => {
            eprintln!("latch secret list: vault not serving");
            1
        }
    }
}

fn split_cmdline(s: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                current.push(c);
            }
        } else if in_double {
            if c == '"' {
                in_double = false;
            } else if c == '\\' {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            } else {
                current.push(c);
            }
        } else if c == '\'' {
            in_single = true;
            has_token = true;
        } else if c == '"' {
            in_double = true;
            has_token = true;
        } else if c == '\\' {
            if let Some(next) = chars.next() {
                current.push(next);
                has_token = true;
            }
        } else if c.is_whitespace() {
            if has_token || !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
                has_token = false;
            }
        } else {
            current.push(c);
            has_token = true;
        }
    }
    if has_token || !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn cli_secret_allow(core: &Core, args: &[String]) -> i32 {
    let name = match args.get(2) {
        Some(n) => n.clone(),
        None => {
            eprintln!("usage: latch secret allow NAME --agent A --cmd \"curl https://api.example.com/*\" [--host URLPREFIX]");
            return 1;
        }
    };
    let agent = arg_value(args, "--agent").unwrap_or_default();
    let cmd = arg_value(args, "--cmd").unwrap_or_default();
    let host = arg_value(args, "--host");
    if agent.is_empty() || cmd.trim().is_empty() {
        eprintln!("usage: latch secret allow NAME --agent A --cmd \"...\" [--host URLPREFIX]");
        return 1;
    }
    let tokens = split_cmdline(&cmd);
    if tokens.is_empty() {
        eprintln!("latch secret allow: empty command");
        return 1;
    }
    let rule = crate::core::CommandRule {
        secret: name.clone(),
        program: tokens[0].clone(),
        args: tokens[1..].to_vec(),
        host,
    };
    core.force_unlock_ui_for_cli();
    match core.add_command_rule(&agent, rule) {
        Ok(()) => {
            println!("allowed {} to run {} with {name}", tokens[0], agent);
            0
        }
        Err(e) => {
            eprintln!("latch secret allow: {e}");
            1
        }
    }
}

fn cli_secret_rules(core: &Core, args: &[String]) -> i32 {
    let name = match args.get(2) {
        Some(n) => n.clone(),
        None => {
            eprintln!("usage: latch secret rules NAME --agent A");
            return 1;
        }
    };
    let agent = arg_value(args, "--agent").unwrap_or_default();
    if agent.is_empty() {
        eprintln!("usage: latch secret rules NAME --agent A");
        return 1;
    }
    core.force_unlock_ui_for_cli();
    match core.list_command_rules(&agent, &name) {
        Ok(rules) => {
            if rules.is_empty() {
                println!("no commands allowed for {agent} with {name}");
            }
            for r in rules {
                let mut line = r.program.clone();
                if !r.args.is_empty() {
                    line.push(' ');
                    line.push_str(&r.args.join(" "));
                }
                if let Some(host) = &r.host {
                    line.push_str(&format!(" host={host}"));
                }
                println!("{}: {}", r.secret, line);
            }
            0
        }
        Err(e) => {
            eprintln!("latch secret rules: {e}");
            1
        }
    }
}

fn cli_agent_create(core: &Core, args: &[String]) -> i32 {
    let name = match args.get(2) {
        Some(n) => n.clone(),
        None => {
            eprintln!("usage: latch agent create NAME --secrets A,B [--role TEXT]");
            return 1;
        }
    };
    let secrets = arg_value(args, "--secrets").unwrap_or_default();
    let scopes: Vec<String> = secrets.split(',').map(|s| s.trim().to_uppercase()).filter(|s| !s.is_empty()).collect();
    let role = arg_value(args, "--role").unwrap_or_default();
    core.force_unlock_ui_for_cli();
    match core.create_agent(&name, &role, scopes, Vec::new()) {
        Ok(_) => {
            println!("agent {name} created, credential stored for the latch-mcp helper");
            0
        }
        Err(e) => {
            eprintln!("latch agent create: {e}");
            1
        }
    }
}

fn cli_agent_action(core: &Core, args: &[String], action: &str) -> i32 {
    let agent_name = match args.get(2) {
        Some(n) => n.clone(),
        None => {
            eprintln!("usage: latch agent {action} NAME");
            return 1;
        }
    };
    core.force_unlock_ui_for_cli();
    let state = core.snapshot();
    let id = state
        .get("agents")
        .and_then(|a| a.as_array())
        .and_then(|list| list.iter().find(|a| a.get("name").and_then(|n| n.as_str()) == Some(agent_name.as_str())))
        .and_then(|a| a.get("id").and_then(|i| i.as_str()).map(|s| s.to_string()));
    let Some(id) = id else {
        eprintln!("latch agent {action}: no agent named {agent_name}");
        return 1;
    };
    match core.agent_action(&id, action) {
        Ok(_) => {
            println!("agent {agent_name}: {action} done");
            0
        }
        Err(e) => {
            eprintln!("latch agent {action}: {e}");
            1
        }
    }
}

fn cli_agent_token(core: &Core, args: &[String]) -> i32 {
    let agent_name = match args.get(2) {
        Some(n) => n.clone(),
        None => {
            eprintln!("usage: latch agent token NAME");
            return 1;
        }
    };
    core.force_unlock_ui_for_cli();
    let state = core.snapshot();
    let id = state
        .get("agents")
        .and_then(|a| a.as_array())
        .and_then(|list| list.iter().find(|a| a.get("name").and_then(|n| n.as_str()) == Some(agent_name.as_str())))
        .and_then(|a| a.get("id").and_then(|i| i.as_str()).map(|s| s.to_string()));
    let Some(id) = id else {
        eprintln!("latch agent token: no agent named {agent_name}");
        return 1;
    };
    match core.reveal_token(&id) {
        Ok(v) => {
            println!("{}", v.get("token").and_then(|t| t.as_str()).unwrap_or(""));
            0
        }
        Err(e) => {
            eprintln!("latch agent token: {e}");
            1
        }
    }
}

fn cli_connect(core: &Core, args: &[String]) -> i32 {
    let agent_name = arg_value(args, "--agent").unwrap_or_default();
    let client = arg_value(args, "--client").unwrap_or_else(|| "OpenCode".to_string());
    core.force_unlock_ui_for_cli();
    let state = core.snapshot();
    let id = state
        .get("agents")
        .and_then(|a| a.as_array())
        .and_then(|list| list.iter().find(|a| a.get("name").and_then(|n| n.as_str()) == Some(agent_name.as_str())))
        .and_then(|a| a.get("id").and_then(|i| i.as_str()).map(|s| s.to_string()));
    let Some(id) = id else {
        eprintln!("latch connect: no agent named {agent_name}");
        return 1;
    };
    match core.connect_agent(&id, &client) {
        Ok(v) => {
            println!("{}", v.get("note").and_then(|n| n.as_str()).unwrap_or("connected"));
            println!("{}", v.get("snippet").and_then(|n| n.as_str()).unwrap_or(""));
            0
        }
        Err(e) => {
            eprintln!("latch connect: {e}");
            1
        }
    }
}

fn cli_status(core: &Core) -> i32 {
    let s = core.snapshot();
    println!(
        "exists={} serving={} uiLocked={} needsAgent={} keystoreFallback={} port={}",
        s.get("exists").and_then(|v| v.as_bool()).unwrap_or(false),
        s.get("serving").and_then(|v| v.as_bool()).unwrap_or(false),
        s.get("uiLocked").and_then(|v| v.as_bool()).unwrap_or(true),
        s.get("needsAgent").and_then(|v| v.as_bool()).unwrap_or(false),
        s.get("keystoreFallback").and_then(|v| v.as_bool()).unwrap_or(false),
        core.port()
    );
    println!("data dir: {}", core.dir().display());
    0
}

fn systemd_unit_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".config/systemd/user/latch.service")
}

fn run_systemctl(args: &[&str]) -> bool {
    match std::process::Command::new("systemctl").args(args).status() {
        Ok(st) => st.success(),
        Err(_) => false,
    }
}

fn install_autostart() -> i32 {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("latch"));
    let exe_s = exe.to_string_lossy().to_string();
    // desktop entry and themed icon, so the tray entry and launcher show
    // Latch properly instead of an anonymous pixmap the shell may hide
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        let apps_dir = PathBuf::from(&home).join(".local/share/applications");
        let _ = std::fs::create_dir_all(&apps_dir);
        let desktop = format!(
            "[Desktop Entry]\nType=Application\nName=Latch\nGenericName=Secret vault\nComment=Personal secret vault for apps and agents\nExec={exe_s} --background\nIcon=latch\nTerminal=false\nCategories=Utility;Security;\n"
        );
        let _ = std::fs::write(apps_dir.join("latch.desktop"), desktop);
        for size in ["256x256", "48x48"] {
            let icon_dir = PathBuf::from(&home)
                .join(".local/share/icons/hicolor")
                .join(size)
                .join("apps");
            let _ = std::fs::create_dir_all(&icon_dir);
            let _ = std::fs::write(icon_dir.join("latch.png"), LATCH_ICON);
        }
        let _ = std::process::Command::new("gtk-update-icon-cache")
            .arg("-f")
            .arg("-t")
            .arg(PathBuf::from(&home).join(".local/share/icons/hicolor"))
            .status();
    }
    let unit_path = systemd_unit_path();
    let unit = format!(
        "[Unit]\nDescription=Latch personal secret vault\nAfter=default.target\n\n[Service]\nExecStart={exe_s} --background\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n"
    );
    if let Some(parent) = unit_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&unit_path, &unit).is_ok() && run_systemctl(&["--user", "daemon-reload"]) {
        if run_systemctl(&["--user", "enable", "--now", "latch.service"]) {
            println!("latch will start at login (systemd user service: latch.service)");
            return 0;
        }
    }
    // fallback: XDG autostart desktop entry, no systemd needed
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let desktop_dir = PathBuf::from(&home).join(".config/autostart");
    let _ = std::fs::create_dir_all(&desktop_dir);
    let desktop = format!(
        "[Desktop Entry]\nType=Application\nName=Latch\nComment=Personal secret vault service\nExec={exe_s} --background\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    );
    if std::fs::write(desktop_dir.join("latch.desktop"), desktop).is_ok() {
        println!("latch will start at login (autostart desktop entry)");
        0
    } else {
        eprintln!("latch install: could not install autostart");
        1
    }
}

fn uninstall_autostart() -> i32 {
    let _ = std::process::Command::new("systemctl")
        .args(["--user", "disable", "--now", "latch.service"])
        .status();
    let _ = std::fs::remove_file(systemd_unit_path());
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let _ = std::fs::remove_file(PathBuf::from(&home).join(".config/autostart/latch.desktop"));
    let _ = run_systemctl(&["--user", "daemon-reload"]);
    println!("latch autostart removed");
    0
}

fn run_gui(
    core: Arc<Core>,
    ctl: Arc<Mutex<ServerCtl>>,
    tray_rx: std::sync::mpsc::Receiver<String>,
    webhook_rx: std::sync::mpsc::Receiver<(i64, bool, Value)>,
    webhook_tx: std::sync::mpsc::Sender<(i64, bool, Value)>,
) -> i32 {
    let app = gtk4::Application::builder()
        .application_id("io.github.ariswift.latch")
        .build();
    let core2 = core.clone();
    let ctl2 = ctl.clone();
    for (name, approve, always) in [("approve-once", true, false), ("approve-always", true, true), ("deny-pending", false, false)] {
        let act = gtk4::gio::SimpleAction::new(name, Some(gtk4::glib::VariantTy::STRING));
        let c = core.clone();
        gtk4::gio::SimpleAction::connect_activate(&act, move |_, param| {
            if let Some(p) = param {
                if let Some(id) = p.str() {
                    let _ = c.decide_pending(id, approve, always);
                }
            }
        });
        app.add_action(&act);
    }
    let rx_cell = std::cell::RefCell::new(Some((tray_rx, webhook_rx, webhook_tx)));
    app.connect_activate(move |app| {
        let (rx, wh_rx, wh_tx) = rx_cell.borrow_mut().take().expect("window built once");
        build_window(app, core2.clone(), rx, wh_rx, wh_tx, ctl2.clone());
    });
    use gtk4::gio::prelude::ApplicationExtManual;
    let argv: Vec<String> = std::env::args()
        .filter(|a| a != "--background" && a != "daemon")
        .collect();
    let status = app.run_with_args(&argv);
    gtk4::glib::ExitCode::get(&status) as i32
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().cloned().unwrap_or_default();
    match first.as_str() {
        "mcp" => {
            let agent = arg_value(&args, "--agent").unwrap_or_else(|| "ethel".to_string());
            std::process::exit(mcp::run_stdio(agent));
        }
        "install" => std::process::exit(install_autostart()),
        "uninstall" => std::process::exit(uninstall_autostart()),
        _ => {}
    }

    let core = Arc::new(Core::new(core::data_dir()));

    match first.as_str() {
        "init" => std::process::exit(cli_init(&core)),
        "status" => std::process::exit(cli_status(&core)),
        "unlock" => std::process::exit(cli_unlock(&core)),
        "backup" => std::process::exit(cli_backup(&core, &args)),
        "restore" => std::process::exit(cli_restore(&core, &args)),
        "secret" if args.get(1).map(|s| s.as_str()) == Some("set") => {
            std::process::exit(cli_secret_set(&core, &args))
        }
        "secret" if args.get(1).map(|s| s.as_str()) == Some("list") => {
            std::process::exit(cli_secret_list(&core))
        }
        "secret" if args.get(1).map(|s| s.as_str()) == Some("allow") => {
            std::process::exit(cli_secret_allow(&core, &args))
        }
        "secret" if args.get(1).map(|s| s.as_str()) == Some("rules") => {
            std::process::exit(cli_secret_rules(&core, &args))
        }
        "agent" if args.get(1).map(|s| s.as_str()) == Some("create") => {
            std::process::exit(cli_agent_create(&core, &args))
        }
        "agent" if args.get(1).map(|s| s.as_str()) == Some("token") => {
            std::process::exit(cli_agent_token(&core, &args))
        }
        "agent" if matches!(args.get(1).map(|s| s.as_str()), Some("pause") | Some("resume") | Some("rotate")) => {
            let action = args[1].clone();
            std::process::exit(cli_agent_action(&core, &args, &action))
        }
        "connect" => std::process::exit(cli_connect(&core, &args)),
        "serve" => {
            // headless daemon only (no window, no tray), used for tests and servers
            let _flag = start_server(core.clone(), core.port());
            let _unix_flag = start_unix_server(core.clone());
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        }
        _ => {}
    }

    if args.iter().any(|a| a == "--background" || a == "daemon") {
        BACKGROUND.store(true, Ordering::Relaxed);
    }

    let port = core.port();
    let flag = start_server(core.clone(), port);
    let unix_flag = start_unix_server(core.clone());
    let ctl = Arc::new(Mutex::new(ServerCtl { flag, unix_flag, port }));
    let (tray_tx, tray_rx) = std::sync::mpsc::channel::<String>();
    let (wh_tx, wh_rx) = std::sync::mpsc::channel::<(i64, bool, Value)>();
    tray::spawn(core.clone(), tray_tx);
    let code = run_gui(core, ctl, tray_rx, wh_rx, wh_tx);
    std::process::exit(code);
}

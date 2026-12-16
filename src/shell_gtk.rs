use crate::core::Core;
use crate::{restart_server, ServerCtl, BACKGROUND};
use crate::{AGENTS_HTML, APP_CSS, APP_JS, INDEX_HTML, LOGIN_HTML, SECRETS_HTML, SETTINGS_HTML};
use gtk4::prelude::*;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use webkit6::prelude::*;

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

pub(crate) fn run_gui(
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

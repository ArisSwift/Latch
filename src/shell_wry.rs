use crate::core::Core;
use crate::{restart_server, ServerCtl, BACKGROUND};
use crate::{AGENTS_HTML, APP_CSS, APP_JS, INDEX_HTML, LOGIN_HTML, SECRETS_HTML, SETTINGS_HTML};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::{
    http::{header::CONTENT_TYPE, Request, Response},
    WebView, WebViewBuilder,
};

enum UserEvent {
    Ipc(String),
    Poll,
    Raise,
    WebhookDone(i64, bool, String),
}

fn page_for(file: &str) -> Option<(&'static str, &'static str)> {
    match file {
        "login.html" | "" => Some((LOGIN_HTML, "text/html")),
        "secrets.html" => Some((SECRETS_HTML, "text/html")),
        "agents.html" => Some((AGENTS_HTML, "text/html")),
        "settings.html" => Some((SETTINGS_HTML, "text/html")),
        "index.html" => Some((INDEX_HTML, "text/html")),
        "app.css" => Some((APP_CSS, "text/css")),
        "app.js" => Some((APP_JS, "text/javascript")),
        _ => None,
    }
}

fn eval_result(view: &WebView, id: i64, ok: bool, payload_string: &str) {
    let js = format!(
        "window.__latchResult({}, {}, {})",
        id,
        if ok { "true" } else { "false" },
        serde_json::to_string(payload_string).unwrap_or_else(|_| "\"{}\"".to_string())
    );
    let _ = view.evaluate_script(&js);
}

pub(crate) fn run_gui(
    core: Arc<Core>,
    ctl: Arc<Mutex<ServerCtl>>,
    tray_rx: std::sync::mpsc::Receiver<String>,
    webhook_rx: std::sync::mpsc::Receiver<(i64, bool, Value)>,
    webhook_tx: std::sync::mpsc::Sender<(i64, bool, Value)>,
) -> i32 {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let initial = if !core.exists() || core.ui_locked() {
        "latch://app/login.html"
    } else {
        "latch://app/secrets.html"
    };
    let window = WindowBuilder::new()
        .with_title("Latch")
        .with_decorations(false)
        .with_visible(!BACKGROUND.load(Ordering::Relaxed))
        .with_inner_size(LogicalSize::new(1180.0, 800.0))
        .build(&event_loop)
        .unwrap();

    let ipc_proxy = proxy.clone();
    let builder = WebViewBuilder::new()
        .with_custom_protocol("latch".to_string(), move |_webview_id, request| {
            let uri = request.uri().to_string();
            let file = uri
                .strip_prefix("latch://app/")
                .or_else(|| uri.strip_prefix("latch://app"))
                .unwrap_or("")
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .to_string();
            let mut response = match page_for(&file) {
                Some((bytes, kind)) => Response::builder()
                    .status(200)
                    .header(CONTENT_TYPE, kind)
                    .body(bytes.as_bytes().to_vec()),
                None => Response::builder()
                    .status(404)
                    .header(CONTENT_TYPE, "text/plain")
                    .body(Vec::new()),
            };
            if let Ok(resp) = response.as_mut() {
                let headers = resp.headers_mut();
                headers.insert("Cache-Control", "no-store".parse().unwrap());
                headers.insert(
                    "Content-Security-Policy",
                    "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'"
                        .parse()
                        .unwrap(),
                );
            }
            response.unwrap().map(Into::into)
        })
        .with_ipc_handler(move |req: Request<String>| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.body().clone()));
        })
        .with_initialization_script(
            "window.webkit=window.webkit||{};\
             window.webkit.messageHandlers=window.webkit.messageHandlers||{};\
             window.webkit.messageHandlers.latch={postMessage:function(m){window.ipc.postMessage(m);}};",
        )
        .with_url(initial);

    #[cfg(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android"
    ))]
    let webview = builder.build(&window).unwrap();
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android"
    )))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().unwrap();
        builder.build_gtk(vbox).unwrap()
    };

    let ticker_proxy = proxy.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if ticker_proxy.send_event(UserEvent::Poll).is_err() {
            break;
        }
    });

    let webhook_proxy = proxy.clone();
    let raise_proxy = proxy.clone();
    let notifier = crate::notify::platform();
    let mut seen_pending: HashSet<String> = HashSet::new();

    event_loop.run(move |event, _event_loop, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                window.set_visible(false);
            }
            Event::UserEvent(UserEvent::Ipc(body)) => {
                let Ok(message) = serde_json::from_str::<Value>(&body) else {
                    return;
                };
                let id = message.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                let action = message
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let payload = message.get("payload").cloned().unwrap_or_else(|| json!({}));
                eprintln!("latch: shell action={action} id={id}");

                if matches!(action.as_str(), "windowMinimize" | "windowClose" | "toggleMaximize")
                {
                    match action.as_str() {
                        "windowMinimize" => window.set_minimized(true),
                        "windowClose" => window.set_visible(false),
                        "toggleMaximize" => {
                            if window.is_maximized() {
                                window.set_maximized(false);
                            } else {
                                window.set_maximized(true);
                            }
                        }
                        _ => {}
                    }
                    eval_result(&webview, id, true, "{\"ok\":true}");
                    return;
                }

                if action == "testWebhook" {
                    let core3 = core.clone();
                    let proxy3 = webhook_proxy.clone();
                    std::thread::spawn(move || {
                        let (ok, result) = match core3.handle_action(&action, &payload) {
                            Ok(v) => (true, v),
                            Err(e) => (false, json!({"error": e})),
                        };
                        let _ = proxy3.send_event(UserEvent::WebhookDone(
                            id,
                            ok,
                            result.to_string(),
                        ));
                    });
                    return;
                }

                let (ok, result) = match core.handle_action(&action, &payload) {
                    Ok(v) => (true, v),
                    Err(e) => (false, json!({"error": e})),
                };
                if ok && action == "restartListener" {
                    restart_server(&ctl, core.clone(), core.port());
                }
                eval_result(&webview, id, ok, &result.to_string());
            }
            Event::UserEvent(UserEvent::WebhookDone(id, ok, payload_string)) => {
                eval_result(&webview, id, ok, &payload_string);
            }
            Event::UserEvent(UserEvent::Raise) => {
                window.set_visible(true);
                window.set_focus();
            }
            Event::UserEvent(UserEvent::Poll) => {
                let pendings = core.pending_approvals();
                let ids: Vec<String> = pendings
                    .iter()
                    .filter_map(|p| p.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
                    .collect();
                let changed = ids.len() != seen_pending.len()
                    || ids.iter().any(|i| !seen_pending.contains(i));
                if changed {
                    for p in &pendings {
                        let pid = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        if !seen_pending.contains(pid) {
                            let agent = p.get("agent").and_then(|v| v.as_str()).unwrap_or("an agent");
                            let secret =
                                p.get("secret").and_then(|v| v.as_str()).unwrap_or("a secret");
                            eprintln!("latch: approval needed, {agent} wants to use {secret}");
                            let proxy_raise = raise_proxy.clone();
                            let fallback: crate::notify::Fallback = Arc::new(move || {
                                let _ = proxy_raise.send_event(UserEvent::Raise);
                            });
                            let actionable = notifier.notify(
                                core.clone(),
                                pid.to_string(),
                                agent.to_string(),
                                secret.to_string(),
                                fallback,
                            );
                            if !actionable {
                                window.set_visible(true);
                                window.set_focus();
                            }
                        }
                    }
                    seen_pending = ids.into_iter().collect();
                    let _ = webview.evaluate_script(
                        "window.__latchPendingChanged && window.__latchPendingChanged()",
                    );
                }
                loop {
                    match webhook_rx.try_recv() {
                        Ok((id, ok, result)) => eval_result(&webview, id, ok, &result.to_string()),
                        Err(_) => break,
                    }
                }
                loop {
                    match tray_rx.try_recv() {
                        Ok(msg) => {
                            if msg == "quit" {
                                *control_flow = ControlFlow::Exit;
                                return;
                            }
                            if let Some(page) = msg.strip_prefix("present:") {
                                window.set_visible(true);
                                window.set_focus();
                                let _ = webview.load_url(page);
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                    }
                }
                let _ = &webhook_tx;
            }
            _ => {}
        }
    });
    #[allow(unreachable_code)]
    0
}

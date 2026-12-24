use crate::core::Core;
use std::sync::Arc;

pub type Fallback = Arc<dyn Fn() + Send + Sync>;

/// Desktop approval prompts. `notify` returns true when the platform
/// notification exposes its own Approve/Deny actions. When it returns false
/// (or calls the fallback later), the shell shows the in-window banner so the
/// decision is always reachable.
pub trait ApprovalNotifier: Send + Sync {
    fn notify(
        &self,
        core: Arc<Core>,
        id: String,
        agent: String,
        secret: String,
        fallback: Fallback,
    ) -> bool;
}

pub fn platform() -> Box<dyn ApprovalNotifier> {
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxNotifier)
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsNotifier)
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacNotifier)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        Box::new(UnsupportedNotifier)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
struct UnsupportedNotifier;

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
impl ApprovalNotifier for UnsupportedNotifier {
    fn notify(
        &self,
        _core: Arc<Core>,
        _id: String,
        _agent: String,
        _secret: String,
        _fallback: Fallback,
    ) -> bool {
        false
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{ApprovalNotifier, Fallback};
    use crate::core::Core;
    use std::collections::HashMap;
    use std::sync::Arc;

    pub struct LinuxNotifier;

    impl ApprovalNotifier for LinuxNotifier {
        fn notify(
            &self,
            core: Arc<Core>,
            id: String,
            agent: String,
            secret: String,
            fallback: Fallback,
        ) -> bool {
            let fallback_err = fallback.clone();
            match std::thread::Builder::new()
                .name("latch-notify".to_string())
                .spawn(move || {
                    if let Err(e) = show_approval(core, &id, &agent, &secret) {
                        eprintln!("latch: desktop notification unavailable ({e}); showing window banner");
                        fallback();
                    }
                }) {
                Ok(_) => true,
                Err(_) => {
                    fallback_err();
                    false
                }
            }
        }
    }

    fn show_approval(
        core: Arc<Core>,
        pending_id: &str,
        agent: &str,
        secret: &str,
    ) -> Result<(), String> {
        let conn = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
        let proxy = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
        .map_err(|e| e.to_string())?;

        // Register the signal rule before Notify so a fast action can't be missed.
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.Notifications")
            .map_err(|e| e.to_string())?
            .build();
        let mut signals =
            zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(16))
                .map_err(|e| e.to_string())?;

        let mut hints: HashMap<&str, zbus::zvariant::Value> = HashMap::new();
        hints.insert("urgency", zbus::zvariant::Value::U8(2));
        let actions: Vec<&str> = vec![
            "approve-once",
            "Approve once",
            "approve-always",
            "Approve always",
            "deny-pending",
            "Deny",
        ];
        let body = format!("{agent} wants to use {secret}");
        let nid: u32 = proxy
            .call(
                "Notify",
                &(
                    "Latch",
                    0u32,
                    "latch",
                    "Latch approval needed",
                    body.as_str(),
                    &actions,
                    &hints,
                    120000i32,
                ),
            )
            .map_err(|e| e.to_string())?;

        while let Some(item) = signals.next() {
            let Ok(msg) = item else { break };
            let member = msg.header().member().map(|m| m.to_string()).unwrap_or_default();
            match member.as_str() {
                "ActionInvoked" => {
                    if let Ok((signal_id, action)) = msg.body().deserialize::<(u32, String)>() {
                        if signal_id == nid {
                            let result = match action.as_str() {
                                "approve-once" => core.decide_pending(pending_id, true, false),
                                "approve-always" => core.decide_pending(pending_id, true, true),
                                "deny-pending" => core.decide_pending(pending_id, false, false),
                                _ => Ok(()),
                            };
                            if let Err(e) = result {
                                eprintln!("latch: approval decision failed ({e})");
                            }
                            let _ = proxy.call::<_, _, ()>("CloseNotification", &(nid,));
                            break;
                        }
                    }
                }
                "NotificationClosed" => {
                    if let Ok((signal_id, _reason)) = msg.body().deserialize::<(u32, u32)>() {
                        if signal_id == nid {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::{ApprovalNotifier, Fallback};
    use crate::core::Core;
    use std::sync::Arc;

    pub struct WindowsNotifier;

    impl ApprovalNotifier for WindowsNotifier {
        fn notify(
            &self,
            _core: Arc<Core>,
            _id: String,
            agent: String,
            secret: String,
            _fallback: Fallback,
        ) -> bool {
            crate::tray_windows::show_balloon(&agent, &secret);
            false
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{ApprovalNotifier, Fallback};
    use crate::core::Core;
    use std::sync::Arc;

    pub struct MacNotifier;

    impl ApprovalNotifier for MacNotifier {
        fn notify(
            &self,
            _core: Arc<Core>,
            _id: String,
            _agent: String,
            _secret: String,
            _fallback: Fallback,
        ) -> bool {
            crate::tray_macos::request_attention();
            false
        }
    }
}

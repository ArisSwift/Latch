use crate::core::Core;
use crate::ServerCtl;
use serde_json::Value;
use std::sync::{Arc, Mutex};

pub fn run(
    core: Arc<Core>,
    ctl: Arc<Mutex<ServerCtl>>,
    tray_rx: std::sync::mpsc::Receiver<String>,
    webhook_rx: std::sync::mpsc::Receiver<(i64, bool, Value)>,
    webhook_tx: std::sync::mpsc::Sender<(i64, bool, Value)>,
) -> i32 {
    #[cfg(feature = "wry-shell")]
    {
        crate::shell_wry::run_gui(core, ctl, tray_rx, webhook_rx, webhook_tx)
    }
    #[cfg(not(feature = "wry-shell"))]
    {
        crate::shell_gtk::run_gui(core, ctl, tray_rx, webhook_rx, webhook_tx)
    }
}

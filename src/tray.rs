use crate::core::Core;
use std::sync::mpsc::Sender;
use std::sync::Arc;

pub type TraySender = Sender<String>;

fn initial_page(core: &Core) -> String {
    if !core.exists() || core.ui_locked() {
        "latch://app/login.html".to_string()
    } else {
        "latch://app/secrets.html".to_string()
    }
}

/// Shared tray menu behaviour. Each platform supplies only the native tray
/// entry, its icon and its menu plumbing.
pub struct TrayActions {
    core: Arc<Core>,
    sender: TraySender,
}

impl TrayActions {
    pub fn new(core: Arc<Core>, sender: TraySender) -> Self {
        Self { core, sender }
    }

    pub fn title(&self) -> String {
        if !self.core.exists() {
            "Latch (set up needed)".to_string()
        } else if self.core.serving() {
            "Latch (serving)".to_string()
        } else {
            "Latch (locked)".to_string()
        }
    }

    pub fn open(&self) {
        let page = initial_page(&self.core);
        let _ = self.sender.send(format!("present:{page}"));
    }

    pub fn lock(&self) {
        self.core.lock_ui();
        let _ = self.sender.send("present:latch://app/login.html".to_string());
    }

    pub fn pause(&self) {
        let _ = self.core.pause_all_agents();
    }

    pub fn quit(&self) {
        let _ = self.sender.send("quit".to_string());
    }
}

/// One native tray entry per platform: KSNI on Linux, the notification area on
/// Windows, and the menu bar on macOS.
pub trait Tray {
    fn spawn(self: Box<Self>) -> Result<(), String>;
}

fn spawn_platform(core: Arc<Core>, sender: TraySender) -> Result<(), String> {
    let actions = TrayActions::new(core, sender);
    #[cfg(target_os = "linux")]
    {
        let tray: Box<dyn Tray> = Box::new(crate::tray_linux::LinuxTray::new(actions));
        tray.spawn()
    }
    #[cfg(target_os = "windows")]
    {
        let tray: Box<dyn Tray> = Box::new(crate::tray_windows::WindowsTray::new(actions));
        tray.spawn()
    }
    #[cfg(target_os = "macos")]
    {
        let tray: Box<dyn Tray> = Box::new(crate::tray_macos::MacTray::new(actions));
        tray.spawn()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = actions;
        Err("no tray backend for this platform".to_string())
    }
}

pub fn spawn(core: Arc<Core>, sender: TraySender) {
    match spawn_platform(core, sender) {
        Ok(()) => eprintln!("latch: tray icon registered"),
        Err(e) => eprintln!("latch: tray unavailable ({e}); running without tray icon"),
    }
}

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

fn present(sender: &TraySender, page: String) {
    let _ = sender.send(format!("present:{page}"));
}

pub struct LatchTray {
    core: Arc<Core>,
    sender: TraySender,
}

fn make_icon() -> ksni::Icon {
    let size: i32 = 48;
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    let (blue, dark) = ((0x38u8, 0xBDu8, 0xF8u8), (0x0Fu8, 0x14u8, 0x18u8));
    for y in 0..size {
        for x in 0..size {
            let in_rect = x >= 5 && x < size - 5 && y >= 5 && y < size - 5;
            let dx = x - 24;
            let dy = y - 20;
            let in_hole = (dx * dx + dy * dy) <= 30;
            let in_stem = x >= 22 && x <= 25 && y >= 20 && y <= 35;
            let (a, r, g, b) = if in_hole || in_stem {
                (255, dark.0, dark.1, dark.2)
            } else if in_rect {
                (255, blue.0, blue.1, blue.2)
            } else {
                (0, 0, 0, 0)
            };
            data.extend_from_slice(&[a, r, g, b]);
        }
    }
    ksni::Icon { width: size, height: size, data }
}

impl ksni::Tray for LatchTray {
    fn id(&self) -> String {
        "latch".to_string()
    }

    fn icon_name(&self) -> String {
        "latch".to_string()
    }

    fn title(&self) -> String {
        if !self.core.exists() {
            "Latch (set up needed)".to_string()
        } else if self.core.serving() {
            "Latch (serving)".to_string()
        } else {
            "Latch (locked)".to_string()
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![make_icon()]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let page = initial_page(&self.core);
        present(&self.sender, page);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let core_open = self.core.clone();
        let sender_open = self.sender.clone();
        let core_lock = self.core.clone();
        let sender_lock = self.sender.clone();
        let core_pause = self.core.clone();
        let sender_quit = self.sender.clone();
        vec![
            StandardItem {
                label: "Open Vault".to_string(),
                activate: Box::new(move |_t: &mut Self| {
                    let page = initial_page(&core_open);
                    present(&sender_open, page);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Lock vault UI".to_string(),
                activate: Box::new(move |_t: &mut Self| {
                    core_lock.lock_ui();
                    present(&sender_lock, "latch://app/login.html".to_string());
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Pause all tokens".to_string(),
                activate: Box::new(move |_t: &mut Self| {
                    let _ = core_pause.pause_all_agents();
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit Latch".to_string(),
                activate: Box::new(move |_t: &mut Self| {
                    let _ = sender_quit.send("quit".to_string());
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub fn spawn(core: Arc<Core>, sender: TraySender) {
    use ksni::blocking::TrayMethods;
    let tray = LatchTray { core, sender };
    match tray.spawn() {
        Ok(_handle) => eprintln!("latch: tray icon registered"),
        Err(e) => eprintln!("latch: tray unavailable ({e}); running without tray icon"),
    }
}

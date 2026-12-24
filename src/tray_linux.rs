use crate::tray::{Tray, TrayActions};

pub struct LinuxTray {
    actions: TrayActions,
}

impl LinuxTray {
    pub fn new(actions: TrayActions) -> Self {
        Self { actions }
    }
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
    ksni::Icon {
        width: size,
        height: size,
        data,
    }
}

impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "latch".to_string()
    }

    fn icon_name(&self) -> String {
        "latch".to_string()
    }

    fn title(&self) -> String {
        self.actions.title()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![make_icon()]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.actions.open();
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: "Open Vault".to_string(),
                activate: Box::new(|t: &mut Self| t.actions.open()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Lock vault UI".to_string(),
                activate: Box::new(|t: &mut Self| t.actions.lock()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Pause all tokens".to_string(),
                activate: Box::new(|t: &mut Self| t.actions.pause()),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit Latch".to_string(),
                activate: Box::new(|t: &mut Self| t.actions.quit()),
                ..Default::default()
            }
            .into(),
        ]
    }
}

impl Tray for LinuxTray {
    fn spawn(self: Box<Self>) -> Result<(), String> {
        use ksni::blocking::TrayMethods;
        TrayMethods::spawn(*self)
            .map(|_handle| ())
            .map_err(|e| e.to_string())
    }
}

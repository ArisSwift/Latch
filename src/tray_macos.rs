use crate::tray::{Tray, TrayActions};
use std::ffi::{c_char, c_void, CString};
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};

type Id = *mut c_void;
type Sel = *mut c_void;

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra_bytes: usize) -> Id;
    fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const c_char) -> bool;
    fn objc_registerClassPair(cls: Id);
}

const TARGET_CLASS: &str = "LatchMacTrayTarget";

static ACTIONS: OnceLock<Mutex<Option<TrayActions>>> = OnceLock::new();

pub struct MacTray {
    actions: TrayActions,
}

impl MacTray {
    pub fn new(actions: TrayActions) -> Self {
        Self { actions }
    }
}

fn cstr(text: &str) -> CString {
    CString::new(text).unwrap_or_else(|_| CString::new("").unwrap())
}

unsafe fn sel(name: &str) -> Sel {
    sel_registerName(cstr(name).as_ptr())
}

unsafe fn class(name: &str) -> Id {
    objc_getClass(cstr(name).as_ptr())
}

unsafe fn msg0(obj: Id, name: &str) -> Id {
    let f: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name))
}

unsafe fn msg_obj_void(obj: Id, name: &str, arg: Id) {
    let f: extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), arg);
}

unsafe fn msg_bool_void(obj: Id, name: &str, arg: bool) {
    let f: extern "C" fn(Id, Sel, bool) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), arg);
}

unsafe fn msg_f64_ret(obj: Id, name: &str, arg: f64) -> Id {
    let f: extern "C" fn(Id, Sel, f64) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), arg)
}

unsafe fn msg_two_ret(obj: Id, name: &str, a: Id, b: Id) -> Id {
    let f: extern "C" fn(Id, Sel, Id, Id) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), a, b)
}

unsafe fn msg_item_ret(obj: Id, name: &str, title: Id, action: Sel, key: Id) -> Id {
    let f: extern "C" fn(Id, Sel, Id, Sel, Id) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), title, action, key)
}

unsafe fn ns_string(text: &str) -> Id {
    let f: extern "C" fn(Id, Sel, *const c_char) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(class("NSString"), sel("stringWithUTF8String:"), cstr(text).as_ptr())
}

fn with_actions(f: impl FnOnce(&TrayActions)) {
    if let Some(slot) = ACTIONS.get() {
        if let Ok(guard) = slot.lock() {
            if let Some(actions) = guard.as_ref() {
                f(actions);
            }
        }
    }
}

extern "C" fn open_vault(_this: Id, _cmd: Sel, _sender: Id) {
    with_actions(|actions| actions.open());
}

extern "C" fn lock_vault(_this: Id, _cmd: Sel, _sender: Id) {
    with_actions(|actions| actions.lock());
}

extern "C" fn pause_tokens(_this: Id, _cmd: Sel, _sender: Id) {
    with_actions(|actions| actions.pause());
}

extern "C" fn quit_latch(_this: Id, _cmd: Sel, _sender: Id) {
    with_actions(|actions| actions.quit());
}

unsafe fn ensure_target_class() -> Id {
    let existing = class(TARGET_CLASS);
    if !existing.is_null() {
        return existing;
    }
    let superclass = class("NSObject");
    if superclass.is_null() {
        return null_mut();
    }
    let name = cstr(TARGET_CLASS);
    let cls = objc_allocateClassPair(superclass, name.as_ptr(), 0);
    if cls.is_null() {
        return null_mut();
    }
    let types = b"v@:@\0";
    let types_ptr = types.as_ptr() as *const c_char;
    for (selector, imp) in [
        ("openVault:", open_vault as *const ()),
        ("lockVault:", lock_vault as *const ()),
        ("pauseTokens:", pause_tokens as *const ()),
        ("quitLatch:", quit_latch as *const ()),
    ] {
        class_addMethod(cls, sel(selector), imp as *const c_void, types_ptr);
    }
    objc_registerClassPair(cls);
    cls
}

impl Tray for MacTray {
    fn spawn(self: Box<Self>) -> Result<(), String> {
        unsafe {
            let app_class = class("NSApplication");
            if app_class.is_null() {
                return Err("NSApplication unavailable".to_string());
            }
            let _app = msg0(app_class, "sharedApplication");

            let MacTray { actions } = *self;
            let title = actions.title();
            let slot = ACTIONS.get_or_init(|| Mutex::new(None));
            *slot
                .lock()
                .map_err(|_| "tray state unavailable".to_string())? = Some(actions);

            let bar_class = class("NSStatusBar");
            if bar_class.is_null() {
                return Err("NSStatusBar unavailable".to_string());
            }
            let bar = msg0(bar_class, "systemStatusBar");
            if bar.is_null() {
                return Err("NSStatusBar unavailable".to_string());
            }
            let item = msg_f64_ret(bar, "statusItemWithLength:", -2.0);
            if item.is_null() {
                return Err("could not create status item".to_string());
            }

            let button = msg0(item, "button");
            if !button.is_null() {
                let image_class = class("NSImage");
                if !image_class.is_null() {
                    let image = msg_two_ret(
                        image_class,
                        "imageWithSystemSymbolName:accessibilityDescription:",
                        ns_string("lock.fill"),
                        ns_string("Latch"),
                    );
                    if !image.is_null() {
                        msg_obj_void(button, "setImage:", image);
                    }
                }
                msg_obj_void(button, "setToolTip:", ns_string(&title));
            }

            let target_class = ensure_target_class();
            if target_class.is_null() {
                return Err("could not create menu target".to_string());
            }
            let target = msg0(msg0(target_class, "alloc"), "init");

            let menu_class = class("NSMenu");
            let menu = msg0(msg0(menu_class, "alloc"), "init");
            if menu.is_null() {
                return Err("could not create menu".to_string());
            }
            msg_bool_void(menu, "setAutoenablesItems:", false);

            let item_class = class("NSMenuItem");
            let key = ns_string("");
            for (label, action) in [
                ("Open Vault", "openVault:"),
                ("Lock vault UI", "lockVault:"),
                ("Pause all tokens", "pauseTokens:"),
            ] {
                add_menu_item(item_class, menu, target, label, action, key);
            }
            let separator = msg0(item_class, "separatorItem");
            if !separator.is_null() {
                msg_obj_void(menu, "addItem:", separator);
            }
            add_menu_item(item_class, menu, target, "Quit Latch", "quitLatch:", key);

            msg_obj_void(item, "setMenu:", menu);
            Ok(())
        }
    }
}

unsafe fn add_menu_item(
    item_class: Id,
    menu: Id,
    target: Id,
    label: &str,
    action: &str,
    key: Id,
) {
    let allocated = msg0(item_class, "alloc");
    let entry = msg_item_ret(
        allocated,
        "initWithTitle:action:keyEquivalent:",
        ns_string(label),
        sel(action),
        key,
    );
    if entry.is_null() {
        return;
    }
    msg_obj_void(entry, "setTarget:", target);
    msg_bool_void(entry, "setEnabled:", true);
    msg_obj_void(menu, "addItem:", entry);
}

pub fn request_attention() {
    unsafe {
        let app_class = class("NSApplication");
        if app_class.is_null() {
            return;
        }
        let app = msg0(app_class, "sharedApplication");
        if app.is_null() {
            return;
        }
        let f: extern "C" fn(Id, Sel, usize) -> usize =
            std::mem::transmute(objc_msgSend as *const ());
        let _ = f(app, sel("requestUserAttention:"), 0);
    }
}

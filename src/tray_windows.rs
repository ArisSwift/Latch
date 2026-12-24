use crate::tray::{Tray, TrayActions};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenu,
    TranslateMessage, CREATESTRUCTW, GWLP_USERDATA, HICON, IDC_ARROW, IDI_APPLICATION, MF_SEPARATOR,
    MF_STRING, MSG, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCCREATE, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
    WS_POPUP,
};

const ICON_ID: u32 = 1;
const TRAY_CALLBACK: u32 = WM_APP + 1;
const MENU_OPEN: u32 = 1;
const MENU_LOCK: u32 = 2;
const MENU_PAUSE: u32 = 3;
const MENU_QUIT: u32 = 4;
const ICON_BYTES: &[u8] = include_bytes!("../assets/latch.ico");

static TRAY_HWND: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

pub struct WindowsTray {
    actions: TrayActions,
}

impl WindowsTray {
    pub fn new(actions: TrayActions) -> Self {
        Self { actions }
    }
}

impl Tray for WindowsTray {
    fn spawn(self: Box<Self>) -> Result<(), String> {
        let actions = self.actions;
        std::thread::Builder::new()
            .name("latch-tray".to_string())
            .spawn(move || {
                if let Err(e) = run_tray(actions) {
                    eprintln!("latch: tray unavailable ({e}); running without tray icon");
                }
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

struct TrayCtx {
    actions: TrayActions,
    hwnd: HWND,
    icon: HICON,
    taskbar_created: u32,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide(dst: &mut [u16], text: &str) {
    if dst.is_empty() {
        return;
    }
    let mut used = 0;
    for unit in text.encode_utf16() {
        if used + 1 >= dst.len() {
            break;
        }
        dst[used] = unit;
        used += 1;
    }
    dst[used] = 0;
}

fn load_icon() -> HICON {
    unsafe {
        if ICON_BYTES.len() >= 6 {
            let count = u16::from_le_bytes([ICON_BYTES[4], ICON_BYTES[5]]) as usize;
            let mut fallback: Option<(usize, u32, u32, u32)> = None;
            for i in 0..count {
                let dir = 6 + i * 16;
                if dir + 16 > ICON_BYTES.len() {
                    break;
                }
                let w = if ICON_BYTES[dir] == 0 {
                    256
                } else {
                    ICON_BYTES[dir] as u32
                };
                let h = if ICON_BYTES[dir + 1] == 0 {
                    256
                } else {
                    ICON_BYTES[dir + 1] as u32
                };
                let size = u32::from_le_bytes([
                    ICON_BYTES[dir + 8],
                    ICON_BYTES[dir + 9],
                    ICON_BYTES[dir + 10],
                    ICON_BYTES[dir + 11],
                ]);
                let offset = u32::from_le_bytes([
                    ICON_BYTES[dir + 12],
                    ICON_BYTES[dir + 13],
                    ICON_BYTES[dir + 14],
                    ICON_BYTES[dir + 15],
                ]) as usize;
                if offset + size as usize > ICON_BYTES.len() {
                    continue;
                }
                if w == 32 && h == 32 {
                    fallback = Some((offset, size, w, h));
                    break;
                }
                if fallback.is_none() {
                    fallback = Some((offset, size, w, h));
                }
            }
            if let Some((offset, size, w, h)) = fallback {
                let icon = CreateIconFromResourceEx(
                    ICON_BYTES.as_ptr().add(offset),
                    size,
                    1,
                    0x0003_0000,
                    w as i32,
                    h as i32,
                    0,
                );
                if !icon.is_null() {
                    return icon;
                }
            }
        }
        LoadIconW(null_mut(), IDI_APPLICATION)
    }
}

fn base_nid(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = ICON_ID;
    nid
}

unsafe fn add_icon(ctx: &mut TrayCtx) {
    let mut nid = base_nid(ctx.hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = TRAY_CALLBACK;
    nid.hIcon = ctx.icon;
    copy_wide(&mut nid.szTip, &ctx.actions.title());
    if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
        return;
    }
    let mut version = nid;
    version.uFlags = 0;
    version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    Shell_NotifyIconW(NIM_SETVERSION, &version);
}

unsafe fn remove_icon(ctx: &TrayCtx) {
    let nid = base_nid(ctx.hwnd);
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

/// Shows a tray balloon for an approval request. Windows balloons have no
/// action buttons, so the shell also raises the Latch window with the banner.
pub fn show_balloon(agent: &str, secret: &str) {
    let hwnd = TRAY_HWND.load(Ordering::SeqCst);
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let mut nid = base_nid(hwnd);
        nid.uFlags = NIF_INFO;
        copy_wide(&mut nid.szInfoTitle, "Latch approval needed");
        let body = format!("{agent} wants to use {secret}");
        copy_wide(&mut nid.szInfo, &body);
        nid.dwInfoFlags = NIIF_INFO;
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

unsafe fn ctx_at(hwnd: HWND) -> *mut TrayCtx {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayCtx
}

unsafe fn show_menu(ctx: &TrayCtx) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let open = wide("Open Vault");
    let lock = wide("Lock vault UI");
    let pause = wide("Pause all tokens");
    let quit = wide("Quit Latch");
    AppendMenuW(menu, MF_STRING, MENU_OPEN as usize, open.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_LOCK as usize, lock.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_PAUSE as usize, pause.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, MENU_QUIT as usize, quit.as_ptr());

    let mut point = POINT { x: 0, y: 0 };
    if GetCursorPos(&mut point) == 0 {
        DestroyMenu(menu);
        return;
    }
    SetForegroundWindow(ctx.hwnd);
    let chosen = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        point.x,
        point.y,
        0,
        ctx.hwnd,
        null(),
    ) as u32;
    PostMessageW(ctx.hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    match chosen {
        MENU_OPEN => ctx.actions.open(),
        MENU_LOCK => ctx.actions.lock(),
        MENU_PAUSE => ctx.actions.pause(),
        MENU_QUIT => ctx.actions.quit(),
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ctx = ctx_at(hwnd);
    if !ctx.is_null() {
        let ctx = &mut *ctx;
        if msg == TRAY_CALLBACK {
            let event = (lparam as u32) & 0xffff;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK | NIN_SELECT | NIN_BALLOONUSERCLICK => {
                    ctx.actions.open()
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(ctx),
                _ => {}
            }
            return 0;
        }
        if ctx.taskbar_created != 0 && msg == ctx.taskbar_created {
            add_icon(ctx);
            return 0;
        }
        if msg == WM_DESTROY {
            remove_icon(ctx);
            PostQuitMessage(0);
            return 0;
        }
    }
    if msg == WM_NCCREATE {
        let create = lparam as *const CREATESTRUCTW;
        if !create.is_null() {
            let param = (*create).lpCreateParams as isize;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, param);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn run_tray(actions: TrayActions) -> Result<(), String> {
    unsafe {
        let hinstance = GetModuleHandleW(null());
        if hinstance.is_null() {
            return Err("GetModuleHandleW failed".to_string());
        }
        let class_name = wide("LatchTrayWindow");
        let window_title = wide("Latch");
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 {
            return Err("RegisterClassW failed".to_string());
        }

        let mut ctx = Box::new(TrayCtx {
            actions,
            hwnd: null_mut(),
            icon: load_icon(),
            taskbar_created: {
                let name = wide("TaskbarCreated");
                RegisterWindowMessageW(name.as_ptr())
            },
        });
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            &*ctx as *const TrayCtx as *const c_void,
        );
        if hwnd.is_null() {
            if !ctx.icon.is_null() {
                DestroyIcon(ctx.icon);
            }
            return Err("CreateWindowExW failed".to_string());
        }
        ctx.hwnd = hwnd;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *ctx) as *mut TrayCtx as isize);

        add_icon(&mut ctx);
        TRAY_HWND.store(hwnd, Ordering::SeqCst);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        TRAY_HWND.store(null_mut(), Ordering::SeqCst);
        remove_icon(&ctx);
        DestroyWindow(hwnd);
        if !ctx.icon.is_null() {
            DestroyIcon(ctx.icon);
        }
    }
    Ok(())
}

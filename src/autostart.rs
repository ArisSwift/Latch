// Start-at-login installation for each supported platform.
//
// Linux keeps the systemd user service (falling back to an XDG autostart
// desktop entry), Windows writes the per-user Run key, and macOS installs a
// LaunchAgent plist. `latch install` and `latch uninstall` drive these.

#[cfg(target_os = "linux")]
const LATCH_ICON: &[u8] = include_bytes!("../assets/latch.png");

#[cfg(target_os = "linux")]
fn systemd_unit_path() -> std::path::PathBuf {
    crate::core::home_dir().join(".config/systemd/user/latch.service")
}

#[cfg(target_os = "linux")]
fn run_systemctl(args: &[&str]) -> bool {
    match std::process::Command::new("systemctl").args(args).status() {
        Ok(st) => st.success(),
        Err(_) => false,
    }
}

#[cfg(target_os = "linux")]
pub fn install() -> i32 {
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("latch"));
    let exe_s = exe.to_string_lossy().to_string();
    let home = crate::core::home_dir();
    // desktop entry and themed icon, so the tray entry and launcher show
    // Latch properly instead of an anonymous pixmap the shell may hide
    {
        let apps_dir = home.join(".local/share/applications");
        let _ = std::fs::create_dir_all(&apps_dir);
        let desktop = format!(
            "[Desktop Entry]\nType=Application\nName=Latch\nGenericName=Secret vault\nComment=Personal secret vault for apps and agents\nExec={exe_s} --background\nIcon=latch\nTerminal=false\nCategories=Utility;Security;\n"
        );
        let _ = std::fs::write(apps_dir.join("latch.desktop"), desktop);
        for size in ["256x256", "48x48"] {
            let icon_dir = home.join(".local/share/icons/hicolor").join(size).join("apps");
            let _ = std::fs::create_dir_all(&icon_dir);
            let _ = std::fs::write(icon_dir.join("latch.png"), LATCH_ICON);
        }
        let _ = std::process::Command::new("gtk-update-icon-cache")
            .arg("-f")
            .arg("-t")
            .arg(home.join(".local/share/icons/hicolor"))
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
    // systemd was not usable; drop the unit so only the fallback remains
    let _ = std::fs::remove_file(&unit_path);
    // fallback: XDG autostart desktop entry, no systemd needed
    let desktop_dir = home.join(".config/autostart");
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

#[cfg(target_os = "linux")]
pub fn uninstall() -> i32 {
    let _ = std::process::Command::new("systemctl")
        .args(["--user", "disable", "--now", "latch.service"])
        .status();
    let _ = std::fs::remove_file(systemd_unit_path());
    let home = crate::core::home_dir();
    let _ = std::fs::remove_file(home.join(".config/autostart/latch.desktop"));
    let _ = run_systemctl(&["--user", "daemon-reload"]);
    println!("latch autostart removed");
    0
}

#[cfg(target_os = "windows")]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
pub fn install() -> i32 {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_SZ,
    };
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("latch.exe"));
    let exe_s = exe.to_string_lossy().to_string();
    let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let value_name = wide("Latch");
    let command = wide(&format!("\"{exe_s}\" --background"));
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, subkey.as_ptr(), &mut hkey) };
    if rc != 0 {
        eprintln!("latch install: could not open HKCU Run key (error {rc})");
        return 1;
    }
    let bytes_len = (command.len() * std::mem::size_of::<u16>()) as u32;
    let rc = unsafe {
        RegSetValueExW(
            hkey,
            value_name.as_ptr(),
            0,
            REG_SZ,
            command.as_ptr() as *const u8,
            bytes_len,
        )
    };
    let _ = unsafe { RegCloseKey(hkey) };
    if rc != 0 {
        eprintln!("latch install: could not write HKCU Run value (error {rc})");
        return 1;
    }
    println!("latch will start at login (per-user Run key: Latch)");
    0
}

#[cfg(target_os = "windows")]
pub fn uninstall() -> i32 {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    };
    let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let value_name = wide("Latch");
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) };
    if rc == 0 {
        let _ = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
        let _ = unsafe { RegCloseKey(hkey) };
    }
    println!("latch autostart removed");
    0
}

#[cfg(target_os = "macos")]
const MAC_LABEL: &str = "com.latch.app";

#[cfg(target_os = "macos")]
fn mac_plist_path() -> std::path::PathBuf {
    crate::core::home_dir()
        .join("Library")
        .join("LaunchAgents")
        .join("com.latch.app.plist")
}

#[cfg(target_os = "macos")]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "macos")]
fn mac_uid() -> Option<String> {
    let out = std::process::Command::new("id").arg("-u").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let uid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if uid.is_empty() {
        None
    } else {
        Some(uid)
    }
}

#[cfg(target_os = "macos")]
pub fn install() -> i32 {
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("latch"));
    let exe_s = exe.to_string_lossy().to_string();
    let plist_path = mac_plist_path();
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{MAC_LABEL}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{}</string>\n\
         \t\t<string>--background</string>\n\
         \t</array>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>KeepAlive</key>\n\
         \t<dict>\n\
         \t\t<key>SuccessfulExit</key>\n\
         \t\t<false/>\n\
         \t</dict>\n\
         </dict>\n\
         </plist>\n",
        xml_escape(&exe_s)
    );
    if let Some(parent) = plist_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(&plist_path, plist) {
        eprintln!("latch install: could not write LaunchAgent {}: {e}", plist_path.display());
        return 1;
    }
    if let Some(uid) = mac_uid() {
        let domain = format!("gui/{uid}");
        let plist_s = plist_path.to_string_lossy().to_string();
        let _ = std::process::Command::new("launchctl")
            .args(["bootout", &domain, &plist_s])
            .status();
        match std::process::Command::new("launchctl")
            .args(["bootstrap", &domain, &plist_s])
            .status()
        {
            Ok(st) if st.success() => {
                println!("latch will start at login (LaunchAgent: {MAC_LABEL})");
            }
            _ => {
                eprintln!(
                    "latch install: LaunchAgent saved at {}; launchctl bootstrap failed, it will load at next login",
                    plist_path.display()
                );
            }
        }
    } else {
        eprintln!(
            "latch install: LaunchAgent saved at {}; could not read user id for launchctl, it will load at next login",
            plist_path.display()
        );
    }
    0
}

#[cfg(target_os = "macos")]
pub fn uninstall() -> i32 {
    let plist_path = mac_plist_path();
    if let Some(uid) = mac_uid() {
        let domain = format!("gui/{uid}");
        let plist_s = plist_path.to_string_lossy().to_string();
        let _ = std::process::Command::new("launchctl")
            .args(["bootout", &domain, &plist_s])
            .status();
    }
    let _ = std::fs::remove_file(&plist_path);
    println!("latch autostart removed");
    0
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn install() -> i32 {
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("latch"));
    let exe_s = exe.to_string_lossy().to_string();
    let desktop_dir = crate::core::home_dir().join(".config/autostart");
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

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn uninstall() -> i32 {
    let _ = std::fs::remove_file(crate::core::home_dir().join(".config/autostart/latch.desktop"));
    println!("latch autostart removed");
    0
}

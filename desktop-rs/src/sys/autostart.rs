//! Open at login (`openAtLogin` in Settings): an XDG autostart entry on Linux, a LaunchAgent on
//! macOS, an HKCU Run value on Windows, all for this user only and under names of our own, so an
//! entry the user made is never touched. Written or removed when the option changes and again at
//! startup (the app may have moved). Never in a test run (`WRAITHGRID_USER_DATA_DIR`), nor in a
//! development build.

use std::path::{Path, PathBuf};

/// Makes the system's login items agree with the option; off the main thread.
pub fn reconcile(on: bool) {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if env("WRAITHGRID_USER_DATA_DIR").is_some() || cfg!(debug_assertions) {
        return;
    }
    std::thread::spawn(move || {
        let Some(exe) = program(env) else { return };
        if let Err(e) = apply(on, &exe) {
            eprintln!("[wraithgrid] open at login: {e}");
        }
    });
}

/// What to start: the AppImage file itself (its mount goes away), else this program.
fn program(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .filter(|p| p.is_absolute())
}

#[cfg(not(windows))]
fn apply(on: bool, exe: &Path) -> std::io::Result<()> {
    let env = |k: &str| std::env::var(k).ok();
    let home = wraithgrid_core::paths::home_dir();
    let (file, text) = if cfg!(target_os = "macos") {
        (launch_agent_file(&home), launch_agent(exe))
    } else {
        (desktop_file(&home, env), desktop_entry(exe))
    };
    write_or_remove(on, &file, &text)
}

/// The file with this text, or no file; untouched when it is right already.
#[cfg(any(not(windows), test))]
fn write_or_remove(on: bool, file: &Path, text: &str) -> std::io::Result<()> {
    if !on {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if std::fs::read_to_string(file).is_ok_and(|t| t == text) {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    wraithgrid_core::store::write_file_atomic(file, text)
}

#[cfg(any(not(windows), test))]
fn desktop_file(home: &Path, env: impl Fn(&str) -> Option<String>) -> PathBuf {
    env("XDG_CONFIG_HOME")
        .filter(|v| v.starts_with('/'))
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("autostart")
        .join("wraithgrid-open-at-login.desktop")
}

/// An autostart entry. `Exec` is quoted as the Desktop Entry spec wants it (reserved characters
/// behind a backslash, `%` doubled), then escaped as a string value; `TryExec` keeps the session
/// quiet when the program is gone.
#[cfg(any(not(windows), test))]
fn desktop_entry(exe: &Path) -> String {
    let exe = exe.to_string_lossy();
    let mut quoted = String::new();
    for c in exe.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
        if c == '%' {
            quoted.push('%');
        }
    }
    let value = |s: &str| s.replace('\\', "\\\\");
    format!(
        "[Desktop Entry]\nType=Application\nName=Wraithgrid\nExec={}\nTryExec={}\nIcon=wraithgrid\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        value(&format!("\"{quoted}\"")),
        value(&exe),
    )
}

#[cfg(any(not(windows), test))]
const LAUNCH_AGENT: &str = "com.cachewraith.wraithgrid.open-at-login";

#[cfg(any(not(windows), test))]
fn launch_agent_file(home: &Path) -> PathBuf {
    home.join("Library")
        .join("LaunchAgents")
        .join(format!("{LAUNCH_AGENT}.plist"))
}

#[cfg(any(not(windows), test))]
fn launch_agent(exe: &Path) -> String {
    let exe = exe
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>Label</key>\n\t<string>{LAUNCH_AGENT}</string>\n\t<key>ProgramArguments</key>\n\t<array>\n\t\t<string>{exe}</string>\n\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n</dict>\n</plist>\n"
    )
}

#[cfg(windows)]
fn apply(on: bool, exe: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    };
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide("WraithgridOpenAtLogin");
    // SAFETY: NUL-terminated UTF-16 strings that outlive the calls; the size counts the NUL.
    let err = unsafe {
        if on {
            let value = wide(&format!("\"{}\"", exe.display()));
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                u32::try_from(value.len() * 2).unwrap_or(u32::MAX),
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr())
        }
    };
    match err {
        0 => Ok(()),
        ERROR_FILE_NOT_FOUND if !on => Ok(()),
        e => Err(std::io::Error::from_raw_os_error(e as i32)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_start_this_program() {
        let d = desktop_entry(Path::new("/opt/Wraith grid/100% $a\\b"));
        assert!(
            d.contains("\nExec=\"/opt/Wraith grid/100%% \\\\$a\\\\\\\\b\"\n"),
            "{d}"
        );
        assert!(
            d.contains("\nTryExec=/opt/Wraith grid/100% $a\\\\b\n"),
            "{d}"
        );
        let p = launch_agent(Path::new("/Applications/A&B.app/x"));
        assert!(p.contains("<string>/Applications/A&amp;B.app/x</string>"));
        assert!(p.contains("<key>RunAtLoad</key>"));
    }

    #[test]
    fn files_are_this_users_and_named_for_us() {
        let home = Path::new("/home/u");
        assert_eq!(
            desktop_file(home, |_| None),
            Path::new("/home/u/.config/autostart/wraithgrid-open-at-login.desktop")
        );
        assert_eq!(
            desktop_file(home, |_| Some("/x".into())),
            Path::new("/x/autostart/wraithgrid-open-at-login.desktop")
        );
        assert!(launch_agent_file(home)
            .ends_with("Library/LaunchAgents/com.cachewraith.wraithgrid.open-at-login.plist"));
    }

    #[test]
    fn on_writes_off_removes_twice_is_fine() {
        let dir = std::env::temp_dir().join(format!("wg-autostart-{}", std::process::id()));
        let file = dir.join("autostart").join("x.desktop");
        for _ in 0..2 {
            write_or_remove(true, &file, "a").unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "a");
        }
        for _ in 0..2 {
            write_or_remove(false, &file, "a").unwrap();
            assert!(!file.exists());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_appimage_starts_by_its_file() {
        let env = |k: &str| (k == "APPIMAGE").then(|| "/a/W.AppImage".to_string());
        if cfg!(unix) {
            assert_eq!(program(env), Some(PathBuf::from("/a/W.AppImage")));
        }
        assert_eq!(program(|_| None), std::env::current_exe().ok());
    }
}

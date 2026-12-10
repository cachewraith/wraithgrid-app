//! Desktop notifications (`showPaneNotice` in app.ts): a pane finished or wants approval;
//! clicking the notification brings the window back at that pane (`pane:reveal`). A newer
//! version or a server note (`app_notice`) brings it back at the update bar (`live:reveal`).
//!
//! This module owns the app's identity on each system (#173), so every notification built with
//! [`notification`] carries Wraithgrid's name and icon:
//! - Windows: a toast is shown under an AppUserModelID; without one notify-rust posts as
//!   PowerShell. [`init`] gives the process [`APP_ID`] (before any window, so the taskbar groups
//!   under it too) and registers its name and icon under `HKCU\Software\Classes\AppUserModelId`
//!   for runs without the installer's shortcut (portable, dev); the installer stamps the same ID
//!   on its shortcuts (wraithgrid.nsi `AUMID`).
//! - Linux: the `desktop-entry` hint ties the notification to wraithgrid.desktop (icon, grouping,
//!   per-app settings in GNOME/KDE); the icon is the theme name when a package installed it, else
//!   the PNG file (AppImage, dev builds).
//! - macOS: notifications post as whatever app `set_application` names (Finder by default), so
//!   [`init`] names the bundle's own identifier, only when running from the .app.

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

/// The sender's name (XDG `app_name`; Windows and macOS show the name registered for the ID).
pub const APP_NAME: &str = "Wraithgrid";
/// Windows AppUserModelID: tauri.conf.json's identifier, and the `AUMID` wraithgrid.nsi puts
/// on the Start menu shortcut.
#[cfg(any(windows, test))]
pub const APP_ID: &str = "com.cachewraith.wraithgrid";
/// wraithgrid.desktop and the icon name the Linux packages install (stage.sh, `Icon=`).
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const DESKTOP_ENTRY: &str = "wraithgrid";
/// The macOS bundle's CFBundleIdentifier (app-rs/packaging/macos/package.sh, kept from the
/// Electron app), used if Info.plist can't be read.
#[cfg(any(target_os = "macos", test))]
const MAC_BUNDLE_ID: &str = "dev.cachewraith.wraithgrid";
/// The action key of a click on the notification (XDG's body click; macOS maps clicks to it).
#[cfg(not(windows))]
const REVEAL: &str = "default";

/// Process-wide setup, first thing in `main`.
pub fn init() {
    #[cfg(windows)]
    win::init();
    #[cfg(target_os = "macos")]
    mac::init();
}

/// Shows the window again, in front.
pub fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// A notification with the app's name, ID, icon and desktop entry: every kind of notification
/// starts here.
pub fn notification(title: &str, body: &str) -> notify_rust::Notification {
    let mut n = notify_rust::Notification::new();
    n.appname(APP_NAME).summary(title).body(body);
    #[cfg(windows)]
    n.app_id(APP_ID);
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        n.hint(notify_rust::Hint::DesktopEntry(DESKTOP_ENTRY.to_owned()));
        let env = |k: &str| std::env::var(k).ok();
        let in_theme = theme_has_icon(
            &xdg_data_dirs(env, &wraithgrid_core::paths::home_dir()),
            Path::is_file,
        );
        let appimage = env("APPIMAGE").is_some_and(|v| !v.is_empty());
        let server = notify_rust::get_server_information().ok().map(|s| s.name);
        let png = icon_file();
        if let Some(icon) = linux_icon(in_theme, appimage, server.as_deref(), png.as_deref()) {
            n.icon(&icon);
        }
    }
    n
}

pub fn pane_notice(app: &AppHandle, pane_id: String, title: String, body: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let reveal = || {
            show_window(&app);
            crate::ipc::emit(&app, "pane:reveal", pane_id.clone());
        };
        if let Err(e) = show_until_clicked(notification(&title, &body), reveal) {
            eprintln!("[wraithgrid] notification: {e}");
        }
    });
}

/// A newer version or a server note (`notify:app`, live alerts): clicking brings the window back
/// and tells the renderer which (`live:reveal`), so it shows the update bar or the note again.
pub fn app_notice(app: &AppHandle, kind: &'static str, title: String, body: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let reveal = || {
            show_window(&app);
            crate::ipc::emit(&app, "live:reveal", kind);
        };
        if let Err(e) = show_until_clicked(notification(&title, &body), reveal) {
            eprintln!("[wraithgrid] notification: {e}");
        }
    });
}

/// Shows `n` and blocks this thread until it is clicked (then runs `on_click`) or closed.
#[cfg(not(windows))]
fn show_until_clicked(
    mut n: notify_rust::Notification,
    on_click: impl FnOnce(),
) -> notify_rust::error::Result<()> {
    // XDG: the "default" action is the body click (no button). macOS: an action makes
    // mac-notification-sys wait for the answer; a click on the banner or its button gives "default".
    n.action(REVEAL, "Show");
    n.show()?.wait_for_action(|action| {
        if action == REVEAL {
            on_click();
        }
    });
    Ok(())
}

/// Windows: a click on the toast is `Default` (an action would add a button). Only clicks while
/// the toast is on screen reach us; once it times out into the Action Center we stop waiting.
#[cfg(windows)]
fn show_until_clicked(
    n: notify_rust::Notification,
    on_click: impl FnOnce(),
) -> notify_rust::error::Result<()> {
    n.show()?
        .wait_for_response(|response: &notify_rust::NotificationResponse| {
            if matches!(response, notify_rust::NotificationResponse::Default) {
                on_click();
            }
        })
}

/// The app icon as a file, written once per version: the Linux notification server reads it,
/// and Windows' AppUserModelId registration points `IconUri` at it.
#[cfg(not(target_os = "macos"))]
fn icon_file() -> Option<PathBuf> {
    const PNG: &[u8] = include_bytes!("../../icons/icon.png");
    let env = |k: &str| std::env::var(k).ok();
    let dir = icon_dir(cfg!(windows), env, &wraithgrid_core::paths::home_dir());
    let file = dir.join(format!("icon-{}.png", env!("CARGO_PKG_VERSION")));
    let whole = std::fs::metadata(&file).is_ok_and(|m| m.len() == PNG.len() as u64);
    if !whole {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&file, PNG).ok()?;
    }
    Some(file)
}

/// Where [`icon_file`] goes: `%LOCALAPPDATA%\Wraithgrid\notify` on Windows (the uninstaller
/// removes it), else `$XDG_CACHE_HOME/wraithgrid` (default `~/.cache/wraithgrid`).
#[cfg(any(not(target_os = "macos"), test))]
fn icon_dir(windows: bool, env: impl Fn(&str) -> Option<String>, home: &Path) -> PathBuf {
    if windows {
        return env("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"))
            .join("Wraithgrid")
            .join("notify");
    }
    env("XDG_CACHE_HOME")
        .filter(|v| v.starts_with('/'))
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cache"))
        .join("wraithgrid")
}

/// The XDG data dirs icon themes live under: `$XDG_DATA_HOME` (default `~/.local/share`), then
/// `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`); relative entries are invalid.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn xdg_data_dirs(env: impl Fn(&str) -> Option<String>, home: &Path) -> Vec<PathBuf> {
    let home_data = env("XDG_DATA_HOME")
        .filter(|v| v.starts_with('/'))
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local").join("share"));
    let system = env("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    let mut dirs = vec![home_data];
    dirs.extend(
        system
            .split(':')
            .filter(|d| d.starts_with('/'))
            .map(PathBuf::from),
    );
    dirs
}

/// Whether a package put the icon in the hicolor theme (every size stage.sh installs, or an
/// SVG) or in pixmaps, under one of `dirs`.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn theme_has_icon(dirs: &[PathBuf], exists: impl Fn(&Path) -> bool) -> bool {
    const SIZES: [&str; 7] = ["16", "32", "48", "64", "128", "256", "512"];
    let png = format!("{DESKTOP_ENTRY}.png");
    dirs.iter().any(|dir| {
        let hicolor = dir.join("icons").join("hicolor");
        SIZES
            .iter()
            .any(|s| exists(&hicolor.join(format!("{s}x{s}")).join("apps").join(&png)))
            || exists(
                &hicolor
                    .join("scalable")
                    .join("apps")
                    .join(format!("{DESKTOP_ENTRY}.svg")),
            )
            || exists(&dir.join("pixmaps").join(&png))
    })
}

/// The `app_icon` to send. The theme name when a package installed it, so the server picks the
/// size and matches wraithgrid.desktop's `Icon=`; else the PNG file. Not the name in an AppImage
/// (its icons sit in a mount only this process's `XDG_DATA_DIRS` sees) nor for dunst, whose
/// default config looks names up only in its fixed `icon_path`, not the hicolor theme.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn linux_icon(
    in_theme: bool,
    appimage: bool,
    server: Option<&str>,
    png: Option<&Path>,
) -> Option<String> {
    let name_works = in_theme && !appimage && server != Some("dunst");
    match png {
        Some(file) if !name_works => Some(file.to_string_lossy().into_owned()),
        _ if in_theme => Some(DESKTOP_ENTRY.to_owned()),
        _ => None,
    }
}

/// `HKCU\<key>` and its values that name the toast sender when no Start menu shortcut carries
/// [`APP_ID`] (portable or dev runs). Windows reads `DisplayName` and `IconUri` (a .png/.ico).
#[cfg(any(windows, test))]
fn aumid_registration(icon: Option<&Path>) -> (String, Vec<(&'static str, String)>) {
    let key = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
    let mut values = vec![("DisplayName", APP_NAME.to_owned())];
    if let Some(icon) = icon {
        values.push(("IconUri", icon.to_string_lossy().into_owned()));
    }
    (key, values)
}

/// The `.app` folder `exe` runs from (`X.app/Contents/MacOS/<exe>`); `None` for a bare binary
/// (`cargo run`), which then keeps mac-notification-sys's default sender.
#[cfg(any(target_os = "macos", test))]
fn app_bundle(exe: &Path) -> Option<&Path> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let is_app = bundle
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && is_app)
        .then_some(bundle)
}

/// `CFBundleIdentifier` from an XML Info.plist (as package.sh writes it).
#[cfg(any(target_os = "macos", test))]
fn plist_bundle_id(plist: &str) -> Option<String> {
    let after_key = plist
        .split_once("<key>CFBundleIdentifier</key>")?
        .1
        .trim_start();
    let value = after_key
        .strip_prefix("<string>")?
        .split_once("</string>")?
        .0
        .trim();
    let valid = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    valid.then(|| value.to_owned())
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn init() {
        let id = wide(super::APP_ID);
        // SAFETY: a NUL-terminated UTF-16 string that outlives the call.
        let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
        if hr < 0 {
            eprintln!("[wraithgrid] AppUserModelID: HRESULT {hr:#x}");
        }
        // Writes a file and two registry values: off the startup path.
        std::thread::spawn(register);
    }

    /// Rewritten at every start, so a moved icon or a changed name heals itself.
    fn register() {
        let icon = super::icon_file();
        let (key, values) = super::aumid_registration(icon.as_deref());
        let key = wide(&key);
        for (name, value) in values {
            let name = wide(name);
            let value = wide(&value);
            let bytes = u32::try_from(value.len() * 2).unwrap_or(u32::MAX);
            // SAFETY: NUL-terminated UTF-16 strings; `bytes` is the size of `value`, NUL included.
            let err = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    value.as_ptr().cast(),
                    bytes,
                )
            };
            if err != 0 {
                eprintln!("[wraithgrid] AppUserModelId registration: error {err}");
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    pub fn init() {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let Some(bundle) = super::app_bundle(&exe) else {
            return;
        };
        let id = std::fs::read_to_string(bundle.join("Contents").join("Info.plist"))
            .ok()
            .and_then(|plist| super::plist_bundle_id(&plist))
            .unwrap_or_else(|| super::MAC_BUNDLE_ID.to_owned());
        if let Err(e) = notify_rust::set_application(&id) {
            eprintln!("[wraithgrid] notification sender {id}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    fn env_of(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k: &str| map.get(k).cloned()
    }

    #[test]
    fn icon_dir_per_platform() {
        let home = Path::new("/home/u");
        assert_eq!(
            icon_dir(false, env_of(&[]), home),
            Path::new("/home/u/.cache/wraithgrid")
        );
        assert_eq!(
            icon_dir(false, env_of(&[("XDG_CACHE_HOME", "/c")]), home),
            Path::new("/c/wraithgrid")
        );
        // A relative XDG_CACHE_HOME is invalid (base-dir spec): ignored.
        assert_eq!(
            icon_dir(false, env_of(&[("XDG_CACHE_HOME", "rel")]), home),
            Path::new("/home/u/.cache/wraithgrid")
        );
        assert_eq!(
            icon_dir(true, env_of(&[("LOCALAPPDATA", "/L")]), home),
            Path::new("/L/Wraithgrid/notify")
        );
        assert_eq!(
            icon_dir(true, env_of(&[]), home),
            Path::new("/home/u/AppData/Local/Wraithgrid/notify")
        );
    }

    #[test]
    fn data_dirs_follow_xdg() {
        let home = Path::new("/home/u");
        assert_eq!(
            xdg_data_dirs(env_of(&[]), home),
            [
                PathBuf::from("/home/u/.local/share"),
                PathBuf::from("/usr/local/share"),
                PathBuf::from("/usr/share")
            ]
        );
        assert_eq!(
            xdg_data_dirs(
                env_of(&[("XDG_DATA_HOME", "/d"), ("XDG_DATA_DIRS", "/a::rel:/b")]),
                home
            ),
            [
                PathBuf::from("/d"),
                PathBuf::from("/a"),
                PathBuf::from("/b")
            ]
        );
    }

    #[test]
    fn icon_found_where_the_packages_put_it() {
        let dirs = [
            PathBuf::from("/home/u/.local/share"),
            PathBuf::from("/usr/share"),
        ];
        let only = |paths: &[&str]| {
            let set: HashSet<PathBuf> = paths.iter().map(PathBuf::from).collect();
            move |p: &Path| set.contains(p)
        };
        assert!(theme_has_icon(
            &dirs,
            only(&["/usr/share/icons/hicolor/512x512/apps/wraithgrid.png"])
        ));
        assert!(theme_has_icon(
            &dirs,
            only(&["/usr/share/icons/hicolor/48x48/apps/wraithgrid.png"])
        ));
        assert!(theme_has_icon(
            &dirs,
            only(&["/home/u/.local/share/icons/hicolor/scalable/apps/wraithgrid.svg"])
        ));
        assert!(theme_has_icon(
            &dirs,
            only(&["/usr/share/pixmaps/wraithgrid.png"])
        ));
        assert!(!theme_has_icon(&dirs, only(&[])));
        assert!(!theme_has_icon(
            &dirs,
            only(&["/opt/share/icons/hicolor/512x512/apps/wraithgrid.png"])
        ));
        assert!(!theme_has_icon(
            &dirs,
            only(&["/usr/share/icons/hicolor/512x512/apps/other.png"])
        ));
    }

    #[test]
    fn icon_name_only_where_the_server_can_find_it() {
        let png = Some(Path::new("/c/wraithgrid/icon-1.png"));
        let file = Some("/c/wraithgrid/icon-1.png".to_owned());
        let name = Some("wraithgrid".to_owned());
        assert_eq!(linux_icon(true, false, Some("gnome-shell"), png), name);
        assert_eq!(linux_icon(true, false, None, png), name);
        // Not installed (dev build), AppImage, dunst: the file.
        assert_eq!(linux_icon(false, false, Some("gnome-shell"), png), file);
        assert_eq!(linux_icon(true, true, Some("Plasma"), png), file);
        assert_eq!(linux_icon(true, false, Some("dunst"), png), file);
        // No file could be written: the name if it may work, else nothing.
        assert_eq!(linux_icon(true, true, None, None), name);
        assert_eq!(linux_icon(false, false, None, None), None);
    }

    #[test]
    fn aumid_registry_values() {
        let (key, values) = aumid_registration(Some(Path::new("C:/L/icon.png")));
        assert_eq!(
            key,
            r"Software\Classes\AppUserModelId\com.cachewraith.wraithgrid"
        );
        assert_eq!(
            values,
            [
                ("DisplayName", "Wraithgrid".to_owned()),
                ("IconUri", "C:/L/icon.png".to_owned())
            ]
        );
        assert_eq!(
            aumid_registration(None).1,
            [("DisplayName", "Wraithgrid".to_owned())]
        );
    }

    #[test]
    fn bundle_only_from_an_app() {
        assert_eq!(
            app_bundle(Path::new(
                "/Applications/Wraithgrid.app/Contents/MacOS/Wraithgrid"
            )),
            Some(Path::new("/Applications/Wraithgrid.app"))
        );
        assert_eq!(
            app_bundle(Path::new("/repo/desktop-rs/target/debug/wraithgrid")),
            None
        );
        assert_eq!(
            app_bundle(Path::new("/x/Wraithgrid/Contents/MacOS/Wraithgrid")),
            None
        );
        assert_eq!(
            app_bundle(Path::new("/x/W.app/Contents/Resources/Wraithgrid")),
            None
        );
        assert_eq!(app_bundle(Path::new("Wraithgrid")), None);
    }

    #[test]
    fn bundle_id_from_info_plist() {
        let plist = "<dict>\n  <key>CFBundleExecutable</key><string>Wraithgrid</string>\n  \
                     <key>CFBundleIdentifier</key><string>dev.cachewraith.wraithgrid</string>\n</dict>";
        assert_eq!(plist_bundle_id(plist).as_deref(), Some(MAC_BUNDLE_ID));
        assert_eq!(
            plist_bundle_id("<key>CFBundleIdentifier</key>\n\t<string> a.b-c </string>").as_deref(),
            Some("a.b-c")
        );
        assert_eq!(
            plist_bundle_id("<key>CFBundleIdentifier</key><string></string>"),
            None
        );
        assert_eq!(
            plist_bundle_id("<key>CFBundleIdentifier</key><string>a\"b</string>"),
            None
        );
        assert_eq!(
            plist_bundle_id("<key>CFBundleName</key><string>Wraithgrid</string>"),
            None
        );
        assert_eq!(
            plist_bundle_id("<key>CFBundleIdentifier</key><integer>1</integer>"),
            None
        );
    }
}

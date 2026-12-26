//! Wraithgrid on GPUI (#166, ADR 0005): the same app as the Electron one, reading the same
//! config and account folders and attaching to the same background host, so updating from
//! the Electron build needs no setup.
// A GUI-subsystem binary on Windows, as the Electron one (no console window beside the app);
// debug builds keep the console for logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod a11y;
mod about_view;
mod accounts_view;
mod agent_tools;
mod auth_gate;
mod bots_row;
mod branch_picker;
mod changes;
mod chat_places;
mod chat_view;
mod cli_tty;
mod cloud;
mod computer;
mod dialogs;
mod file_icons;
mod files_view;
mod folder_picker;
mod fonts;
mod icons;
mod icons_svg;
mod integrations_row;
mod keymap;
mod keys;
mod lang;
mod login_dialog;
#[cfg(target_os = "macos")]
mod mac_menu;
#[cfg(target_os = "macos")]
mod mac_window;
mod machines_row;
mod mcp_view;
mod mods_glue;
mod mods_view;
mod motion;
mod page;
mod plugin_panel;
mod plugins_view;
mod preview_view;
mod profile;
mod project_memory;
mod project_sections;
mod project_view;
mod race;
mod race_view;
mod reader;
mod running_view;
mod runtime;
mod scheduled_view;
mod select;
mod settings;
mod shell;
mod shortcuts_sheet;
mod sounds;
mod speech;
mod sticky;
mod switch;
mod task_line;
mod team_section;
mod team_tasks;
mod terminal;
mod theme;
mod theme_editor;
mod themes_gallery;
mod tokens;
mod tooltip;
mod tray;
#[cfg(test)]
mod ui_rules;
mod usage_view;
mod voice;
mod web_access;

use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use wraithgrid_core::paths::{config_file_path, current_user_data_dir};
use wraithgrid_core::platform::MIN_WINDOW;
use wraithgrid_core::store::ConfigStore;

use wraithgrid_core::cli::{is_cli_command, run_cli, CliDeps};
use wraithgrid_core::config::parse_config;
use wraithgrid_core::host::client::connect_socket;
use wraithgrid_core::host::paths::current_host_paths;

use runtime::{electron_running, pane_host, resolve_path_in_background, Router};
use shell::{AppState, Shell};

/// The app's id: the macOS bundle's and the Windows installer's `APP_ID`.
const APP_ID: &str = "dev.cachewraith.wraithgrid";
/// Windows' AppUserModelID is the 2.16 app's, which installed and pinned shortcuts carry
/// (packaging/windows/wraithgrid.nsi): another one gives a second taskbar icon (#268).
const WINDOWS_AUMID: &str = "com.cachewraith.wraithgrid";

fn main() {
    runtime::force_gdk_x11();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if is_cli_command(argv.first().map(String::as_str)) {
        std::process::exit(run_command_line(&argv));
    }
    if wraithgrid_core::agent_tools::client::is_tool_command(argv.first().map(String::as_str)) {
        std::process::exit(run_agent_tools(&argv));
    }
    let user_data = current_user_data_dir();
    let blocked = electron_running(&user_data).map(|pid| {
        format!(
            "The Electron version of Wraithgrid is running (pid {pid}) on {}. Quit it first: both apps write the same config.",
            user_data.display()
        )
    });
    // Launches for the window: a second launch (unix socket), a `wraithgrid://` link this one
    // was started with, macOS's open-URL events. Each shows the window; a link opens New
    // project filled in from it (deep_link.rs).
    let (launches, launched) = std::sync::mpsc::channel::<runtime::Launch>();
    let link = wraithgrid_core::deep_link::link_in_args(std::env::args());
    let mut updated = false;
    if blocked.is_none() {
        if let runtime::Instance::Second =
            runtime::single_instance(&user_data, link.as_deref(), launches.clone())
        {
            return;
        }
        resolve_path_in_background();
        updated = about_view::record_launch().is_some();
        if link.is_some() {
            let _ = launches.send(link);
        }
    }
    let mut store = ConfigStore::new(config_file_path(&user_data));
    // Beside a running Electron app nothing is read: a corrupt file would be moved aside.
    if blocked.is_none() {
        store.load();
    }
    let router = Arc::new(Router::default());
    let (host, _paths) = pane_host(&user_data, router.clone());
    if blocked.is_none() {
        // Join (or start) the host now, so `wraithgrid` commands work before any pane exists.
        let host = host.clone();
        std::thread::spawn(move || {
            if let Err(err) = host.connect() {
                eprintln!("[wraithgrid] host: {err}");
            }
        });
    }

    let listen = blocked.is_none();
    let app = gpui_kit::application().with_assets(icons::AppAssets::new());
    // macOS: a click on the Dock icon with the window closed (kept in the tray) opens it again.
    if blocked.is_none() {
        let launches = launches.clone();
        app.on_reopen(move |_| {
            let _ = launches.send(None);
        });
    }
    // macOS hands `wraithgrid://` links (Info.plist CFBundleURLTypes) over as an event.
    if blocked.is_none() {
        let launches = launches.clone();
        app.on_open_urls(move |urls| {
            for url in urls {
                if wraithgrid_core::deep_link::is_link(&url) {
                    let _ = launches.send(Some(url));
                }
            }
        });
    }
    app.run(move |cx| {
        gpui_kit::init(cx);
        fonts::load(cx);
        lang::sync(&store.get().settings.prefs, cx);
        fonts::sync(&store.get().settings.prefs, cx);
        cx.set_app_identity(
            if cfg!(windows) { WINDOWS_AUMID } else { APP_ID },
            "Wraithgrid",
        );
        Theme::change(ThemeMode::Dark, None, cx);
        let mono = terminal::resolve_mono(store.get().settings.font_family.as_str(), cx);
        cx.set_global(terminal::MonoFont(mono));
        let app = AppState::new(store, host, router, blocked);
        let shell = cx.new(|_| Shell::new(app.clone(), wraithgrid_core::windows::MAIN));
        app.join(shell.clone(), cx);
        shell.update(cx, |shell, cx| {
            if updated {
                shell.show_updated(runtime::APP_VERSION);
            }
            shell.listen_for_commands(cx);
            shell.start_bots(cx);
            shell.start_plugins(cx);
            shell.listen_for_notice_clicks(cx);
            shell.check_updates_on_launch(cx);
            voice::fetch_on_launch(cx);
            shell.start_usage(cx);
            if listen {
                shell.listen_for_second_launch(launched, cx);
            }
        });
        #[cfg(target_os = "macos")]
        mac_menu::install(app.lead(), cx);
        // The window may close while the app keeps running in the tray (`keepInTray`).
        cx.set_quit_mode(QuitMode::Explicit);
        cx.on_window_closed({
            let app = app.clone();
            move |cx, id| app.window_closed(id, cx)
        })
        .detach();
        // Settings → Start in tray (`startInTray`): only the icon at launch (#259).
        if shell.read(cx).starts_in_tray() {
            shell.update(cx, |s, cx| s.start_in_tray(cx));
        } else {
            open_main_window(shell, cx);
            cx.activate(true);
        }
    });
}

/// The main window, around its shell: at launch, and again when the tray opens it.
pub fn open_main_window(shell: Entity<Shell>, cx: &mut App) {
    open_shell_window(shell, cx).expect("open window");
}

/// A window around its shell, where it was the last time.
pub fn open_shell_window(shell: Entity<Shell>, cx: &mut App) -> anyhow::Result<()> {
    let (bounds, display_id) = shell.read(cx).saved_bounds(cx).unwrap_or_else(|| {
        let middle = Bounds::centered(None, size(px(1400.), px(900.)), cx);
        (WindowBounds::Windowed(middle), None)
    });
    let options = WindowOptions {
        window_bounds: Some(bounds),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some("Wraithgrid".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(11.))),
        }),
        // The Electron app's Wayland app id, so existing window rules keep working.
        app_id: Some("wraithgrid".into()),
        window_min_size: Some(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1))),
        window_decorations: Some(WindowDecorations::Client),
        // macOS (#217): the title strip moves the window and answers its double-click itself
        // (`Shell::drag_area`); without this AppKit acts on the same double-click too, so a
        // zoom undid ours. gpui gives any window with a titlebar Titled|Closable|
        // Miniaturizable|Resizable (`window_decorations` is X11/Wayland only); AppKit's lights
        // are hidden behind our own dots unless `WRAITHGRID_MAC_LIGHTS=native`
        // (`shell/mac_lights.rs`), and stay at `traffic_light_position` for that and full screen.
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        shell.update(cx, |s, cx| s.attach_window(window, cx));
        // A close from the compositor (WM close, Alt+F4) asks like the close button does;
        // the shell quits (or goes to the tray) once the user chose.
        let asks = shell.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            asks.update(cx, |s, cx| s.request_close(window, cx))
                .is_err()
        });
        shell
    })?;
    cx.activate(true);
    Ok(())
}

/// `wraithgrid <command>`: talks to the host and exits, without opening a window.
fn run_command_line(argv: &[String]) -> i32 {
    cli_tty::join_console();
    let user_data = current_user_data_dir();
    let paths = current_host_paths(&user_data);
    let (socket, token) = (paths.socket.clone(), paths.token.clone());
    let config_file = config_file_path(&user_data);
    run_cli(
        argv,
        CliDeps {
            connect: Box::new(move || connect_socket(&socket)),
            read_token: Box::new(move || std::fs::read_to_string(&token)),
            read_config: Box::new(move || {
                let text = std::fs::read_to_string(&config_file).ok()?;
                parse_config(&serde_json::from_str(&text).ok()?, true).ok()
            }),
            app_version: runtime::APP_VERSION.into(),
            cwd: std::env::current_dir().unwrap_or_default(),
            pane: std::env::var("WRAITHGRID_PANE").ok(),
            out: Box::new(|t| println!("{t}")),
            err: Box::new(|t| eprintln!("{t}")),
            sleep: Box::new(std::thread::sleep),
            tty: cli_tty::local_tty(),
        },
    )
}

/// `wraithgrid mcp`, `wraithgrid preview …` (#281) and `wraithgrid team …` (#282): an agent's
/// tools, from inside its pane.
fn run_agent_tools(argv: &[String]) -> i32 {
    let paths = current_host_paths(&current_user_data_dir());
    let (socket, token) = (paths.socket.clone(), paths.token.clone());
    let deps = wraithgrid_core::agent_tools::client::ClientDeps {
        connect: Box::new(move || connect_socket(&socket)),
        read_token: Box::new(move || std::fs::read_to_string(&token)),
        env: Box::new(|k| std::env::var(k).ok()),
        app_version: runtime::APP_VERSION.into(),
    };
    wraithgrid_core::agent_tools::client::run(
        argv,
        &deps,
        std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_installer_stamps_the_id_the_app_sets_on_windows() {
        let nsi = include_str!("../../../packaging/windows/wraithgrid.nsi");
        let define = |name: &str| {
            nsi.lines()
                .find_map(|l| l.strip_prefix(&format!("!define {name} ")))
                .map(|v| v.trim().trim_matches('"'))
        };
        assert_eq!(define("AUMID"), Some(super::WINDOWS_AUMID));
        assert_eq!(define("APP_ID"), Some(super::APP_ID));
    }
}

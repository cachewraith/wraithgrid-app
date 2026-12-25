//! The process-wide plumbing the window needs: the PATH panes resolve against, the pane
//! host connection, and the router that hands host output to each pane's terminal on the
//! host's reader thread (no UI-thread hop, so a busy pane never queues frames).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;
use wraithgrid_i18n::t;

use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::cli_install::{cli_state, set_path_of};
use wraithgrid_core::config::Config;
use wraithgrid_core::host::client::{
    connect_socket, HostEvent, MismatchChoice, PaneHost, PaneHostDeps,
};
use wraithgrid_core::host::paths::{current_host_paths, HostPaths};
use wraithgrid_core::host::start::{host_binary, start_host_process};
use wraithgrid_core::pane_env::Os;
use wraithgrid_core::paths::home_dir;
use wraithgrid_core::platform::{keep_path, refresh_process_path, resolve_process_path};

use crate::terminal::TermCore;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

static PROCESS_PATH: OnceLock<String> = OnceLock::new();

/// Asks the login shell for PATH off the UI thread (it can take seconds); spawns wait on it.
pub fn resolve_path_in_background() {
    std::thread::spawn(|| {
        let path = resolve_process_path(Os::current(), &home_dir().to_string_lossy());
        let _ = PROCESS_PATH.set(path);
    });
}

/// The PATH a later "Check again" found (#270), ahead of the one from startup.
static REFRESHED_PATH: RwLock<Option<String>> = RwLock::new(None);

/// Looks PATH up afresh, for a CLI installed while the app runs. Blocks: call it off the
/// UI thread.
pub fn refresh_path() {
    let os = Os::current();
    let fresh = refresh_process_path(os, &home_dir().to_string_lossy());
    let startup = PROCESS_PATH.wait();
    let mut slot = REFRESHED_PATH.write().unwrap();
    let path = keep_path(os, &fresh, slot.as_ref().unwrap_or(startup));
    *slot = Some(path);
}

/// Settings' CLI paths as last saved, for chats that are already open.
static CLI_PATHS: RwLock<Vec<(AgentCli, String)>> = RwLock::new(Vec::new());

pub fn keep_cli_paths(config: &Config) {
    crate::agent_tools::keep(config);
    *CLI_PATHS.write().unwrap() = AgentCli::ALL
        .iter()
        .map(|c| (*c, set_path_of(config, *c).to_string()))
        .collect();
}

/// The program a chat starts now, with `env`'s PATH brought up to date; else why it can't.
pub fn chat_program(cli: AgentCli, env: &mut BTreeMap<String, String>) -> Result<PathBuf, String> {
    let now = spawn_env_now();
    let key = if cfg!(windows) { t!("Path") } else { "PATH" };
    if let Some(path) = now.get(key) {
        env.insert(key.into(), path.clone());
    }
    let paths = CLI_PATHS.read().unwrap();
    let set_path = paths.iter().find(|(c, _)| *c == cli).map_or("", |(_, p)| p);
    cli_state(
        cli,
        set_path,
        |k| now.get(k).cloned(),
        Os::current(),
        &home_dir(),
    )
    .program(cli)
}

fn refreshed_path() -> Option<String> {
    REFRESHED_PATH.read().unwrap().clone()
}

/// This process's environment with the resolved PATH, for spawn resolution.
pub fn spawn_env() -> BTreeMap<String, String> {
    let path = refreshed_path().unwrap_or_else(|| PROCESS_PATH.wait().clone());
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert(if cfg!(windows) { t!("Path") } else { "PATH" }.into(), path);
    restore_gdk_backend(&mut env);
    env
}

/// The session's `GDK_BACKEND` before the app forced X11 for the preview's webview (Linux);
/// what the app starts gets it back.
pub static USER_GDK_BACKEND: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// WebKitGTK embeds only through X11, and a `GDK_BACKEND=wayland` in the session would break
/// it (ADR 0005): the app runs GTK on X11 and keeps the session's value for its children.
pub fn force_gdk_x11() {
    if cfg!(target_os = "linux") {
        USER_GDK_BACKEND.get_or_init(|| std::env::var("GDK_BACKEND").ok());
        // SAFETY: called first thing in main, before any thread starts.
        unsafe { std::env::set_var("GDK_BACKEND", "x11") };
        // Over XWayland WebKitGTK's GPU buffers fail on some drivers (NVIDIA) and the preview's
        // own window (#281) stays blank: it draws through shared memory there.
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os(NO_DMABUF).is_none() {
            SET_NO_DMABUF.store(true, std::sync::atomic::Ordering::Relaxed);
            // SAFETY: as above.
            unsafe { std::env::set_var(NO_DMABUF, "1") };
        }
    }
}

const NO_DMABUF: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
/// It was set here, for this process only.
static SET_NO_DMABUF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn restore_gdk_backend(env: &mut BTreeMap<String, String>) {
    if SET_NO_DMABUF.load(std::sync::atomic::Ordering::Relaxed) {
        env.remove(NO_DMABUF);
    }
    match USER_GDK_BACKEND.get() {
        Some(Some(v)) => {
            env.insert("GDK_BACKEND".into(), v.clone());
        }
        Some(None) => {
            env.remove("GDK_BACKEND");
        }
        None => {}
    }
}

/// The same, without waiting for the login shell's answer: the inherited PATH until it came.
pub fn spawn_env_now() -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    // Before the login-shell probe answers, a launcher's PATH often lacks ~/.local/bin and
    // friends: add the common bin dirs so a pane restored at startup still finds its CLI.
    let path = refreshed_path()
        .or_else(|| PROCESS_PATH.get().cloned())
        .unwrap_or_else(|| {
            let os = Os::current();
            let home = home_dir().to_string_lossy().into_owned();
            let extra =
                wraithgrid_core::platform::extra_bin_dirs(os, &home, |k| std::env::var(k).ok())
                    .join(&os.path_delimiter().to_string());
            let inherited = std::env::var("PATH").ok();
            wraithgrid_core::platform::merge_path(
                os.path_delimiter(),
                &[inherited.as_deref(), Some(&extra)],
            )
        });
    env.insert(if cfg!(windows) { t!("Path") } else { "PATH" }.into(), path);
    restore_gdk_backend(&mut env);
    env
}

/// Hands each pane's output to its terminal. Output for a pane whose view isn't up yet is
/// kept until it registers (a reattach's screen arrives ahead of the attach reply).
#[derive(Default)]
pub struct Router {
    cores: Mutex<HashMap<String, Arc<TermCore>>>,
    pending: Mutex<HashMap<String, Vec<HostEvent>>>,
    /// `wraithgrid new|split|send` commands the host relays to the window.
    gui: Mutex<Option<futures::channel::mpsc::UnboundedSender<(u64, serde_json::Value)>>>,
    /// Named requests other clients make of the window (agent tools, #281).
    asks: Mutex<Option<futures::channel::mpsc::UnboundedSender<Ask>>>,
}

/// A request relayed by the host; the window answers with `PaneHost::ask_reply`.
pub struct Ask {
    pub id: u64,
    pub name: String,
    /// The asking client's role: `tool` for an agent's tools, `cli` for a command.
    pub from: String,
    pub body: serde_json::Value,
}

impl Router {
    pub fn register(&self, pane_id: &str, core: Arc<TermCore>) {
        self.cores
            .lock()
            .unwrap()
            .insert(pane_id.into(), core.clone());
        for event in self
            .pending
            .lock()
            .unwrap()
            .remove(pane_id)
            .unwrap_or_default()
        {
            deliver(&core, event);
        }
    }

    /// Where relayed commands go; the window answers each with `PaneHost::gui_reply`.
    pub fn gui_commands(
        &self,
    ) -> futures::channel::mpsc::UnboundedReceiver<(u64, serde_json::Value)> {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        *self.gui.lock().unwrap() = Some(tx);
        rx
    }

    /// Where relayed `ask` requests go.
    pub fn asks(&self) -> futures::channel::mpsc::UnboundedReceiver<Ask> {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        *self.asks.lock().unwrap() = Some(tx);
        rx
    }

    pub fn unregister(&self, pane_id: &str) {
        self.cores.lock().unwrap().remove(pane_id);
        self.pending.lock().unwrap().remove(pane_id);
    }

    pub fn event(&self, event: HostEvent) {
        if let HostEvent::Ask {
            id,
            name,
            from,
            body,
        } = event
        {
            if let Some(tx) = self.asks.lock().unwrap().as_ref() {
                let _ = tx.unbounded_send(Ask {
                    id,
                    name,
                    from,
                    body,
                });
            }
            return;
        }
        let pane_id = match &event {
            HostEvent::Data { pane_id, .. } | HostEvent::Exit { pane_id, .. } => pane_id.clone(),
            HostEvent::Gui { id, action } => {
                if let Some(tx) = self.gui.lock().unwrap().as_ref() {
                    let _ = tx.unbounded_send((*id, action.clone()));
                }
                return;
            }
            HostEvent::Ask { .. } => return,
        };
        let core = self.cores.lock().unwrap().get(&pane_id).cloned();
        match core {
            Some(core) => deliver(&core, event),
            None => self
                .pending
                .lock()
                .unwrap()
                .entry(pane_id)
                .or_default()
                .push(event),
        }
    }
}

fn deliver(core: &TermCore, event: HostEvent) {
    match event {
        HostEvent::Data { data, .. } => core.feed(&data),
        HostEvent::Exit {
            exit_code,
            signal,
            error,
            ..
        } => core.end(match (error, signal) {
            (Some(error), _) => error,
            (None, Some(signal)) if signal != 0 => {
                t!("Stopped by signal {signal}.", signal = signal)
            }
            (None, _) => t!("Exited with code {exit_code}.", exit_code = exit_code),
        }),
        HostEvent::Gui { .. } | HostEvent::Ask { .. } => {}
    }
}

pub fn pane_host(user_data: &Path, router: Arc<Router>) -> (Arc<PaneHost>, HostPaths) {
    let paths = current_host_paths(user_data);
    let exe = std::env::current_exe().unwrap_or_default();
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".cache"))
        .join("wraithgrid");
    let appdir = std::env::var("APPDIR").ok();
    let bin: Option<PathBuf> = host_binary(&exe, |k| std::env::var(k).ok()).map(|b| {
        wraithgrid_core::host::start::stable_host_binary(&b, appdir.as_deref(), &cache, APP_VERSION)
    });
    let (connect_paths, start_paths, token_paths) = (paths.clone(), paths.clone(), paths.clone());
    let chat_logs = user_data.join("run").join("chat-logs");
    let host = PaneHost::new(PaneHostDeps {
        connect: Box::new(move || connect_socket(&connect_paths.socket)),
        start: Box::new(move || {
            start_host_process(
                &start_paths,
                &chat_logs,
                APP_VERSION,
                bin.as_deref(),
                &home_dir(),
            )
        }),
        read_token: Box::new(move || std::fs::read_to_string(&token_paths.token)),
        app_version: APP_VERSION.into(),
        on_event: Arc::new(move |e| router.event(e)),
        // Only an older host with live agents asks; keep them until a dialog exists.
        on_mismatch: Box::new(|_, _| MismatchChoice::Keep),
        start_timeout: Duration::from_secs(10),
        hello_timeout: Duration::from_secs(5),
    });
    (host, paths)
}

/// The Electron app's pid when it runs on the same user-data dir: Chromium keeps a
/// `SingletonLock` symlink to `<host>-<pid>` there. Both apps write config.json, so the new
/// one must not run beside it.
pub fn electron_running(user_data: &Path) -> Option<u32> {
    let target = std::fs::read_link(user_data.join("SingletonLock")).ok()?;
    let pid: u32 = target.to_string_lossy().rsplit('-').next()?.parse().ok()?;
    #[cfg(unix)]
    {
        // kill(pid, 0): does the process exist (EPERM also means it does).
        // SAFETY: signal 0 only checks that the process exists.
        let alive = unsafe { libc::kill(pid as i32, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        alive.then_some(pid)
    }
    #[cfg(not(unix))]
    Some(pid)
}

/// Who this launch is (`requestSingleInstanceLock`): the app for this user-data dir, or a
/// second launch that asked the running one to show its window (and take its link) and
/// should exit.
pub enum Instance {
    First,
    /// Only unix has the socket so far; elsewhere every launch is the first.
    #[cfg_attr(not(unix), allow(dead_code))]
    Second,
}

/// What a launch asks of the running app: its window, with a `wraithgrid://` link or not.
pub type Launch = Option<String>;

/// One app per user-data dir: a second launch connects to the first one's socket and asks it
/// to show its window (`second-instance`), handing over the `wraithgrid://` link it was
/// started with (`link <url>`, one line); the first sends each such launch to `launches`.
#[cfg(unix)]
pub fn single_instance(
    user_data: &Path,
    link: Option<&str>,
    launches: std::sync::mpsc::Sender<Launch>,
) -> Instance {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    let path = user_data.join(INSTANCE_SOCKET);
    if let Ok(mut s) = UnixStream::connect(&path) {
        if s.write_all(launch_line(link).as_bytes()).is_ok() {
            return Instance::Second;
        }
    }
    // Left by an app that ended without cleaning up.
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else {
        return Instance::First;
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // One line, bounded: the longest link and its `link ` word.
            let limit = wraithgrid_core::deep_link::LINK_MAX as u64 + 8;
            let mut line = String::new();
            if BufReader::new(stream.take(limit))
                .read_line(&mut line)
                .is_err()
            {
                continue;
            }
            let Some(launch) = read_launch(&line) else {
                continue;
            };
            if launches.send(launch).is_err() {
                break;
            }
        }
    });
    Instance::First
}

#[cfg(not(unix))]
pub fn single_instance(
    _user_data: &Path,
    _link: Option<&str>,
    _launches: std::sync::mpsc::Sender<Launch>,
) -> Instance {
    Instance::First
}

#[cfg(unix)]
const INSTANCE_SOCKET: &str = "wraithgrid-window.sock";

/// Gives up being the one app of `user_data`, just before quitting for an updated one: the next
/// launch is the first.
pub fn release_instance(user_data: &Path) {
    #[cfg(unix)]
    let _ = std::fs::remove_file(user_data.join(INSTANCE_SOCKET));
    #[cfg(not(unix))]
    let _ = user_data;
}

/// What a second launch writes: `link <url>` for a link worth keeping, else `open`.
#[cfg_attr(not(unix), allow(dead_code))]
fn launch_line(link: Option<&str>) -> String {
    match link.filter(|l| wraithgrid_core::deep_link::is_link(l)) {
        Some(l) => format!("link {l}\n"),
        None => "open\n".to_string(),
    }
}

/// A second launch's line, read back: None for anything else.
#[cfg_attr(not(unix), allow(dead_code))]
fn read_launch(line: &str) -> Option<Launch> {
    let line = line.strip_suffix('\n').unwrap_or(line);
    if line == "open" {
        return Some(None);
    }
    let link = line.strip_prefix("link ")?;
    wraithgrid_core::deep_link::is_link(link).then(|| Some(link.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_updated_app_is_the_first_once_the_old_one_gave_up_its_claim() {
        let dir = std::env::temp_dir().join(format!("wg-inst-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let start = || single_instance(&dir, None, tx.clone());
        assert!(matches!(start(), Instance::First));
        assert!(matches!(start(), Instance::Second));
        release_instance(&dir);
        assert!(matches!(start(), Instance::First));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_launch_hands_over_its_link_on_one_line() {
        let link = "wraithgrid://clone?repo=o%2Fr";
        assert_eq!(launch_line(Some(link)), format!("link {link}\n"));
        assert_eq!(
            read_launch(&launch_line(Some(link))),
            Some(Some(link.into()))
        );
        assert_eq!(launch_line(None), "open\n");
        assert_eq!(read_launch("open\n"), Some(None));
        // Not ours, or more than a line: only the window is asked for, or nothing at all.
        assert_eq!(launch_line(Some("https://example.com")), "open\n");
        assert_eq!(read_launch("link https://example.com\n"), None);
        assert_eq!(read_launch("link wraithgrid://clone\rx\n"), None);
        assert_eq!(read_launch("quit\n"), None);
    }
}

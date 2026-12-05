//! Usage statistics for wraithgrid-server (wraithgrid-cloud's `stats`): time open per day,
//! starts, and the renderer's `usage:track` counters. Only while signed in and Settings →
//! "Share usage statistics" (`shareUsageStats`) is on; otherwise nothing is recorded or sent.
//! Ticks every minute, sends every 5 minutes and once more on quit.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::{AppHandle, Manager};
use wraithgrid_cloud::{local_day, stats, UsageStats, STATS_FILE};
use wraithgrid_core::paths::current_user_data_dir;
use wraithgrid_core::prefs;

const TICK: Duration = Duration::from_secs(60);
const SEND_EVERY_TICKS: u32 = 5;
/// How long quitting waits for the last report.
const QUIT_WAIT: Duration = Duration::from_secs(3);

pub struct Stats {
    store: Mutex<UsageStats>,
    file: PathBuf,
    /// This run's start is counted (on the first tick that is allowed to record).
    opened: AtomicBool,
    /// One report at a time.
    sending: Mutex<()>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Signed in and the setting on.
fn allowed(app: &AppHandle) -> bool {
    let on = {
        let store = app.state::<super::config::Store>();
        let cfg = store.0.lock().unwrap();
        prefs::flag(&cfg.get().settings.prefs, "shareUsageStats")
    };
    on && super::cloud::signed_in(app)
}

/// The agent accounts in the config, counted per CLI.
fn accounts(app: &AppHandle) -> BTreeMap<String, u64> {
    let store = app.state::<super::config::Store>();
    let cfg = store.0.lock().unwrap();
    let mut out = BTreeMap::new();
    for a in &cfg.get().accounts {
        *out.entry(a.cli.as_str().to_owned()).or_default() += 1;
    }
    out
}

pub fn setup(app: &AppHandle) {
    let file = current_user_data_dir().join(STATS_FILE);
    app.manage(Stats {
        store: Mutex::new(UsageStats::load(&file)),
        file,
        opened: AtomicBool::new(false),
        sending: Mutex::new(()),
    });
    let app = app.clone();
    std::thread::Builder::new()
        .name("usage-stats".into())
        .spawn(move || {
            let mut ticks = 0u32;
            loop {
                tick(&app);
                if ticks.is_multiple_of(SEND_EVERY_TICKS) {
                    send(&app);
                }
                ticks = ticks.wrapping_add(1);
                std::thread::sleep(TICK);
            }
        })
        .expect("usage stats thread");
}

fn tick(app: &AppHandle) {
    let stats = app.state::<Stats>();
    let mut store = stats.store.lock().unwrap();
    if !allowed(app) {
        store.pause();
        return;
    }
    let day = local_day();
    if !stats.opened.swap(true, Ordering::SeqCst) {
        store.open(&day);
    }
    store.tick(&day, now());
    store.prune(&day);
    if let Err(e) = store.save(&stats.file) {
        eprintln!("wraithgrid: couldn't save usage statistics: {e}");
    }
}

/// Sends the days the server hasn't stored. Errors wait for the next try.
fn send(app: &AppHandle) {
    if !allowed(app) {
        return;
    }
    let stats = app.state::<Stats>();
    let Ok(_one) = stats.sending.try_lock() else {
        return;
    };
    let days = stats.store.lock().unwrap().pending();
    if days.is_empty() {
        return;
    }
    let body = stats::report(&days, &accounts(app));
    if let Some(Ok(_)) = super::cloud::usage_report(app, body) {
        let sent: Vec<_> = days.into_iter().map(|(k, rev, _)| (k, rev)).collect();
        let mut store = stats.store.lock().unwrap();
        store.acked(&sent);
        let _ = store.save(&stats.file);
    }
}

/// On quit: count the last minute and try one report, waiting at most [`QUIT_WAIT`].
pub fn flush(app: &AppHandle) {
    if app.try_state::<Stats>().is_none() {
        return;
    }
    tick(app);
    let (done, wait) = std::sync::mpsc::channel();
    let task_app = app.clone();
    std::thread::spawn(move || {
        send(&task_app);
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(QUIT_WAIT);
}

/// `usage:track` `{ name }` from the renderer (fire and forget).
pub fn track(app: &AppHandle, payload: &Value) -> Value {
    let Some(name) = payload.get("name").and_then(Value::as_str) else {
        return Value::Null;
    };
    if allowed(app) {
        app.state::<Stats>()
            .store
            .lock()
            .unwrap()
            .track(&local_day(), name);
    }
    Value::Null
}

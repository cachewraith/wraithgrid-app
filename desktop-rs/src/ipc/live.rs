//! `live:poll` and the checks while the app runs (core::live has the cadence): every 30 minutes,
//! and when the renderer says it started or the window came back to the front (at most every
//! 10 minutes; Background activity "battery" doubles both). A round sends what it found:
//! - `update:available`: a newer release (update.rs's check, the channel from Settings), when
//!   "Check for updates" is on and this is a packaged build;
//! - `update:unsupported`: this version is below the server's `minAppVersion`;
//! - `cloud:announcements`: the signed-in user's announcements, with their user id.
//!
//! The renderer decides what to show (bar, note, notification), once per version or id.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use wraithgrid_cloud::min_app_version;
use wraithgrid_core::live::{below_min, due, Trigger};
use wraithgrid_core::prefs;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How often the timer looks whether a round is due.
const TICK: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Live {
    /// When the last round started (ms).
    last: Mutex<Option<i64>>,
    running: AtomicBool,
}

pub fn setup(app: &AppHandle) {
    app.manage(Live::default());
    let app = app.clone();
    std::thread::Builder::new()
        .name("live-checks".into())
        .spawn(move || loop {
            std::thread::sleep(TICK);
            start_if_due(&app, Trigger::Timer);
        })
        .expect("live checks thread");
}

/// (Background activity, Check for updates) from Settings.
fn settings(app: &AppHandle) -> (String, bool) {
    let store = app.state::<super::config::Store>();
    let store = store.0.lock().unwrap();
    let s = &store.get().settings;
    (
        prefs::text(&s.prefs, "activity").to_owned(),
        s.check_updates_on_launch,
    )
}

fn start_if_due(app: &AppHandle, trigger: Trigger) {
    let (activity, updates_on) = settings(app);
    let live = app.state::<Live>();
    let now = wraithgrid_usage::now_ms();
    {
        let mut last = live.last.lock().unwrap();
        if !due(trigger, *last, now, &activity) {
            return;
        }
        *last = Some(now);
    }
    if live.running.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        run(&app, updates_on).await;
        app.state::<Live>().running.store(false, Ordering::SeqCst);
    });
}

async fn run(app: &AppHandle, updates_on: bool) {
    if updates_on && super::update::PACKAGED {
        let answer = super::update::check(app).await;
        if answer["status"] == "available" {
            super::emit(app, "update:available", answer);
        }
    }
    let task_app = app.clone();
    let found = tauri::async_runtime::spawn_blocking(move || {
        let min = super::cloud::public_config(&task_app).and_then(|c| min_app_version(&c));
        (min, super::cloud::announcements(&task_app))
    })
    .await;
    let Ok((min, announcements)) = found else {
        return;
    };
    if let Some(min) = min.filter(|m| below_min(VERSION, m)) {
        super::emit(
            app,
            "update:unsupported",
            json!({ "current": VERSION, "minVersion": min }),
        );
    }
    if let Some((user_id, items)) = announcements {
        super::emit(
            app,
            "cloud:announcements",
            json!({ "userId": user_id, "announcements": items }),
        );
    }
}

pub async fn handle(
    app: &AppHandle,
    channel: &str,
    payload: Value,
) -> Option<Result<Value, String>> {
    match channel {
        "live:poll" => {
            match payload
                .get("reason")
                .and_then(Value::as_str)
                .and_then(Trigger::from_renderer)
            {
                Some(trigger) => start_if_due(app, trigger),
                None => eprintln!("wraithgrid: refused live:poll: invalid arguments"),
            }
            Some(Ok(Value::Null))
        }
        _ => None,
    }
}

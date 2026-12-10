//! `voice:*`: voice typing in the chat box (src/renderer/lib/voice.ts): the speech model's
//! download, then record → stop → text. The work is in crate::voice; events go out as
//! `voice:progress` (download), `voice:level` (how loud, while recording), `voice:partial` (the
//! words so far, while recording) and `voice:ended` (a recording that hit its time limit).
//! `voice:speak` / `voice:stopSpeaking`: Read aloud's OS speech (crate::speech), the other way.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use wraithgrid_core::prefs;

use crate::speech::{self, SpeakError, Speaker};
use crate::voice::{self, Engine, Live, Recording};

#[derive(Default)]
pub struct Voice {
    rec: Mutex<Option<Recording>>,
    live: Mutex<Option<Live>>,
    engine: Arc<Engine>,
    downloading: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    speaker: Arc<Speaker>,
}

/// Quitting: what Read aloud is saying stops with the app.
pub fn stop_speaking(app: &AppHandle) {
    app.state::<Voice>().speaker.stop();
}

pub fn setup(app: &AppHandle) {
    app.manage(Voice::default());
    // Frees the speech model once it has been idle for the time chosen in Settings
    // (`voiceUnload`; by default it stays loaded, as it always did).
    let idle_app = app.clone();
    let _ = std::thread::Builder::new()
        .name("voice-unload".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(20));
            let after = {
                let store = idle_app.state::<super::config::Store>();
                let store = store.0.lock().unwrap();
                voice::unload_after(prefs::text(&store.get().settings.prefs, "voiceUnload"))
            };
            let v = idle_app.state::<Voice>();
            let recording = v.rec.lock().unwrap().is_some();
            if v.engine.unload_if_idle(after, recording) {
                eprintln!("wraithgrid: voice: freed the idle speech model");
            }
        });
}

/// Translate into English (Settings → voiceTranslate).
fn translate(app: &AppHandle) -> bool {
    let store = app.state::<super::config::Store>();
    let store = store.0.lock().unwrap();
    prefs::flag(&store.get().settings.prefs, "voiceTranslate")
}

/// The language chosen in Settings; None: detected.
fn chosen_language(app: &AppHandle) -> Option<&'static str> {
    let store = app.state::<super::config::Store>();
    let store = store.0.lock().unwrap();
    voice::language(prefs::text(&store.get().settings.prefs, "voiceLanguage"))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

pub async fn handle(
    app: &AppHandle,
    channel: &str,
    payload: Value,
) -> Option<Result<Value, String>> {
    let v = app.state::<Voice>();
    Some(Ok(match channel {
        "voice:status" => json!({
            "ok": true,
            "ready": voice::model_ready(),
            "bytes": voice::MODEL_BYTES,
            "downloading": v.downloading.load(Ordering::SeqCst),
            "maxSeconds": voice::MAX_SECS,
        }),
        "voice:download" => {
            if voice::model_ready() {
                return Some(Ok(super::ok()));
            }
            if v.downloading.swap(true, Ordering::SeqCst) {
                return Some(Ok(super::fail("The speech model is already downloading.")));
            }
            v.cancel.store(false, Ordering::SeqCst);
            let (cancel, downloading, task_app) =
                (v.cancel.clone(), v.downloading.clone(), app.clone());
            let r = blocking(move || {
                let r = voice::download_model(&cancel, |done, total| {
                    super::emit(
                        &task_app,
                        "voice:progress",
                        json!({ "done": done, "total": total }),
                    );
                });
                downloading.store(false, Ordering::SeqCst);
                r
            })
            .await;
            match r {
                Ok(Ok(())) => super::ok(),
                Ok(Err(e)) | Err(e) => super::fail(e),
            }
        }
        "voice:cancelDownload" => {
            v.cancel.store(true, Ordering::SeqCst);
            super::ok()
        }
        "voice:start" => {
            if let Err(e) = voice::cpu_supported() {
                return Some(Ok(super::fail(e)));
            }
            if !voice::model_ready() {
                return Some(Ok(
                    json!({ "ok": false, "code": "no_model", "error": "Download the speech model first." }),
                ));
            }
            v.engine.set_translate(translate(app));
            // A new recording replaces one left running (another chat's box).
            v.live.lock().unwrap().take();
            v.rec.lock().unwrap().take();
            let (a1, a2) = (app.clone(), app.clone());
            let started = blocking(move || {
                voice::record(
                    move |level| super::emit(&a1, "voice:level", json!({ "level": level })),
                    move || super::emit(&a2, "voice:ended", json!({})),
                )
            })
            .await;
            match started {
                Ok(Ok(rec)) => {
                    // Load the model while the user talks, so the first words show sooner.
                    let engine = v.engine.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let _ = engine.warm();
                    });
                    let a3 = app.clone();
                    let live = voice::live(
                        v.engine.clone(),
                        rec.tap(),
                        chosen_language(app),
                        move |text| super::emit(&a3, "voice:partial", json!({ "text": text })),
                    );
                    *v.live.lock().unwrap() = Some(live);
                    *v.rec.lock().unwrap() = Some(rec);
                    super::ok()
                }
                Ok(Err(e)) | Err(e) => super::fail(e),
            }
        }
        "voice:stop" => {
            let Some(rec) = v.rec.lock().unwrap().take() else {
                return Some(Ok(super::fail("Not recording.")));
            };
            let live = v.live.lock().unwrap().take();
            let engine = v.engine.clone();
            let chosen = chosen_language(app);
            // What the live pass wrote down for good, plus the rest read properly now.
            let r = blocking(move || {
                let done = live.map(Live::finish).unwrap_or_default();
                let rest =
                    engine.transcribe_in(&rec.finish_since(done.until), done.lang.or(chosen))?;
                Ok::<_, String>(voice::joined(&done.text, &rest))
            });
            match r.await {
                Ok(Ok(text)) => json!({ "ok": true, "text": text }),
                Ok(Err(e)) | Err(e) => super::fail(e),
            }
        }
        "voice:speak" => {
            let Some(text) = payload
                .get("text")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty() && t.chars().count() <= speech::TEXT_MAX)
                .map(String::from)
            else {
                return Some(Ok(super::fail("Invalid request")));
            };
            let rate = {
                let store = app.state::<super::config::Store>();
                let store = store.0.lock().unwrap();
                prefs::number(&store.get().settings.prefs, "readSpeed").clamp(50, 200) as u32
            };
            let speaker = v.speaker.clone();
            match blocking(move || speaker.speak(speech::Os::current(), &text, rate)).await {
                Ok(Ok(stopped)) => json!({ "ok": true, "stopped": stopped }),
                Ok(Err(SpeakError::Unavailable)) => json!({
                    "ok": false,
                    "code": "unavailable",
                    "error": "No speech voice on this computer"
                }),
                Ok(Err(SpeakError::Failed(e))) | Err(e) => super::fail(e),
            }
        }
        "voice:stopSpeaking" => {
            v.speaker.stop();
            super::ok()
        }
        "voice:cancel" => {
            v.live.lock().unwrap().take();
            v.rec.lock().unwrap().take();
            super::ok()
        }
        _ => return None,
    }))
}

//! Voice typing (#194; desktop-rs `ipc/voice.rs`), the app-wide side: one microphone and one
//! speech model for every chat box. The engine is `wraithgrid-voice` (shared with the Tauri app:
//! the model in `~/.wraithgrid/models`, Whisper on this computer). The recording's level, live
//! words and time limit are kept here for the box that started it to read on its tick
//! (`chat_view/voice.rs`); the blocking calls run on the background executor.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::*;
use wraithgrid_voice::{self as engine, Engine, Live, Recording};

#[derive(Default)]
pub struct VoiceHub {
    rec: Mutex<Option<Recording>>,
    live: Mutex<Option<Live>>,
    engine: Arc<Engine>,
    downloading: AtomicBool,
    cancel: Arc<AtomicBool>,
    /// The mic level (f32 bits), the words heard so far, and the time limit reached.
    level: Arc<AtomicU32>,
    partial: Arc<Mutex<String>>,
    ended: Arc<AtomicBool>,
    done: AtomicU64,
    total: AtomicU64,
    /// The chat box recording (one at a time: a new one replaces it).
    owner: Mutex<Option<String>>,
}

#[derive(Clone, Default)]
pub struct VoiceGlobal(pub Arc<VoiceHub>);

impl Global for VoiceGlobal {}

pub fn hub(cx: &mut App) -> Arc<VoiceHub> {
    cx.default_global::<VoiceGlobal>().0.clone()
}

/// Why a recording didn't start.
pub enum StartError {
    /// The speech model isn't downloaded.
    NoModel,
    Failed(String),
}

impl VoiceHub {
    pub fn model_bytes() -> u64 {
        engine::MODEL_BYTES
    }

    pub fn downloading(&self) -> bool {
        self.downloading.load(Ordering::SeqCst)
    }

    pub fn recording(&self) -> bool {
        self.rec.lock().unwrap().is_some()
    }

    pub fn owner(&self) -> Option<String> {
        self.owner.lock().unwrap().clone()
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    pub fn partial(&self) -> String {
        self.partial.lock().unwrap().clone()
    }

    /// The recording hit its time limit (once).
    pub fn take_ended(&self) -> bool {
        self.ended.swap(false, Ordering::SeqCst)
    }

    pub fn progress(&self) -> (u64, u64) {
        (
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }

    /// Opens the microphone and starts the live pass (blocking). `owner`: the chat box's pane.
    pub fn start(
        &self,
        owner: &str,
        translate: bool,
        lang: Option<&'static str>,
    ) -> Result<(), StartError> {
        engine::cpu_supported().map_err(StartError::Failed)?;
        if !engine::model_ready() {
            return Err(StartError::NoModel);
        }
        self.engine.set_translate(translate);
        // A new recording replaces one left running (another chat's box).
        self.live.lock().unwrap().take();
        self.rec.lock().unwrap().take();
        self.level.store(0f32.to_bits(), Ordering::Relaxed);
        self.partial.lock().unwrap().clear();
        self.ended.store(false, Ordering::SeqCst);
        let (level, ended) = (self.level.clone(), self.ended.clone());
        let rec = engine::record(
            move |l| level.store(l.to_bits(), Ordering::Relaxed),
            move || ended.store(true, Ordering::SeqCst),
        )
        .map_err(StartError::Failed)?;
        // Load the model while the user talks, so the first words show sooner.
        let warm = self.engine.clone();
        let _ = std::thread::Builder::new()
            .name("voice-warm".into())
            .spawn(move || {
                let _ = warm.warm();
            });
        let partial = self.partial.clone();
        let live = engine::live(self.engine.clone(), rec.tap(), lang, move |text| {
            *partial.lock().unwrap() = text.to_string();
        });
        *self.live.lock().unwrap() = Some(live);
        *self.rec.lock().unwrap() = Some(rec);
        *self.owner.lock().unwrap() = Some(owner.to_string());
        Ok(())
    }

    /// Stops and writes it all down (blocking): what the live pass kept, plus the rest.
    pub fn stop(&self, chosen: Option<&'static str>) -> Result<String, String> {
        let rec = self.rec.lock().unwrap().take().ok_or("Not recording.")?;
        let live = self.live.lock().unwrap().take();
        self.owner.lock().unwrap().take();
        let done = live.map(Live::finish).unwrap_or_default();
        let rest = self
            .engine
            .transcribe_in(&rec.finish_since(done.until), done.lang.or(chosen))?;
        Ok(engine::joined(&done.text, &rest))
    }

    /// Stops without writing anything.
    pub fn cancel(&self) {
        self.live.lock().unwrap().take();
        self.rec.lock().unwrap().take();
        self.owner.lock().unwrap().take();
    }

    /// Downloads the model (blocking); progress is read with `progress`.
    pub fn download(&self) -> Result<(), String> {
        if engine::model_ready() {
            return Ok(());
        }
        if self.downloading.swap(true, Ordering::SeqCst) {
            return Err("The speech model is already downloading.".into());
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.done.store(0, Ordering::Relaxed);
        self.total.store(engine::MODEL_BYTES, Ordering::Relaxed);
        let r = engine::download_model(&self.cancel, |done, total| {
            self.done.store(done, Ordering::Relaxed);
            self.total.store(total, Ordering::Relaxed);
        });
        self.downloading.store(false, Ordering::SeqCst);
        r
    }

    pub fn cancel_download(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// Frees the model once idle for Settings' time (`voiceUnload`; by default it stays).
    pub fn unload_if_idle(&self, choice: &str) -> bool {
        self.engine
            .unload_if_idle(engine::unload_after(choice), self.recording())
    }
}

/// Settings → voiceLanguage; None: detected.
pub fn language(choice: &str) -> Option<&'static str> {
    engine::language(choice)
}

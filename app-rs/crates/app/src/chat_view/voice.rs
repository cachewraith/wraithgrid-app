//! Voice typing in the chat box (#194; `Composer.tsx`, `VoiceRecorder.tsx`, `lib/voice.ts`):
//! the mic button (or Ctrl+Shift+M) records; the input row becomes a waveform with the time, ✕
//! and ✓, the words heard so far faintly above it. ✓ (or Enter) writes it all down where the
//! caret was, never sent by itself; ✕ (or Esc) throws it away. The first use offers the speech
//! model's download. The microphone and model are app-wide (`crate::voice`).

use std::time::{Duration, Instant};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::ChatView;
use crate::a11y::A11y as _;
use crate::voice::{hub, StartError, VoiceHub};

/// How often the waveform takes a reading: it scrolls even while the level holds.
const WAVE_TICK: Duration = Duration::from_millis(90);
/// Bars the waveform keeps: enough for a wide box; a narrow one shows the newest that fit.
pub const WAVE_BARS: usize = 160;
/// The live words type out at least this fast (characters a second)…
const TYPE_MIN_CPS: f32 = 30.;
/// …and faster when behind, so they never trail what was heard by more than about this.
const TYPE_CATCH_UP_MS: f32 = 350.;

/// Voice typing's settings (Settings → Chat), set by the window from its config.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoicePrefs {
    pub language: String,
    pub translate: bool,
    pub fillers: bool,
}

impl Global for VoicePrefs {}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum VoiceState {
    #[default]
    Idle,
    /// The model isn't downloaded: the bar offers it.
    Offer,
    Downloading,
    Recording(Instant),
    Transcribing,
    Error(String),
}

#[derive(Default)]
pub(super) struct VoiceUi {
    pub state: VoiceState,
    bars: Vec<f32>,
    /// The words heard, and how many of them are typed out so far.
    live: String,
    shown: f32,
    /// The box's caret when recording started: the words go in there.
    at: Option<(usize, usize)>,
    tick: Option<Task<()>>,
    hooked: bool,
}

impl VoiceUi {
    pub fn busy(&self) -> bool {
        matches!(
            self.state,
            VoiceState::Recording(_) | VoiceState::Transcribing
        )
    }
}

impl ChatView {
    fn voice_prefs(cx: &App) -> VoicePrefs {
        cx.try_global::<VoicePrefs>().cloned().unwrap_or_default()
    }

    /// The mic button and the shortcut: start, write it down, or download the model.
    pub fn voice_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.voice.state {
            VoiceState::Recording(_) => self.voice_finish(window, cx),
            VoiceState::Idle | VoiceState::Error(_) => self.voice_start(window, cx),
            VoiceState::Offer => self.voice_download(window, cx),
            VoiceState::Downloading | VoiceState::Transcribing => {}
        }
    }

    /// Esc / ✕: stops without writing anything; closes the offer or an error.
    pub(super) fn voice_cancel(&mut self, cx: &mut Context<Self>) {
        let h = hub(cx);
        match self.voice.state {
            VoiceState::Transcribing => return,
            VoiceState::Recording(_) => h.cancel(),
            VoiceState::Downloading => h.cancel_download(),
            _ => {}
        }
        self.voice_reset(cx);
    }

    fn voice_reset(&mut self, cx: &mut Context<Self>) {
        self.voice.state = VoiceState::Idle;
        self.voice.tick = None;
        self.voice.bars.clear();
        self.voice.live.clear();
        self.voice.shown = 0.;
        self.voice.at = None;
        cx.notify();
    }

    fn voice_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let h = hub(cx);
        let prefs = Self::voice_prefs(cx);
        let pane = self.pane_id.clone();
        let (text, caret) = self.box_state(cx);
        let sel = self.composer.read(cx).selected_range();
        let (a, b) = if sel.is_empty() {
            (caret, caret)
        } else {
            (sel.start.min(text.len()), sel.end.min(text.len()))
        };
        if !self.voice.hooked {
            // A chat box going away mid-recording lets the microphone go.
            self.voice.hooked = true;
            let pane = self.pane_id.clone();
            cx.on_release(move |_, cx| {
                let h = hub(cx);
                if h.owner().as_deref() == Some(pane.as_str()) {
                    h.cancel();
                }
            })
            .detach();
        }
        let started = cx.background_spawn({
            let h = h.clone();
            async move {
                h.start(
                    &pane,
                    prefs.translate,
                    crate::voice::language(&prefs.language),
                )
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = started.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(()) => {
                        this.voice.at = Some((a, b));
                        this.voice.bars.clear();
                        this.voice.live.clear();
                        this.voice.shown = 0.;
                        this.voice.state = VoiceState::Recording(Instant::now());
                        this.voice_ticking(window, cx);
                        // The keyboard stays in the box: Enter, Esc and the shortcut.
                        this.composer.read(cx).focus_handle(cx).focus(window, cx);
                    }
                    Err(StartError::NoModel) => {
                        this.voice.state = if h.downloading() {
                            this.voice_ticking(window, cx);
                            VoiceState::Downloading
                        } else {
                            VoiceState::Offer
                        };
                    }
                    Err(StartError::Failed(e)) => this.voice.state = VoiceState::Error(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// While recording or downloading: the level, the words, the progress, the time limit.
    fn voice_ticking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.tick = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(WAVE_TICK).await;
            let go = this
                .update_in(cx, |this, window, cx| this.voice_tick(window, cx))
                .unwrap_or(false);
            if !go {
                break;
            }
        }));
    }

    fn voice_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let h = hub(cx);
        match self.voice.state {
            VoiceState::Recording(_) => {
                // Another box took the microphone.
                if h.owner().as_deref() != Some(self.pane_id.as_str()) {
                    self.voice_reset(cx);
                    return false;
                }
                push_level(&mut self.voice.bars, h.level(), WAVE_BARS);
                let live = h.partial();
                if live != self.voice.live {
                    // A reading that changes earlier words changes them in place.
                    self.voice.shown = self.voice.shown.min(live.chars().count() as f32);
                    self.voice.live = live;
                }
                let target = self.voice.live.chars().count() as f32;
                self.voice.shown = if crate::motion::ms(100).is_none() {
                    target
                } else {
                    type_ahead(self.voice.shown, target, WAVE_TICK.as_millis() as f32)
                };
                if h.take_ended() {
                    // Hit the time limit: write down what was said so far.
                    self.voice_finish(window, cx);
                    return false;
                }
                cx.notify();
                true
            }
            VoiceState::Downloading => {
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// ✓ / Enter: the words written down at the caret, for the user to edit and send.
    pub(super) fn voice_finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.state = VoiceState::Transcribing;
        self.voice.tick = None;
        let h = hub(cx);
        let prefs = Self::voice_prefs(cx);
        let chosen = crate::voice::language(&prefs.language);
        let done = cx.background_spawn(async move { h.stop(chosen) });
        cx.spawn_in(window, async move |this, cx| {
            let r = done.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let at = this.voice.at.take();
                match r {
                    Err(e) => {
                        this.voice_reset(cx);
                        this.voice.state = VoiceState::Error(e);
                    }
                    Ok(text) => {
                        let text = if prefs.fillers {
                            drop_fillers(&text)
                        } else {
                            text
                        };
                        this.voice_reset(cx);
                        let (now, caret) = this.box_state(cx);
                        let (a, b) = at.unwrap_or((caret, caret));
                        let (next, caret) = insert_spoken(&now, a, b, &text);
                        if next != now {
                            this.set_box(next, Some(caret), window, cx);
                        }
                    }
                }
                this.composer.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn voice_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let h = hub(cx);
        self.voice.state = VoiceState::Downloading;
        self.voice_ticking(window, cx);
        let got = cx.background_spawn(async move { h.download() });
        cx.spawn_in(window, async move |this, cx| {
            let r = got.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.voice.tick = None;
                match r {
                    // Downloaded: start listening right away, which is what the click was for.
                    Ok(()) => {
                        this.voice.state = VoiceState::Idle;
                        this.voice_start(window, cx);
                    }
                    Err(e) if e.to_lowercase().contains("cancel") => this.voice_reset(cx),
                    Err(e) => this.voice.state = VoiceState::Error(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Keys while recording or writing it down are held (the box changes once, on ✓); Enter and
    /// Esc come as the box's actions (`composer_events`, `composer_nav`). True when taken.
    pub(super) fn voice_key(&mut self, e: &KeyDownEvent) -> bool {
        let k = &e.keystroke;
        let shortcut = k.key.eq_ignore_ascii_case("m")
            && k.modifiers.shift
            && (k.modifiers.control || k.modifiers.platform);
        let action_key = matches!(k.key.as_str(), "enter" | "escape");
        self.voice.busy() && !shortcut && !action_key
    }

    /// Debug builds' chat script: the voice typing look without a microphone (`voice=rec`,
    /// `transcribing`, `offer`, `downloading`, `error:<message>`).
    pub(super) fn debug_voice(&mut self, arg: &str, cx: &mut Context<Self>) {
        let wave = |n: usize| -> Vec<f32> {
            (0..n)
                .map(|i| (0.35 + 0.3 * ((i as f32) * 0.7).sin() * ((i as f32) * 0.13).cos()).abs())
                .collect()
        };
        self.voice.state = match arg.split_once(':').map_or(arg, |(k, _)| k) {
            "rec" => {
                self.voice.bars = wave(WAVE_BARS);
                self.voice.live = "so the menu should open under the box when".into();
                self.voice.shown = self.voice.live.chars().count() as f32;
                VoiceState::Recording(Instant::now() - Duration::from_secs(7))
            }
            "transcribing" => {
                self.voice.bars = wave(WAVE_BARS);
                VoiceState::Transcribing
            }
            "offer" => VoiceState::Offer,
            "downloading" => VoiceState::Downloading,
            "error" => VoiceState::Error(
                arg.split_once(':')
                    .map_or("No microphone was found.", |(_, m)| m)
                    .to_string(),
            ),
            _ => VoiceState::Idle,
        };
        cx.notify();
    }

    /// The mic button, beside Send (`.cc-btn.mic`): click and the mic gives way to a stop
    /// square; listening, an arc of light orbits it and a glow behind it swells with how loud it
    /// hears you; writing it down, the arc keeps turning, grey and dimmed.
    pub(super) fn mic_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let listening = matches!(self.voice.state, VoiceState::Recording(_));
        let wait = matches!(self.voice.state, VoiceState::Transcribing);
        let off = wait || matches!(self.voice.state, VoiceState::Downloading);
        // `--lvl`: the level, lifted (speech sits low), 0–1.
        let level = if listening {
            (hub(cx).level() * 4.).min(1.)
        } else {
            0.
        };
        let red = theme.danger;
        let (fa, fill2) = (crate::theme::faint(cx), crate::page::pal(cx).fill2);
        // `::after`: a radial glow of 40% `--err`, scaled 0.9–1.6 with the level (34px at 1).
        let glow = listening.then(|| {
            let s = 34. * (0.9 + 0.7 * level);
            let core = s * 0.4;
            div()
                .absolute()
                .left(px((30. - core) / 2.))
                .top(px((30. - core) / 2.))
                .size(px(core))
                .rounded_full()
                .shadow(vec![BoxShadow {
                    color: red.opacity(0.4),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(s * 0.3),
                    spread_radius: px(s * 0.1),
                    inset: false,
                }])
        });
        // `::before`: the orbit, 3px outside the button, 1.75px thick; 1.3s a turn, or 0.8s
        // grey at 70% while it writes it down.
        let orbit = (listening || wait).then(|| {
            let (color, ms) = if wait {
                (theme.muted_foreground.opacity(0.7), 800)
            } else {
                (red, 1300)
            };
            div()
                .absolute()
                .left(px(-3.))
                .top(px(-3.))
                .child(crate::motion::orbit(
                    &format!("mic-orbit-{}-{wait}", self.pane_id),
                    36.,
                    1.75,
                    color,
                    ms,
                ))
        });
        div()
            .id(SharedString::from(format!("mic-{}", self.pane_id)))
            .a11y_toggle(
                if listening {
                    "Stop voice typing"
                } else {
                    "Voice typing"
                },
                listening,
            )
            // `.cc-btn.mic`: 30px, radius 8, `--fa`; hover `--fill2`; on: 16% `--err` in `--err`.
            .relative()
            .flex_none()
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .when(listening, |d| d.bg(red.opacity(0.16)))
            .when(!off && !listening, |d| d.hover(move |d| d.bg(fill2)))
            .when(!off, |d| d.cursor_pointer())
            .when(off, |d| d.opacity(0.4))
            .tooltip(|window, cx| {
                // `SHORTCUT_HINT.voice`: ⌘⇧M on a Mac.
                let tip = if cfg!(target_os = "macos") {
                    "Voice typing (⌘⇧M): speak, then ✓ to write it in the box"
                } else {
                    "Voice typing (Ctrl+Shift+M): speak, then ✓ to write it in the box"
                };
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .children(glow)
            .children(orbit)
            .child(if listening {
                // `.mic-stop`: 10px, radius 3, scaled 1–1.3 with the level; it pops in.
                let s = 10. * (1. + 0.3 * level);
                crate::motion::pop_in(
                    div().size(px(s)).rounded(px(3.)).bg(red),
                    SharedString::from(format!("mic-stop-{}", self.pane_id)),
                    320,
                )
            } else {
                super::ic::ic("Mic", 14., fa)
            })
            .when(!off, |d| {
                d.on_click(cx.listener(|this, _, window, cx| this.voice_toggle(window, cx)))
            })
            .into_any_element()
    }

    /// Over the input row while recording or writing it down (`VoiceRecorder`, `.cc-rec`):
    /// the words heard so far, faint, over a 28px waveform in `--mu` (newest on the right), the
    /// time or an 11px spinner with "Transcribing…", then ✕ and ✓. Writing it down, the
    /// waveform settles flat over 0.4s.
    pub(super) fn voice_recorder(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let since = match self.voice.state {
            VoiceState::Recording(t) => Some(t),
            VoiceState::Transcribing => None,
            _ => return None,
        };
        let theme = cx.theme().clone();
        let p = crate::page::pal(cx);
        let line2 = theme.foreground.opacity(0.13);
        let shown: String = self
            .voice
            .live
            .chars()
            .take(self.voice.shown.floor() as usize)
            .collect();
        let tail = live_tail(&shown, 90);
        let mu = p.mu;
        let bar = move |h: f32| {
            div()
                .flex_none()
                .w(px(2.))
                .h(relative(h))
                .rounded(px(1.))
                .bg(mu)
        };
        let wave = div()
            .h(px(28.))
            .w_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(2.));
        let wave = if since.is_some() {
            wave.children(self.voice.bars.iter().map(|b| bar(b.max(0.08))))
                .into_any_element()
        } else {
            // `.cc-rec.settling`: every bar to 8% over 0.4s on the UI ease.
            let bars = self.voice.bars.clone();
            crate::motion::animate(
                wave,
                SharedString::from(format!("rec-settle-{}", self.pane_id)),
                400,
                crate::motion::ui_ease(),
                move |el, t| {
                    el.children(
                        bars.iter()
                            .map(|b| bar(b.max(0.08) + (0.08 - b.max(0.08)) * t)),
                    )
                },
            )
        };
        // `.cc-rec-status`: 12px `--fa`, tabular figures, 6px apart.
        let status = div()
            .id(SharedString::from(format!("rec-status-{}", self.pane_id)))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(p.fa)
            .font_features(FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
            .role(Role::Status)
            .map(|d| match since {
                Some(t) => d.child(clock(t.elapsed().as_millis() as u64)),
                // `.cc-rec-spin`: 11px, a 1.5px `--line2` ring with its top in `--mu`, 0.8s.
                None => d
                    .child(crate::page::ring(
                        SharedString::from(format!("rec-spin-{}", self.pane_id)),
                        11.,
                        line2,
                        p.mu,
                        800,
                    ))
                    .child("Transcribing…"),
            });
        // `.cc-rec-btn`: 30px round, a 1px `--line2` ring, a 12px icon in `--mu`; hover
        // `--raise` with `--tx`; `.done` on `--tx` in `--bg` (hover at 85%); disabled at 40%.
        let rec_btn = |id: &str, label: &'static str, tip: &'static str| {
            div()
                .id(SharedString::from(format!("{id}-{}", self.pane_id)))
                .a11y_button(label)
                .flex_none()
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
                .when(since.is_none(), |d| d.opacity(0.4))
        };
        let raise = theme.muted;
        let cancel = rec_btn("rec-x", "Cancel voice typing (Esc)", "Cancel (Esc)")
            .border_1()
            .border_color(line2)
            .when(since.is_some(), |d| {
                d.cursor_pointer()
                    .hover(move |d| d.bg(raise))
                    .on_click(cx.listener(|this, _, _, cx| this.voice_cancel(cx)))
            })
            .child(super::ic::ic("Close", 12., p.mu));
        let done = rec_btn("rec-ok", "Done: write it down (Enter)", "Done (Enter)")
            .bg(p.tx)
            .when(since.is_some(), |d| {
                d.cursor_pointer()
                    .hover(|d| d.opacity(0.85))
                    .on_click(cx.listener(|this, _, window, cx| this.voice_finish(window, cx)))
            })
            .child(super::ic::ic("Check", 12., p.bg));
        // From the text row's top to the box's bottom (`--rec-top`), so the box keeps its
        // height; the whole box before the text row is measured.
        let r = self.geo.get();
        let top = if r.text.size.height > px(0.) && r.boxed.size.height > px(0.) {
            (f32::from(r.text.top()) - f32::from(r.boxed.top()) - 1.).max(0.)
        } else {
            0.
        };
        Some(crate::motion::animate(
            div()
                .id(SharedString::from(format!("rec-{}", self.pane_id)))
                .role(Role::Group)
                .aria_label("Voice typing")
                .absolute()
                .top(px(top))
                .left_0()
                .right_0()
                .bottom_0()
                .min_h(px(44.))
                .occlude()
                .rounded(px(15.))
                .bg(theme.popover)
                .flex()
                .items_center()
                .gap(px(10.))
                .pl(px(14.))
                .pr(px(8.))
                .py(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(4.))
                        .when(!tail.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.fa)
                                    .truncate()
                                    .child(tail),
                            )
                        })
                        .child(wave),
                )
                .child(status)
                .child(cancel)
                .child(done),
            SharedString::from(format!("rec-in-{}", self.pane_id)),
            150,
            crate::motion::ease_out(),
            |el, t| el.opacity(t),
        ))
    }

    /// The bar over the text (`.cc-voice`): the model's download offer, its progress, or an
    /// error; 6px 10px on `--raise`, radius 8, 12px `--fa`. A microphone error has Settings
    /// (Settings → Chat, where the microphone is chosen) beside Dismiss.
    pub(super) fn voice_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::page::{btn, Btn};
        let theme = cx.theme().clone();
        let p = crate::page::pal(cx);
        let small = |id: &str, label: &'static str, kind: Btn, cx: &App| {
            btn(
                SharedString::from(format!("{id}-{}", self.pane_id)),
                label,
                None,
                kind,
                true,
                true,
                cx,
            )
        };
        let row = div()
            .id(SharedString::from(format!("voice-bar-{}", self.pane_id)))
            .role(Role::Status)
            .mb(px(6.))
            .px(px(10.))
            .py(px(6.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(theme.muted)
            .text_size(px(12.))
            .line_height(relative(1.4))
            .text_color(p.fa);
        // `.cc-voice > span:first-child`: flex 1 1 200px.
        let lead = |d: Div| d.flex_1().min_w(px(200.));
        let el = match &self.voice.state {
            VoiceState::Offer => row
                .child(lead(div()).child(format!(
                    "Voice typing runs on this computer and needs a speech model, downloaded once ({}).",
                    megabytes(VoiceHub::model_bytes())
                )))
                .child(small("voice-dl", "Download", Btn::Primary, cx).on_click(
                    cx.listener(|this, _, window, cx| this.voice_toggle(window, cx)),
                ))
                .child(small("voice-later", "Not now", Btn::Ghost, cx).on_click(
                    cx.listener(|this, _, _, cx| this.voice_cancel(cx)),
                )),
            VoiceState::Downloading => {
                let (done, total) = hub(cx).progress();
                let pct = percent(done, total);
                row.child(lead(div()).child(format!("Downloading the speech model… {pct}%")))
                    // `.cc-voice-bar`: 120×4, radius 2, `--sel` with an `--acc` fill.
                    .child(
                        div()
                            .flex_none()
                            .w(px(120.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .overflow_hidden()
                            .bg(theme.selection)
                            .child(
                                div()
                                    .h_full()
                                    .bg(theme.caret)
                                    .w(relative(pct as f32 / 100.)),
                            ),
                    )
                    .child(small("voice-stop-dl", "Cancel", Btn::Ghost, cx).on_click(
                        cx.listener(|this, _, _, cx| this.voice_cancel(cx)),
                    ))
            }
            VoiceState::Error(e) => row
                .child(lead(div()).text_color(theme.danger).child(e.clone()))
                .when(mic_error(e), |d| {
                    d.child(small("voice-settings", "Settings", Btn::Ghost, cx).on_click(
                        cx.listener(|_, _, _, cx| {
                            cx.emit(super::ChatViewEvent::OpenSettings("chat"))
                        }),
                    ))
                })
                .child(small("voice-ok", "Dismiss", Btn::Ghost, cx).on_click(
                    cx.listener(|this, _, _, cx| this.voice_cancel(cx)),
                )),
            _ => return None,
        };
        Some(el.into_any_element())
    }
}

/// A voice error about the microphone (`/microphone/i`): its bar offers Settings.
pub fn mic_error(message: &str) -> bool {
    message.to_lowercase().contains("microphone")
}

// ---- the pure parts (`lib/voice.ts`) --------------------------------------------------------

/// Puts `spoken` where the caret (or selection) `a..b` is, with a space on each side only where
/// words would otherwise run together. The new text and the caret after it.
pub fn insert_spoken(text: &str, a: usize, b: usize, spoken: &str) -> (String, usize) {
    let words = spoken.trim();
    let floor = |i: usize| {
        let mut i = i.min(text.len());
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let a = floor(a);
    let b = floor(b.max(a));
    if words.is_empty() {
        return (text.to_string(), b);
    }
    let (before, after) = (&text[..a], &text[b..]);
    let lead = if !before.is_empty() && !before.ends_with(char::is_whitespace) {
        " "
    } else {
        ""
    };
    let trail = match after.chars().next() {
        Some(c) if !c.is_whitespace() && !".,!?;:)]}".contains(c) => " ",
        _ => "",
    };
    let head = format!("{before}{lead}{words}{trail}");
    let caret = head.len();
    (head + after, caret)
}

/// 0:07, 1:30
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// 190 MB
pub fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes as f64 / 1_000_000.).round() as u64)
}

pub fn percent(done: u64, total: u64) -> u64 {
    (done * 100).checked_div(total).map_or(0, |p| p.min(100))
}

/// One step of typing the words heard: from `shown` characters toward `target`, `dt_ms` later.
pub fn type_ahead(shown: f32, target: f32, dt_ms: f32) -> f32 {
    if shown >= target {
        return target;
    }
    let cps = TYPE_MIN_CPS.max((target - shown) * 1000. / TYPE_CATCH_UP_MS);
    target.min(shown + cps * dt_ms.max(0.) / 1000.)
}

/// One more reading on the waveform: the level (speech sits low, so it is lifted) joins at the
/// right and the oldest drops off the left.
pub fn push_level(bars: &mut Vec<f32>, level: f32, max: usize) {
    let lifted = (level.max(0.) * 4.).sqrt().clamp(0., 1.);
    bars.push(if lifted.is_finite() { lifted } else { 0. });
    if bars.len() > max {
        let cut = bars.len() - max;
        bars.drain(..cut);
    }
}

/// The tail of the live words that fits one faint line above the waveform.
pub fn live_tail(text: &str, max: usize) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = t.chars().count();
    if n <= max {
        return t;
    }
    let cut: String = t.chars().skip(n - max).collect();
    match cut.find(' ') {
        Some(i) if cut[..i].chars().count() < 20 => format!("…{}", &cut[i + 1..]),
        _ => format!("…{cut}"),
    }
}

/// "um", "uh", "erm", "ah", "hmm" as whole words (`FILLER`).
fn is_filler(w: &str) -> bool {
    let w = w.to_lowercase();
    let runs = |s: &str, pat: &[(char, bool)]| -> bool {
        // Each (letter, may be absent) in order, each present one repeated one or more times.
        let mut it = s.chars().peekable();
        for (c, optional) in pat {
            let mut n = 0;
            while it.peek() == Some(c) {
                it.next();
                n += 1;
            }
            if n == 0 && !optional {
                return false;
            }
        }
        it.next().is_none()
    };
    runs(&w, &[('u', false), ('m', false)])
        || runs(&w, &[('u', false), ('h', false), ('m', true)])
        || runs(&w, &[('e', false), ('r', false), ('m', false)])
        || runs(&w, &[('a', false), ('h', false)])
        || runs(&w, &[('h', false), ('m', false)])
}

/// The dictated text without standalone fillers, commas around them tidied: "So, um, we ship"
/// → "So, we ship"; "Um, so" → "So"; "ship, uh." → "ship.".
pub fn drop_fillers(text: &str) -> String {
    const OPEN: &str = "([\"'“‘";
    const CLOSE: &str = ".,!?;:…)]\"'”’";
    let mut out: Vec<String> = Vec::new();
    let mut capital = false;
    for w in text.split_whitespace() {
        let body = w.trim_start_matches(|c| OPEN.contains(c));
        let core = body.trim_end_matches(|c| CLOSE.contains(c));
        let tail = &body[core.len()..];
        if !is_filler(core) {
            out.push(if capital {
                let mut done = false;
                w.chars()
                    .map(|c| {
                        if !done && c.is_alphabetic() {
                            done = true;
                            c.to_uppercase().collect::<String>()
                        } else {
                            c.to_string()
                        }
                    })
                    .collect()
            } else {
                w.to_string()
            });
            capital = false;
            continue;
        }
        let last = out.len().checked_sub(1);
        // A sentence it started now starts with the next word, as written.
        let ended = last.is_none_or(|l| out[l].ends_with(['.', '!', '?', '…']));
        if ended && core.chars().next().is_some_and(char::is_uppercase) {
            capital = true;
        }
        // A sentence it ended ends on the word before it.
        let end = tail.replace(',', "");
        if let (false, Some(l)) = (end.is_empty(), last) {
            let w = out[l].trim_end_matches([',', ';', ':']).to_string();
            out[l] = w + &end;
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::{
        clock, drop_fillers, insert_spoken, live_tail, mic_error, percent, push_level, type_ahead,
    };
    use core::prelude::v1::test;

    #[test]
    fn spoken_words_go_in_at_the_caret_with_spaces_only_where_needed() {
        assert_eq!(insert_spoken("", 0, 0, " hello "), ("hello".into(), 5));
        assert_eq!(
            insert_spoken("say now", 3, 3, "it"),
            ("say it now".into(), 6)
        );
        assert_eq!(insert_spoken("end.", 3, 3, "x"), ("end x.".into(), 5));
        assert_eq!(insert_spoken("a b", 1, 1, ""), ("a b".into(), 1));
        assert_eq!(insert_spoken("hello", 0, 5, "bye"), ("bye".into(), 3));
    }

    #[test]
    fn fillers_go_and_sentences_stay_right() {
        assert_eq!(drop_fillers("So, um, we ship"), "So, we ship");
        assert_eq!(drop_fillers("Um, so"), "So");
        assert_eq!(drop_fillers("ship, uh."), "ship.");
        assert_eq!(drop_fillers("an umbrella ahead"), "an umbrella ahead");
        assert_eq!(drop_fillers("Hmm. Ahh well"), "Well");
    }

    #[test]
    fn a_microphone_error_offers_settings() {
        assert!(mic_error("No microphone was found."));
        assert!(mic_error("The Microphone is busy"));
        assert!(!mic_error("The speech model could not be read."));
    }

    #[test]
    fn small_labels() {
        assert_eq!(clock(7_400), "0:07");
        assert_eq!(clock(90_000), "1:30");
        assert_eq!(percent(50, 200), 25);
        assert_eq!(percent(5, 0), 0);
        assert_eq!(live_tail("a  b", 90), "a b");
        let long = "word ".repeat(40);
        assert!(live_tail(&long, 90).starts_with('…'));
    }

    #[test]
    fn the_waveform_scrolls_and_typing_catches_up() {
        let mut bars = vec![];
        for _ in 0..5 {
            push_level(&mut bars, 0.25, 3);
        }
        assert_eq!(bars, vec![1., 1., 1.]);
        assert_eq!(type_ahead(10., 5., 16.), 5.);
        assert!(type_ahead(0., 100., 90.) > 25.);
        assert!(type_ahead(0., 2., 1000.) <= 2.);
    }
}

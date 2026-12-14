//! Notification sounds (#193, #196; `lib/sounds.ts` + `lib/notify-rules.ts`): short tones made
//! here as a small WAV, so no files ship and no audio library is linked; the system's own
//! player says it (paplay / pw-play / aplay, afplay, PowerShell's SoundPlayer). Warm (the
//! default) rises when a chat is done, taps twice when one needs you, falls near a limit; Soft
//! and Chime are plain beeps. And when a notification or its sound may come at all.

use std::f32::consts::PI;
use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Map, Value};

const RATE: u32 = 44_100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEvent {
    Done,
    Ask,
    Limit,
}

/// [semitones from the base note, start in seconds] per event (`PATTERNS`).
fn pattern(e: SoundEvent) -> [(f32, f32); 2] {
    match e {
        SoundEvent::Done => [(0., 0.), (7., 0.13)],
        SoundEvent::Ask => [(5., 0.), (5., 0.17)],
        SoundEvent::Limit => [(0., 0.), (-5., 0.16)],
    }
}

fn hz(midi: f32) -> f32 {
    440. * 2f32.powf((midi - 69.) / 12.)
}

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Triangle,
}

/// A tone with a quick linear rise and an exponential fade, added into `out` (`tone`).
#[allow(clippy::too_many_arguments)]
fn tone(out: &mut [f32], wave: Wave, f: f32, at: f32, peak: f32, attack: f32, dur: f32) {
    let start = (at * RATE as f32) as usize;
    let end = (((at + dur + 0.05) * RATE as f32) as usize).min(out.len());
    let floor = 0.0001f32;
    for (i, s) in out.iter_mut().enumerate().take(end).skip(start) {
        let t = (i - start) as f32 / RATE as f32;
        let gain = if t < attack {
            floor + (peak - floor) * t / attack
        } else if t < dur {
            // exponentialRampToValueAtTime: peak → floor between attack and dur.
            peak * (floor / peak).powf((t - attack) / (dur - attack))
        } else {
            floor
        };
        let phase = (f * t).fract();
        let v = match wave {
            Wave::Sine => (2. * PI * phase).sin(),
            Wave::Triangle => 1. - 4. * (phase - 0.5).abs(),
        };
        *s += v * gain;
    }
}

/// A 2nd-order lowpass (WebAudio's BiquadFilter `lowpass`, Q 1) over `x`.
fn lowpass(x: &mut [f32], cutoff: f32) {
    let w0 = 2. * PI * cutoff / RATE as f32;
    // WebAudio's lowpass Q is in dB (default 1): alpha = sin(w0) / (2 · 10^(Q/20)).
    let alpha = w0.sin() / (2. * 10f32.powf(1. / 20.));
    let cos = w0.cos();
    let (b0, b1, b2) = ((1. - cos) / 2., 1. - cos, (1. - cos) / 2.);
    let (a0, a1, a2) = (1. + alpha, -2. * cos, 1. - alpha);
    let (mut x1, mut x2, mut y1, mut y2) = (0f32, 0f32, 0f32, 0f32);
    for s in x.iter_mut() {
        let x0 = *s;
        let y0 = (b0 * x0 + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2) / a0;
        (x2, x1, y2, y1) = (x1, x0, y1, y0);
        *s = y0;
    }
}

/// The samples for `sound` (`warm`, `soft`, `chime`) and `event` at `volume` percent; None
/// for `none`, no volume, or an unknown sound.
pub fn synth(sound: &str, event: SoundEvent, volume: i64) -> Option<Vec<f32>> {
    if volume <= 0 {
        return None;
    }
    let t0 = 0.03;
    let mut out = match sound {
        "warm" => {
            let mut v = vec![0f32; ((t0 + 1.3) * RATE as f32) as usize];
            for (st, dt) in pattern(event) {
                let f = hz(64. + st);
                tone(&mut v, Wave::Triangle, f, t0 + dt, 0.5, 0.04, 0.95);
                tone(&mut v, Wave::Sine, f * 2., t0 + dt, 0.12, 0.05, 0.6);
            }
            lowpass(&mut v, 1100.);
            v
        }
        "soft" | "chime" => {
            let notes: &[f32] = if sound == "soft" {
                &[520.]
            } else {
                &[660., 990.]
            };
            let mut v = vec![0f32; ((t0 + 0.6) * RATE as f32) as usize];
            for (i, f) in notes.iter().enumerate() {
                tone(
                    &mut v,
                    Wave::Sine,
                    *f,
                    t0 + i as f32 * 0.13,
                    0.45,
                    0.005,
                    0.3,
                );
            }
            v
        }
        _ => return None,
    };
    let master = volume.min(100) as f32 / 100. * 0.22;
    for s in out.iter_mut() {
        *s = (*s * master).clamp(-1., 1.);
    }
    Some(out)
}

/// 16-bit mono PCM WAV.
pub fn wav(samples: &[f32]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s * i16::MAX as f32) as i16).to_le_bytes());
    }
    b
}

/// The players to try for a WAV file, in order.
fn players(path: &str) -> Vec<(&'static str, Vec<String>)> {
    if cfg!(target_os = "macos") {
        vec![("afplay", vec![path.into()])]
    } else if cfg!(windows) {
        vec![(
            "powershell.exe",
            vec![
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                "(New-Object Media.SoundPlayer $env:WG_SOUND).PlaySync()".into(),
            ],
        )]
    } else {
        vec![
            ("paplay", vec![path.into()]),
            ("pw-play", vec![path.into()]),
            ("aplay", vec!["-q".into(), path.into()]),
        ]
    }
}

/// Plays `sound`'s version for `event` at `volume` percent, off the UI thread; quietly
/// nothing without a player or an audio device.
pub fn play(sound: &str, event: SoundEvent, volume: i64) {
    let Some(samples) = synth(sound, event, volume) else {
        return;
    };
    std::thread::spawn(move || {
        let file = std::env::temp_dir().join(format!(
            "wraithgrid-sound-{}-{:?}.wav",
            std::process::id(),
            std::thread::current().id()
        ));
        let written = std::fs::File::create(&file).and_then(|mut f| f.write_all(&wav(&samples)));
        if written.is_err() {
            return;
        }
        let path = file.to_string_lossy().into_owned();
        for (program, args) in players(&path) {
            let mut c = Command::new(program);
            c.args(&args)
                .env("WG_SOUND", &path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            }
            match c.status() {
                Ok(s) if s.success() => break,
                _ => continue,
            }
        }
        let _ = std::fs::remove_file(&file);
    });
}

// ---- When (`notify-rules.ts`) ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyKind {
    Finished,
    Approval,
    /// An agent's terminal waits on a sign-in (`notifyLogin`).
    Login,
    Limit,
    Scheduled,
}

fn minutes(hhmm: &str) -> Option<u32> {
    let (h, m) = hhmm.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// The options with their defaults filled in (`parse_prefs`).
pub fn prefs(raw: &Map<String, Value>) -> Map<String, Value> {
    wraithgrid_core::prefs::parse_prefs(Some(&Value::Object(raw.clone())))
}

/// Inside the quiet hours (`now`: minutes since local midnight), which may cross midnight.
pub fn is_quiet(p: &Map<String, Value>, now: u32) -> bool {
    use wraithgrid_core::prefs::text;
    let (Some(from), Some(to)) = (minutes(text(p, "quietFrom")), minutes(text(p, "quietTo")))
    else {
        return false;
    };
    if text(p, "quietHours") == "off" || from == to {
        return false;
    }
    if from < to {
        now >= from && now < to
    } else {
        now >= from || now < to
    }
}

/// `mayNotify`: the popups are on, the kind's switch too, the window is not in front when only
/// background ones are wanted, and the hours aren't quiet (approvals come through).
pub fn may_notify(
    kind: NotifyKind,
    notify_panes: bool,
    p: &Map<String, Value>,
    now: u32,
    window_focused: bool,
) -> bool {
    use wraithgrid_core::prefs::flag;
    if !notify_panes {
        return false;
    }
    let switch = match kind {
        NotifyKind::Finished => Some("notifyFinished"),
        NotifyKind::Approval => Some("notifyApproval"),
        NotifyKind::Login => Some("notifyLogin"),
        NotifyKind::Limit => Some("notifyLimit"),
        NotifyKind::Scheduled => None,
    };
    if switch.is_some_and(|k| !flag(p, k)) {
        return false;
    }
    if flag(p, "notifyBackgroundOnly") && window_focused {
        return false;
    }
    kind == NotifyKind::Approval || !is_quiet(p, now)
}

/// `mayToast`: an in-app note (Settings → In-app notes, #222) for a chat that finished, waits
/// for an approval or nears its limit, while the window is in front; the kind's switch and the
/// quiet hours count, "background only" and the popups' own switch don't.
pub fn may_toast(kind: NotifyKind, p: &Map<String, Value>, now: u32, window_focused: bool) -> bool {
    if !wraithgrid_core::prefs::flag(p, "inAppToasts") || !window_focused {
        return false;
    }
    if matches!(kind, NotifyKind::Scheduled | NotifyKind::Login) {
        return false;
    }
    let mut rules = p.clone();
    rules.insert("notifyBackgroundOnly".into(), Value::Bool(false));
    may_notify(kind, true, &rules, now, false)
}

/// `maySound`: as `mayNotify`, but "background only" is for the popup alone.
pub fn may_sound(kind: NotifyKind, notify_panes: bool, p: &Map<String, Value>, now: u32) -> bool {
    may_notify(kind, notify_panes, p, now, false)
}

/// `alertPlan`'s notification for a newer version or a server note (Settings → Updates →
/// Update alerts `notify`): only where its bar can't be seen (the window in the background),
/// and never in the quiet hours. Once per version is the caller's (`notice_once`).
pub fn may_notify_update(p: &Map<String, Value>, now: u32, window_focused: bool) -> bool {
    wraithgrid_core::prefs::text(p, "updateAlerts") == "notify"
        && !window_focused
        && !is_quiet(p, now)
}

/// Settings → Terminal → Bell (`termBell`): what a terminal's BEL does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BellAction {
    Nothing,
    /// The terminal dims to 45% and comes back over 160 ms.
    Flash,
    /// The soft beep.
    Sound,
}

pub fn bell_action(p: &Map<String, Value>) -> BellAction {
    match wraithgrid_core::prefs::text(p, "termBell") {
        "visual" => BellAction::Flash,
        "sound" => BellAction::Sound,
        _ => BellAction::Nothing,
    }
}

/// `crossedLimit`: the reading went past `warn_at` percent.
pub fn crossed_limit(before: Option<i64>, after: Option<i64>, warn_at: i64) -> bool {
    warn_at > 0 && after.is_some_and(|a| a >= warn_at) && before.is_none_or(|b| b < warn_at)
}

/// Minutes since local midnight, now.
pub fn local_minutes() -> u32 {
    use chrono::Timelike;
    let t = chrono::Local::now();
    t.hour() * 60 + t.minute()
}

#[cfg(test)]
mod tests {
    use super::{
        bell_action, crossed_limit, is_quiet, may_notify, may_notify_update, may_sound, may_toast,
        prefs, synth, wav, BellAction, NotifyKind, SoundEvent,
    };
    use serde_json::{json, Map, Value};

    fn p(v: Value) -> Map<String, Value> {
        prefs(v.as_object().unwrap())
    }

    #[test]
    fn sounds_are_made_for_each_event() {
        let warm = synth("warm", SoundEvent::Done, 60).unwrap();
        assert!(warm.len().abs_diff(58_653) <= 1);
        assert!(warm.iter().all(|s| s.abs() <= 1.));
        assert!(warm.iter().any(|s| s.abs() > 0.01));
        assert_ne!(
            synth("warm", SoundEvent::Ask, 60),
            synth("warm", SoundEvent::Limit, 60)
        );
        assert_eq!(
            synth("chime", SoundEvent::Done, 60),
            synth("chime", SoundEvent::Limit, 60)
        );
        assert!(synth("none", SoundEvent::Done, 60).is_none());
        assert!(synth("soft", SoundEvent::Done, 0).is_none());
        let loud = synth("soft", SoundEvent::Done, 100).unwrap();
        let quiet = synth("soft", SoundEvent::Done, 20).unwrap();
        let peak = |v: &[f32]| v.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak(&loud) > 4. * peak(&quiet));
        let w = wav(&quiet);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + quiet.len() * 2);
    }

    #[test]
    fn quiet_hours_may_cross_midnight() {
        let night = p(json!({ "quietHours": "on", "quietFrom": "22:00", "quietTo": "07:00" }));
        assert!(is_quiet(&night, 23 * 60));
        assert!(is_quiet(&night, 60));
        assert!(!is_quiet(&night, 12 * 60));
        let day = p(json!({ "quietHours": "on", "quietFrom": "09:00", "quietTo": "17:00" }));
        assert!(is_quiet(&day, 10 * 60));
        assert!(!is_quiet(&day, 18 * 60));
        assert!(!is_quiet(&p(json!({})), 23 * 60));
    }

    #[test]
    fn rules_as_in_notify_rules() {
        let at = 12 * 60;
        let on = p(json!({}));
        assert!(may_notify(NotifyKind::Finished, true, &on, at, true));
        assert!(!may_notify(NotifyKind::Finished, false, &on, at, false));
        let off = p(json!({ "notifyFinished": false }));
        assert!(!may_notify(NotifyKind::Finished, true, &off, at, false));
        assert!(may_notify(NotifyKind::Scheduled, true, &off, at, false));
        let bg = p(json!({ "notifyBackgroundOnly": true }));
        assert!(!may_notify(NotifyKind::Approval, true, &bg, at, true));
        // The sound still plays with the window in front.
        assert!(may_sound(NotifyKind::Approval, true, &bg, at));
        let quiet = p(json!({ "quietHours": "on", "quietFrom": "11:00", "quietTo": "13:00" }));
        assert!(!may_notify(NotifyKind::Finished, true, &quiet, at, false));
        assert!(may_notify(NotifyKind::Approval, true, &quiet, at, false));
    }

    #[test]
    fn notes_only_when_asked_and_in_front() {
        let at = 12 * 60;
        let on = p(json!({ "inAppToasts": true, "notifyBackgroundOnly": true }));
        assert!(may_toast(NotifyKind::Finished, &on, at, true));
        assert!(may_toast(NotifyKind::Limit, &on, at, true));
        assert!(!may_toast(NotifyKind::Finished, &on, at, false));
        assert!(!may_toast(NotifyKind::Scheduled, &on, at, true));
        assert!(!may_toast(NotifyKind::Approval, &p(json!({})), at, true));
        let off = p(json!({ "inAppToasts": true, "notifyApproval": false }));
        assert!(!may_toast(NotifyKind::Approval, &off, at, true));
    }

    #[test]
    fn limits_cross_once() {
        assert!(crossed_limit(Some(70), Some(82), 80));
        assert!(!crossed_limit(Some(81), Some(85), 80));
        assert!(crossed_limit(None, Some(90), 80));
        assert!(!crossed_limit(Some(10), Some(90), 0));
        assert!(!crossed_limit(Some(10), None, 80));
    }

    #[test]
    fn sign_in_alerts_follow_their_switch() {
        let at = 12 * 60;
        let on = p(json!({ "inAppToasts": true }));
        assert!(may_notify(NotifyKind::Login, true, &on, at, false));
        let off = p(json!({ "notifyLogin": false }));
        assert!(!may_notify(NotifyKind::Login, true, &off, at, false));
        assert!(!may_sound(NotifyKind::Login, true, &off, at));
        // Not an in-app note (2.16 `mayToast`), and quiet hours hold it.
        assert!(!may_toast(NotifyKind::Login, &on, at, true));
        let quiet = p(json!({ "quietHours": "on", "quietFrom": "11:00", "quietTo": "13:00" }));
        assert!(!may_notify(NotifyKind::Login, true, &quiet, at, false));
    }

    #[test]
    fn update_alerts_as_alert_plan() {
        let at = 12 * 60;
        let notify = p(json!({ "updateAlerts": "notify" }));
        assert!(may_notify_update(&notify, at, false));
        // The bar is in view: no popup.
        assert!(!may_notify_update(&notify, at, true));
        assert!(!may_notify_update(
            &p(json!({ "updateAlerts": "bar" })),
            at,
            false
        ));
        assert!(!may_notify_update(
            &p(json!({ "updateAlerts": "off" })),
            at,
            false
        ));
        let quiet = p(
            json!({ "updateAlerts": "notify", "quietHours": "on", "quietFrom": "11:00", "quietTo": "13:00" }),
        );
        assert!(!may_notify_update(&quiet, at, false));
    }

    #[test]
    fn terminal_bell_setting() {
        assert_eq!(
            bell_action(&p(json!({ "termBell": "off" }))),
            BellAction::Nothing
        );
        assert_eq!(
            bell_action(&p(json!({ "termBell": "visual" }))),
            BellAction::Flash
        );
        assert_eq!(
            bell_action(&p(json!({ "termBell": "sound" }))),
            BellAction::Sound
        );
        assert_eq!(
            bell_action(&p(json!({ "termBell": "loud" }))),
            bell_action(&p(json!({})))
        );
    }
}

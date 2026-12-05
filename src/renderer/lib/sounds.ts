// The notification sounds (#174, #193): short tones made here, so no files are shipped.
// Warm (the default) has three versions: rising when a chat is done, two taps when one needs
// you, falling when an account nears its limit. Soft and Chime stay as they always were.
import type { Prefs } from '@shared/prefs'

export type SoundEvent = 'done' | 'ask' | 'limit'
type Sound = Exclude<Prefs['notifySound'], 'none'>

/** [semitones from the sound's base note, start in seconds] per event. */
export const PATTERNS: Record<SoundEvent, [number, number][]> = {
  done: [
    [0, 0],
    [7, 0.13]
  ],
  ask: [
    [5, 0],
    [5, 0.17]
  ],
  limit: [
    [0, 0],
    [-5, 0.16]
  ]
}

const hz = (midi: number): number => 440 * Math.pow(2, (midi - 69) / 12)

/** A tone with a quick rise and an exponential fade, into `out`. */
function tone(
  ctx: AudioContext,
  out: AudioNode,
  type: OscillatorType,
  f: number,
  at: number,
  peak: number,
  attack: number,
  dur: number
): void {
  const o = ctx.createOscillator()
  const g = ctx.createGain()
  o.type = type
  o.frequency.setValueAtTime(f, at)
  g.gain.setValueAtTime(0.0001, at)
  g.gain.linearRampToValueAtTime(peak, at + attack)
  g.gain.exponentialRampToValueAtTime(0.0001, at + dur)
  o.connect(g)
  g.connect(out)
  o.start(at)
  o.stop(at + dur + 0.05)
}

/** Warm: a soft, rounded pad that swells in, never sharp (E4, through a 1.1 kHz lowpass). */
function warm(ctx: AudioContext, out: AudioNode, event: SoundEvent, t0: number): number {
  const lp = ctx.createBiquadFilter()
  lp.type = 'lowpass'
  lp.frequency.value = 1100
  lp.connect(out)
  for (const [st, dt] of PATTERNS[event]) {
    const f = hz(64 + st)
    tone(ctx, lp, 'triangle', f, t0 + dt, 0.5, 0.04, 0.95)
    tone(ctx, lp, 'sine', f * 2, t0 + dt, 0.12, 0.05, 0.6)
  }
  return 1.3
}

/** Soft and Chime: the plain sine beeps of #174, the same for every event. */
const BEEPS: Record<Exclude<Sound, 'warm'>, number[]> = { soft: [520], chime: [660, 990] }
function beeps(ctx: AudioContext, out: AudioNode, sound: keyof typeof BEEPS, t0: number): number {
  BEEPS[sound].forEach((f, i) => tone(ctx, out, 'sine', f, t0 + i * 0.13, 0.45, 0.005, 0.3))
  return 0.6
}

/** Plays `sound`'s version for `event` at `volume` percent; quietly nothing without audio. */
export function playSound(
  sound: Prefs['notifySound'],
  event: SoundEvent = 'done',
  volume = 60
): void {
  if (sound === 'none' || volume <= 0) return
  try {
    const ctx = new AudioContext()
    void ctx.resume()
    const out = ctx.createGain()
    out.gain.value = (Math.min(100, volume) / 100) * 0.22
    out.connect(ctx.destination)
    const t0 = ctx.currentTime + 0.03
    const len = sound === 'warm' ? warm(ctx, out, event, t0) : beeps(ctx, out, sound, t0)
    setTimeout(() => void ctx.close(), (len + 0.3) * 1000)
  } catch {
    // No audio device: the notification itself still shows.
  }
}

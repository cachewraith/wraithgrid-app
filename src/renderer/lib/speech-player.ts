// Read aloud's player: one reply speaks at a time, app-wide. The browser's own voices
// (`speechSynthesis`) when it has at least one; else the OS speech command in main
// (`voice:speak`); with neither, a one-line note under the reply. Messages read `playing` and
// `note` by key, so only the reply that changes re-renders.
import type { SpeakResult } from '@shared/ipc-contract'
import { speakableText, speechChunks } from './read-aloud'

export const NO_VOICE = 'No speech voice on this computer'
const NOTE_MS = 4000

export interface SpeechDeps {
  /** `window.speechSynthesis`, or null where there is none. */
  synth: Pick<SpeechSynthesis, 'getVoices' | 'speak' | 'cancel'> | null
  utterance: ((text: string) => SpeechSynthesisUtterance) | null
  /** Main's OS speech; resolves when the speaking ends (or is stopped). */
  speak: (text: string) => Promise<SpeakResult>
  stopSpeaking: () => Promise<unknown>
  /** Settings → Read aloud speed, percent (100: the voice's own); the OS command reads it in main. */
  rate?: number
  /** Settings → Read aloud voice: a `speechSynthesis` voice's name; '' or missing: the default. */
  voice?: string
}

/** The voice `name` among the window's, or null (the default one speaks). */
export function pickVoice(
  voices: readonly SpeechSynthesisVoice[],
  name: string | undefined
): SpeechSynthesisVoice | null {
  return (name && voices.find((v) => v?.name === name)) || null
}

export class SpeechPlayer {
  private playing: string | null = null
  private noted: { key: string; text: string } | null = null
  private noteTimer: ReturnType<typeof setTimeout> | null = null
  private gen = 0
  /** Which engine is speaking now. */
  private via: 'browser' | 'os' | null = null
  private readonly listeners = new Set<() => void>()

  constructor(private readonly deps: () => SpeechDeps | null) {}

  subscribe = (cb: () => void): (() => void) => {
    this.listeners.add(cb)
    return () => this.listeners.delete(cb)
  }

  isPlaying(key: string): boolean {
    return this.playing === key
  }

  noteFor(key: string): string | null {
    return this.noted?.key === key ? this.noted.text : null
  }

  /** Read aloud `markdown` under `key`, or stop it when that key is the one speaking. */
  toggle(key: string, markdown: string): void {
    if (this.playing === key) return this.stop()
    this.stop()
    const deps = this.deps()
    const text = speakableText(markdown)
    if (!deps || !text) return this.note(key, deps ? 'Nothing to read in this reply' : NO_VOICE)
    const gen = ++this.gen
    this.playing = key
    this.clearNote()
    const voices = deps.synth?.getVoices() ?? []
    if (deps.synth && deps.utterance && voices.length > 0) {
      this.via = 'browser'
      const chunks = speechChunks(text)
      const voice = pickVoice(voices, deps.voice)
      const rate = deps.rate && deps.rate !== 100 ? deps.rate / 100 : null
      deps.synth.cancel()
      chunks.forEach((c, i) => {
        const u = deps.utterance!(c)
        if (voice) u.voice = voice
        if (rate !== null) u.rate = rate
        if (i === chunks.length - 1) u.onend = () => this.ended(gen)
        u.onerror = () => this.ended(gen)
        deps.synth!.speak(u)
      })
    } else {
      this.via = 'os'
      void deps.speak(text).then(
        (r) => {
          if (gen !== this.gen) return
          this.ended(gen)
          if (!r.ok) this.note(key, r.code === 'unavailable' ? NO_VOICE : r.error)
        },
        () => {
          if (gen !== this.gen) return
          this.ended(gen)
          this.note(key, NO_VOICE)
        }
      )
    }
    this.emit()
  }

  /** Stops whatever is being read (a chat closing, another read starting). */
  stop(): void {
    if (this.playing === null) return
    this.gen++
    const deps = this.deps()
    if (this.via === 'browser') deps?.synth?.cancel()
    else if (this.via === 'os') void deps?.stopSpeaking()
    this.playing = null
    this.via = null
    this.emit()
  }

  private ended(gen: number): void {
    if (gen !== this.gen || this.playing === null) return
    this.playing = null
    this.via = null
    this.emit()
  }

  private note(key: string, text: string): void {
    this.clearNote()
    this.noted = { key, text }
    this.noteTimer = setTimeout(() => {
      this.noted = null
      this.noteTimer = null
      this.emit()
    }, NOTE_MS)
    this.emit()
  }

  private clearNote(): void {
    if (this.noteTimer) clearTimeout(this.noteTimer)
    this.noteTimer = null
    this.noted = null
  }

  private emit(): void {
    this.listeners.forEach((cb) => cb())
  }
}

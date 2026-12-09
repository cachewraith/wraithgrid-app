// Read aloud: a reply's markdown as the plain text a voice says, in pieces a browser voice
// takes, and the player's choice between the window's voices, main's OS speech and the note.
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { SpeakResult } from '@shared/ipc-contract'
import { SPEAK_MAX, speakableText, speechChunks } from '../../src/renderer/lib/read-aloud'
import { NO_VOICE, SpeechPlayer, type SpeechDeps } from '../../src/renderer/lib/speech-player'

describe('speakableText', () => {
  it('reads prose, skips code blocks, reads link text and not addresses', () => {
    const md = [
      '## The fix',
      '',
      'Open [the docs](https://example.com/docs) and run `bun test`.',
      '',
      '```ts',
      'const secret = 1',
      '```',
      '',
      '- first **step**',
      '- second step',
      '  1. nested one',
      '',
      '> quoted line',
      '',
      'See https://example.com/raw for more',
      '',
      '---'
    ].join('\n')
    const text = speakableText(md)
    expect(text).toBe(
      [
        'The fix.',
        'Open the docs and run bun test.',
        'first step.',
        'second step.',
        'nested one.',
        'quoted line.',
        'See for more.'
      ].join('\n')
    )
    expect(text).not.toContain('secret')
    expect(text).not.toContain('example.com')
  })

  it('reads a table row by row, and nothing for a reply that is all code', () => {
    expect(speakableText('| a | b |\n| --- | --- |\n| 1 | 2 |')).toBe('a, b.\n1, 2.')
    expect(speakableText('```\nls -la\n```')).toBe('')
  })

  it('stops at the cap, at a sentence end when there is one', () => {
    const md = Array.from({ length: 3000 }, (_, i) => `Sentence number ${i} here.`).join(' ')
    const text = speakableText(md)
    expect(text.length).toBeLessThanOrEqual(SPEAK_MAX)
    expect(text.endsWith('.')).toBe(true)
  })
})

describe('speechChunks', () => {
  it('splits after sentences and keeps every word', () => {
    const text = 'One. Two is longer! Three?\nFour'
    const chunks = speechChunks(text, 12)
    expect(chunks.every((c) => c.length <= 12)).toBe(true)
    expect(chunks.join(' ').replace(/\s+/g, ' ')).toBe(text.replace(/\s+/g, ' '))
  })

  it('splits a sentence longer than a piece by words', () => {
    const chunks = speechChunks('word '.repeat(100).trim(), 50)
    expect(chunks.length).toBeGreaterThan(1)
    expect(chunks.every((c) => c.length <= 50)).toBe(true)
    expect(chunks.join(' ').split(' ')).toHaveLength(100)
  })
})

/** A fake speech engine of the window. */
function fakeSynth(voices: number) {
  const spoken: string[] = []
  const utterances: { text: string; onend?: () => void; onerror?: () => void }[] = []
  const synth = {
    getVoices: () => Array.from({ length: voices }) as SpeechSynthesisVoice[],
    speak: (u: SpeechSynthesisUtterance) => {
      spoken.push(u.text)
    },
    cancel: vi.fn()
  }
  const utterance = (text: string): SpeechSynthesisUtterance => {
    const u = { text } as { text: string; onend?: () => void; onerror?: () => void }
    utterances.push(u)
    return u as unknown as SpeechSynthesisUtterance
  }
  return { synth, utterance, spoken, utterances }
}

function deps(voices: number, answer: Promise<SpeakResult> = new Promise(() => {})) {
  const f = fakeSynth(voices)
  const speak = vi.fn((_text: string) => answer)
  const stopSpeaking = vi.fn(async () => ({ ok: true }))
  const d: SpeechDeps = { synth: f.synth, utterance: f.utterance, speak, stopSpeaking }
  return { d, f, speak, stopSpeaking }
}

afterEach(() => vi.useRealTimers())

describe('SpeechPlayer', () => {
  it('uses the window voices when there are any, and toggles to stop', () => {
    const { d, f, speak } = deps(2)
    const p = new SpeechPlayer(() => d)
    const seen = vi.fn()
    p.subscribe(seen)
    p.toggle('m1', 'Hello there. Second sentence.')
    expect(p.isPlaying('m1')).toBe(true)
    expect(f.spoken.join(' ')).toBe('Hello there. Second sentence.')
    expect(speak).not.toHaveBeenCalled()
    p.toggle('m1', 'Hello there.')
    expect(p.isPlaying('m1')).toBe(false)
    expect(f.synth.cancel).toHaveBeenCalled()
    expect(seen).toHaveBeenCalled()
  })

  it('is done when the last piece ends; a new read stops the one before', () => {
    const { d, f } = deps(1)
    const p = new SpeechPlayer(() => d)
    p.toggle('m1', 'One.')
    p.toggle('m2', 'Two.')
    expect(p.isPlaying('m1')).toBe(false)
    expect(p.isPlaying('m2')).toBe(true)
    // The first one's end comes late: it changes nothing.
    f.utterances[0]!.onend?.()
    expect(p.isPlaying('m2')).toBe(true)
    f.utterances[1]!.onend?.()
    expect(p.isPlaying('m2')).toBe(false)
  })

  it('falls back to the OS speech with no window voice, and Stop stops it there', async () => {
    let done!: (r: SpeakResult) => void
    const { d, speak, stopSpeaking } = deps(0, new Promise((r) => (done = r)))
    const p = new SpeechPlayer(() => d)
    p.toggle('m1', 'Read **this** [link](https://x.y).')
    expect(speak).toHaveBeenCalledWith('Read this link.')
    expect(p.isPlaying('m1')).toBe(true)
    p.toggle('m1', '')
    expect(stopSpeaking).toHaveBeenCalled()
    expect(p.isPlaying('m1')).toBe(false)
    done({ ok: true, stopped: true })
    await Promise.resolve()
    expect(p.noteFor('m1')).toBeNull()
  })

  it('says there is no voice when the OS has none either, for a while', async () => {
    vi.useFakeTimers()
    const { d } = deps(0, Promise.resolve({ ok: false, code: 'unavailable', error: 'x' }))
    const p = new SpeechPlayer(() => d)
    p.toggle('m1', 'Hello.')
    await vi.waitFor(() => expect(p.noteFor('m1')).toBe(NO_VOICE))
    expect(p.isPlaying('m1')).toBe(false)
    expect(p.noteFor('m2')).toBeNull()
    vi.advanceTimersByTime(5000)
    expect(p.noteFor('m1')).toBeNull()
  })

  it('reads nothing for a reply that is all code', () => {
    const { d, speak } = deps(1)
    const p = new SpeechPlayer(() => d)
    p.toggle('m1', '```\ncode\n```')
    expect(p.isPlaying('m1')).toBe(false)
    expect(speak).not.toHaveBeenCalled()
    expect(p.noteFor('m1')).toMatch(/Nothing to read/)
  })
})

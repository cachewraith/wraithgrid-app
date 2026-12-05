// @vitest-environment happy-dom
// Voice typing like Claude Desktop's mic (#185): the real Composer over a fake microphone. The input
// row becomes waveform + time + ✕/✓; ✓ puts the words at the caret and never sends; ✕ and Esc
// leave the box as it was; Enter finishes; the shortcut toggles; mic errors show in the box.
// Type-checked by tsconfig.web.json (DOM types), not the node project.
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defaultConfig } from '@shared/schema'
import type { VoiceApi, WraithApi } from '@shared/ipc-contract'

const { Composer } = await import('../../src/renderer/components/chat/Composer')
const { ServicesProvider } = await import('../../src/renderer/app/services')
const { createAppStore } = await import('../../src/renderer/app/store')
const { ChatBus } = await import('../../src/renderer/lib/chat-bus')
const { PtyBus } = await import('../../src/renderer/lib/pty-bus')
const { RectRegistry } = await import('../../src/renderer/lib/scheduling')

/** A microphone that hears what the test says: levels, live words, then `stop`'s text. */
function fakeMic() {
  const level = new Set<(l: number) => void>()
  const partial = new Set<(t: string) => void>()
  const sub =
    <T>(set: Set<T>) =>
    (cb: T) => {
      set.add(cb)
      return () => set.delete(cb)
    }
  const state = { final: 'fix the login bug', startError: null as string | null }
  const api: VoiceApi = {
    status: async () => ({ ok: true, ready: true, bytes: 0, downloading: false, maxSeconds: 120 }),
    download: async () => ({ ok: true as const }),
    cancelDownload: async () => ({ ok: true as const }),
    onProgress: () => () => {},
    start: vi.fn(async () =>
      state.startError ? { ok: false as const, error: state.startError } : { ok: true as const }
    ),
    stop: vi.fn(async () => ({ ok: true as const, text: state.final })),
    cancel: vi.fn(async () => ({ ok: true as const })),
    onLevel: sub(level),
    onEnded: () => () => {},
    onPartial: sub(partial)
  }
  return {
    api,
    state,
    level: (l: number) => level.forEach((cb) => cb(l)),
    say: (t: string) => partial.forEach((cb) => cb(t))
  }
}

function fakeApi(): WraithApi {
  const group = (): unknown =>
    new Proxy(
      {},
      {
        get: (_t, key: string) => () =>
          key.startsWith('on') ? () => {} : Promise.resolve({ ok: true as const })
      }
    )
  return new Proxy({}, { get: () => group() }) as WraithApi
}

let root: Root
let host: HTMLElement
let mic: ReturnType<typeof fakeMic>
let onSend: ReturnType<typeof vi.fn<(text: string, images: unknown[]) => void>>

const box = () => host.querySelector<HTMLTextAreaElement>('textarea[aria-label="Message"]')!
const rec = () => host.querySelector('.cc-rec')
const button = (label: string) =>
  host.querySelector<HTMLButtonElement>(`button[aria-label^="${label}"]`)!
const click = (label: string) => act(async () => button(label).click())
const key = (k: string, init: KeyboardEventInit = {}) =>
  act(async () => {
    box().dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, ...init }))
  })
/** Types into the box the way React sees it. */
const type = (text: string, caret = text.length) =>
  act(async () => {
    const el = box()
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!
    set.call(el, text)
    el.dispatchEvent(new Event('input', { bubbles: true }))
    el.setSelectionRange(caret, caret)
  })
const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 120)))

beforeEach(async () => {
  mic = fakeMic()
  onSend = vi.fn<(text: string, images: unknown[]) => void>()
  const api = fakeApi()
  const chat = new ChatBus(api.chat)
  const parts = { api, bus: new PtyBus(api.pty), chat, rects: new RectRegistry() }
  const store = createAppStore(parts)
  store.setState({ config: defaultConfig(), ready: true })
  const services = { ...parts, store }
  ;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () =>
    root.render(
      createElement(ServicesProvider, {
        services,
        children: createElement(Composer, {
          placeholder: 'Message',
          ready: true,
          busy: false,
          autoFocus: true,
          meta: [],
          onSend,
          onStop: () => {},
          voice: mic.api
        })
      })
    )
  )
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

describe('voice typing (#185)', () => {
  it('record → ✓: waveform, time, live words faint; the words land at the caret, unsent', async () => {
    await type('Please  now', 7)
    await click('Voice typing')
    expect(mic.api.start).toHaveBeenCalled()
    expect(rec()).not.toBeNull()
    expect(host.querySelector('.cc-box')!.classList.contains('listening')).toBe(true)
    expect(rec()!.querySelector('.cc-rec-time')!.textContent).toBe('0:00')
    // Levels scroll in as bars; live words show above them, not in the box.
    await act(async () => mic.level(0.2))
    await settle()
    expect(rec()!.querySelectorAll('.cc-rec-wave i').length).toBeGreaterThan(0)
    await act(async () => mic.say('fix the'))
    await settle()
    expect(box().value).toBe('Please  now')
    expect(box().readOnly).toBe(true)
    await click('Done')
    await settle()
    expect(mic.api.stop).toHaveBeenCalled()
    expect(rec()).toBeNull()
    expect(box().value).toBe('Please fix the login bug now')
    expect(box().readOnly).toBe(false)
    expect(onSend).not.toHaveBeenCalled()
  })

  it('record → ✕ leaves the box exactly as it was', async () => {
    await type('draft text', 5)
    await click('Voice typing')
    await act(async () => mic.say('something else'))
    await click('Cancel voice typing')
    await settle()
    expect(mic.api.cancel).toHaveBeenCalled()
    expect(mic.api.stop).not.toHaveBeenCalled()
    expect(rec()).toBeNull()
    expect(box().value).toBe('draft text')
    expect(box().selectionStart).toBe(5)
  })

  it('Esc cancels, Enter finishes without sending, the shortcut starts and finishes', async () => {
    await click('Voice typing')
    await key('Escape')
    await settle()
    expect(rec()).toBeNull()
    expect(mic.api.cancel).toHaveBeenCalledTimes(1)

    await key('M', { code: 'KeyM', ctrlKey: true, shiftKey: true })
    expect(rec()).not.toBeNull()
    await key('Enter')
    await settle()
    expect(rec()).toBeNull()
    expect(box().value).toBe('fix the login bug')
    expect(onSend).not.toHaveBeenCalled()

    mic.state.final = 'and test it'
    await key('M', { code: 'KeyM', ctrlKey: true, shiftKey: true })
    await key('M', { code: 'KeyM', ctrlKey: true, shiftKey: true })
    await settle()
    expect(box().value).toBe('fix the login bug and test it')
  })

  it('a microphone error shows in the box with Settings, not a modal', async () => {
    mic.state.startError = 'No microphone found. Plug one in or check your sound settings.'
    await click('Voice typing')
    const bar = host.querySelector('.cc-box .cc-voice.error')!
    expect(bar.textContent).toContain('No microphone found')
    expect([...bar.querySelectorAll('button')].map((b) => b.textContent)).toEqual([
      'Settings',
      'Dismiss'
    ])
    expect(rec()).toBeNull()
  })
})

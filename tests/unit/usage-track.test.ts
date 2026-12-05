import { afterEach, describe, expect, it, vi } from 'vitest'
import { DEFAULT_PREFS } from '@shared/prefs'
import { eventName, track } from '../../src/renderer/lib/usage-track'

const g = globalThis as { wraith?: unknown }

describe('usage statistics events', () => {
  afterEach(() => {
    delete g.wraith
  })

  it('sends valid names to main and drops the rest', () => {
    const sent = vi.fn()
    g.wraith = { usage: { track: sent } }
    track('cli.claude')
    track('screen.settings.data')
    track('Feature.Chat')
    track('other.x')
    track(`feature.${'a'.repeat(64)}`)
    expect(sent.mock.calls).toEqual([['cli.claude'], ['screen.settings.data']])
  })

  it('does nothing without the bridge and never throws', () => {
    expect(() => track('cli.claude')).not.toThrow()
    g.wraith = {
      usage: {
        track: () => {
          throw new Error('gone')
        }
      }
    }
    expect(() => track('cli.claude')).not.toThrow()
  })

  it('names from ids are cleaned to the allowed characters', () => {
    expect(eventName('screen', 'modal.newPane')).toBe('screen.modal.newpane')
    expect(eventName('feature', 'account.create.cursor-agent')).toBe(
      'feature.account.create.cursor-agent'
    )
    expect(eventName('cli', '  Weird Name!')).toBe('cli.weird-name-')
    expect(eventName('cli', 'x'.repeat(80))).toHaveLength(4 + 63)
  })

  it('sharing is on by default (Settings → Data and storage)', () => {
    expect(DEFAULT_PREFS.shareUsageStats).toBe(true)
  })
})

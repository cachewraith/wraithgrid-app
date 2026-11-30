// The options that work outside the settings screen (#174): waiting messages, keep awake,
// message times, the worktree folder.
import { describe, expect, it, vi } from 'vitest'
import type { ChatEvent } from '@shared/chat'
import type { WraithApi } from '@shared/ipc-contract'
import { ChatBus } from '../../src/renderer/lib/chat-bus'
import { QUEUE_MAX, turnFailed, waitsItsTurn } from '../../src/renderer/lib/chat-queue'
import {
  EMPTY_THREAD,
  addUserMessage,
  applyChatEvent,
  parseThread,
  serializeThread
} from '../../src/renderer/lib/chat-thread'
import { AWAKE_GRACE_MS, KeepAwake, isWorking } from '../../src/renderer/lib/keep-awake'
import { messageTime } from '../../src/renderer/lib/time'
import {
  isWorktreeCwd,
  maybeWorktreeCwd,
  projectFolder,
  worktreeRootLabel
} from '../../src/renderer/lib/team'
import type { Pane } from '@shared/types'

describe('a message sent while the chat works', () => {
  it('waits, or joins the turn where the CLI can take it', () => {
    expect(waitsItsTurn('queue', 'claude', true, 0)).toBe(true)
    expect(waitsItsTurn('queue', 'claude', false, 0)).toBe(false)
    expect(waitsItsTurn('steer', 'claude', true, 0)).toBe(false)
    expect(waitsItsTurn('steer', 'codex', true, 0)).toBe(false)
    expect(waitsItsTurn('steer', 'agy', true, 0)).toBe(true)
    expect(waitsItsTurn('queue', 'codex', true, QUEUE_MAX)).toBe(false)
  })

  it('stays with the user after a turn that failed', () => {
    const turn = (error: string | null): ChatEvent => ({
      t: 'turnEnd',
      costUsd: null,
      durationMs: null,
      error,
      usage: null
    })
    const asked = addUserMessage(EMPTY_THREAD, 'hi', 0, 1)
    expect(turnFailed(asked)).toBe(false)
    expect(turnFailed(applyChatEvent(asked, turn(null), 2))).toBe(false)
    const failed = applyChatEvent(asked, turn('limit reached'), 2)
    expect(turnFailed(failed)).toBe(true)
    expect(turnFailed(addUserMessage(failed, 'again', 0, 3))).toBe(false)
  })

  it('the bus says when a turn is over, after the thread knows', () => {
    let emit: Parameters<WraithApi['chat']['onEvent']>[0] = () => undefined
    const bus = new ChatBus({
      onEvent: (cb: typeof emit) => {
        emit = cb
        return () => undefined
      },
      save: () => undefined
    } as unknown as WraithApi['chat'])
    bus.start()
    const idle = vi.fn((id: string) => expect(bus.thread(id).busy).toBe(false))
    bus.onIdle(idle)
    emit({ paneId: 'p', event: { t: 'busy', busy: true } })
    expect(idle).not.toHaveBeenCalled()
    emit({ paneId: 'p', event: { t: 'busy', busy: false } })
    expect(idle).toHaveBeenCalledExactlyOnceWith('p')
  })
})

describe('keep awake', () => {
  it('holds while something works, and lets go a little later', () => {
    const tell = vi.fn()
    const k = new KeepAwake(tell)
    k.update(true, false, 0)
    k.update(true, true, 1000)
    k.update(true, false, 1000 + AWAKE_GRACE_MS - 1)
    k.update(true, false, 1000 + AWAKE_GRACE_MS)
    expect(tell.mock.calls.map((c) => c[0])).toEqual([false, true, false])
    k.update(false, true, 90_000)
    expect(tell).toHaveBeenCalledTimes(3)
    k.update(true, true, 91_000)
    k.update(false, true, 92_000)
    expect(tell.mock.calls.map((c) => c[0])).toEqual([false, true, false, true, false])
  })
  it('work is a running chat or its background jobs, not a question waiting', () => {
    expect((['running', 'background'] as const).every(isWorking)).toBe(true)
    expect((['idle', 'approval', 'done', 'exited'] as const).some(isWorking)).toBe(false)
  })
})

describe('message times', () => {
  it('are on messages and answers from now on, and saved', () => {
    const t = applyChatEvent(
      addUserMessage(EMPTY_THREAD, 'hi', 0, 1000),
      { t: 'text', id: 'a', delta: 'yo' },
      2000
    )
    const more = applyChatEvent(t, { t: 'text', id: 'a', delta: '!' }, 9000)
    expect(more.items).toMatchObject([{ at: 1000 }, { at: 2000, text: 'yo!' }])
    expect(parseThread(serializeThread(more)).items).toEqual(more.items)
  })
  it('name the day only when it is another one', () => {
    const now = new Date(2026, 10, 30, 18, 0).getTime()
    const time = messageTime(new Date(2026, 10, 30, 9, 5).getTime(), now)
    const before = messageTime(new Date(2026, 10, 29, 9, 5).getTime(), now)
    expect(before).toBe(`${before.slice(0, -time.length)}${time}`)
    expect(before.length).toBeGreaterThan(time.length)
    expect(before).not.toContain('2026')
    expect(messageTime(new Date(2025, 10, 29, 9, 5).getTime(), now)).toContain('2025')
  })
})

describe('worktree folder', () => {
  const made = [{ dir: '/data/wt/api/feat-x', port: 3001 }]
  it('knows the worktrees it made there', () => {
    expect(isWorktreeCwd('~/.wraithgrid/worktrees/api/x')).toBe(true)
    expect(isWorktreeCwd('/data/wt/api/feat-x')).toBe(false)
    expect(isWorktreeCwd('/data/wt/api/feat-x', made)).toBe(true)
    const pane = (cwd: string) => ({ cwd, shell: false }) as Pane
    const panes = [pane('~/api'), pane('/data/wt/api/feat-x')]
    expect(projectFolder({ folder: '', panes, history: [], worktreePorts: made })).toBe('~/api')
  })
  it('may hold one it has no port for: <folder>/<repo>/<branch>', () => {
    expect(maybeWorktreeCwd('~/wt/api/x', '/home/u/wt/', '/home/u')).toBe(true)
    expect(maybeWorktreeCwd('~/wt/api/x', '~/wt', '/home/u')).toBe(true)
    expect(maybeWorktreeCwd('~/wt/api', '~/wt', '/home/u')).toBe(false)
    expect(maybeWorktreeCwd('~/wt/api/x/src', '~/wt', '/home/u')).toBe(false)
    expect(maybeWorktreeCwd('~/wtx/api/x', '~/wt', '/home/u')).toBe(false)
    expect(maybeWorktreeCwd('~/api/x', '', '/home/u')).toBe(false)
  })
  it('shows where they go', () => {
    expect(worktreeRootLabel(' ')).toBe('~/.wraithgrid/worktrees')
    expect(worktreeRootLabel('/data/wt/')).toBe('/data/wt')
  })
})

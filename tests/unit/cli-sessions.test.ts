import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
import type { CliSession, CliTranscriptEntry } from '@shared/ipc-contract'
import type { Config } from '@shared/types'
import { agoWords, threadFromCli, unknownSessions } from '../../src/renderer/lib/cli-sessions'
import {
  claudeDirName,
  mergeSessions,
  readTranscript,
  scanAccount
} from '../../src/main/chat/cli-sessions'

const row = (sessionId: string, modifiedAt: number, extra: Partial<CliSession> = {}) => ({
  cli: 'claude' as const,
  accountId: 'acc1',
  sessionId,
  title: `t ${sessionId}`,
  startedAt: null,
  modifiedAt,
  messages: null,
  cwd: '/home/me/app',
  ...extra
})

const config = (open: (string | null)[], closed: (string | null)[]) =>
  ({
    workspaces: [
      {
        panes: open.map((chatSessionId) => ({ chatSessionId })),
        history: closed.map((chatSessionId) => ({ pane: { chatSessionId }, closedAt: 0 }))
      }
    ]
  }) as unknown as Pick<Config, 'workspaces'>

describe('the rows to show', () => {
  it('leaves out sessions that are a chat or in History, repeats and bad rows; newest first', () => {
    const rows = [
      row('a', 10),
      row('open-one', 30),
      row('closed-one', 40),
      row('b', 20),
      row('b', 5),
      { ...row('c', 50), sessionId: '../x' },
      'junk'
    ]
    const got = unknownSessions(rows, config(['open-one', null], ['closed-one']))
    expect(got.map((r) => r.sessionId)).toEqual(['b', 'a'])
  })
})

describe('how long ago', () => {
  const now = Date.UTC(2026, 11, 10, 12)
  const before = (s: number) => now - s * 1000
  it('says it in words', () => {
    expect(agoWords(now, now)).toBe('just now')
    expect(agoWords(before(59), now)).toBe('just now')
    expect(agoWords(before(60), now)).toBe('a minute ago')
    expect(agoWords(before(5 * 60), now)).toBe('5 minutes ago')
    expect(agoWords(before(3600), now)).toBe('an hour ago')
    expect(agoWords(before(3 * 86400), now)).toBe('3 days ago')
    expect(agoWords(before(14 * 86400), now)).toBe('2 weeks ago')
    expect(agoWords(before(65 * 86400), now)).toBe('2 months ago')
    expect(agoWords(before(400 * 86400), now)).toBe('a year ago')
    // A clock that moved back reads as now, not a negative time.
    expect(agoWords(now + 5000, now)).toBe('just now')
  })
})

describe('the view of an opened session', () => {
  it('folds messages and steps like live events, closes each turn and ends with a divider', () => {
    const entries: CliTranscriptEntry[] = [
      { at: 1000, user: 'fix the build' },
      { at: 1100, event: { t: 'text', id: 'cli-1-0', delta: 'Looking.' } },
      {
        at: 1200,
        event: {
          t: 'tool',
          id: 'toolu_1',
          name: 'Bash',
          kind: 'shell',
          subtitle: 'ls',
          preview: null
        }
      },
      { at: 1300, event: { t: 'toolResult', id: 'toolu_1', output: 'a.txt', isError: false } },
      { at: 2000, user: 'thanks' },
      { at: null, event: { t: 'text', id: 'cli-5-0', delta: 'Any time.' } }
    ]
    const t = threadFromCli(entries, 'sid-1', 'Opened from claude’s history · work', 9999)
    expect(t.sessionId).toBe('sid-1')
    expect(t.busy).toBe(false)
    expect(t.turnStartedAt).toBeNull()
    expect(t.items.map((it) => it.kind)).toEqual([
      'user',
      'assistant',
      'tool',
      'user',
      'assistant',
      'notice'
    ])
    const tool = t.items[2]
    expect(tool?.kind === 'tool' && tool.output).toBe('a.txt')
    const first = t.items[0]
    expect(first?.kind === 'user' && first.at).toBe(1000)
    expect(t.restored).toBe(t.items.length)
  })
})

describe('the Electron twin reads the same files', () => {
  const SID = 'bb740a2b-b0b4-422a-b18f-89ef6a25b391'
  function setup() {
    const base = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'wg-cli-')))
    const project = path.join(base, 'code', 'my.app')
    const acc = path.join(base, 'accounts', 'work')
    const dir = path.join(acc, 'projects', claudeDirName(project))
    fs.mkdirSync(dir, { recursive: true })
    fs.mkdirSync(project, { recursive: true })
    const lines = [
      { type: 'summary', summary: 'x', leafUuid: 'y' },
      {
        type: 'user',
        cwd: project,
        timestamp: '2026-12-01T10:00:01.000Z',
        message: { role: 'user', content: 'fix the\n build' }
      },
      {
        type: 'assistant',
        cwd: project,
        message: { id: 'm1', role: 'assistant', content: [{ type: 'text', text: 'Done.' }] }
      }
    ]
    fs.writeFileSync(
      path.join(dir, `${SID}.jsonl`),
      lines.map((l) => JSON.stringify(l)).join('\n') + '\n'
    )
    return { base, project, acc }
  }

  it('lists and opens a claude session of the folder', async () => {
    const { project, acc } = setup()
    expect(claudeDirName(project)).not.toMatch(/[^a-zA-Z0-9-]/)
    const folders = [{ configured: project, path: project }]
    const rows = await scanAccount({ id: 'acc1', cli: 'claude', dir: acc }, folders)
    expect(rows).toHaveLength(1)
    expect(rows[0]).toMatchObject({ sessionId: SID, title: 'fix the build', messages: 2 })
    expect(mergeSessions([rows], new Set([SID]))).toEqual([])
    const r = await readTranscript({ id: 'acc1', cli: 'claude', dir: acc }, folders, SID)
    expect(r.ok && r.entries[0]).toEqual({
      at: Date.UTC(2026, 11, 1, 10, 0, 1),
      user: 'fix the\n build'
    })
  })

  it.skipIf(process.platform === 'win32')(
    'never follows a symlink out of the account',
    async () => {
      const { base, project, acc } = setup()
      const dir = path.join(acc, 'projects', claudeDirName(project))
      const outside = path.join(base, 'secret.jsonl')
      fs.renameSync(path.join(dir, `${SID}.jsonl`), outside)
      fs.symlinkSync(outside, path.join(dir, `${SID}.jsonl`))
      const folders = [{ configured: project, path: project }]
      expect(await scanAccount({ id: 'acc1', cli: 'claude', dir: acc }, folders)).toEqual([])
      const r = await readTranscript({ id: 'acc1', cli: 'claude', dir: acc }, folders, SID)
      expect(r.ok).toBe(false)
    }
  )
})

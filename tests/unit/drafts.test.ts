import { describe, expect, it } from 'vitest'
import {
  DRAFT_PREFIX,
  clearDraft,
  draftSaver,
  loadDraft,
  saveDraft,
  type KeyStore
} from '../../src/renderer/lib/drafts'
import {
  STASH_KEY,
  STASH_MAX,
  dropStash,
  pushStash,
  readStash,
  stashLabel,
  takeStash
} from '../../src/renderer/lib/stash'
import {
  actionInput,
  cleanAction,
  pinnedChats,
  upsertAction
} from '../../src/renderer/lib/project-actions'
import { defaultConfig, parseConfig } from '../../src/shared/schema'
import { PROJECT_ACTIONS_MAX, type ProjectAction } from '../../src/shared/types'

function parsed(raw: unknown) {
  const r = parseConfig(raw)
  if (!r.ok) throw new Error(r.error)
  return r.config
}

function memStore(): KeyStore & { map: Map<string, string> } {
  const map = new Map<string, string>()
  return {
    map,
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => void map.set(k, v),
    removeItem: (k) => void map.delete(k)
  }
}

/** Timers run by hand: `tick(ms)` fires what is due. */
function fakeTimers() {
  let now = 0
  let next = 1
  const due = new Map<number, { at: number; fn: () => void }>()
  return {
    set: (fn: () => void, ms: number) => {
      const id = next++
      due.set(id, { at: now + ms, fn })
      return id
    },
    clear: (id: unknown) => void due.delete(id as number),
    tick(ms: number) {
      now += ms
      for (const [id, t] of [...due]) {
        if (t.at <= now) {
          due.delete(id)
          t.fn()
        }
      }
    }
  }
}

describe('drafts per chat', () => {
  it('saves, loads and clears a draft by pane id', () => {
    const s = memStore()
    saveDraft(s, 'p1', { text: 'half a thought', quotes: [{ text: 'q', trimmed: false }] })
    expect(s.map.has(`${DRAFT_PREFIX}p1`)).toBe(true)
    expect(loadDraft(s, 'p1')).toEqual({
      text: 'half a thought',
      quotes: [{ text: 'q', trimmed: false }]
    })
    expect(loadDraft(s, 'p2')).toBeNull()
    clearDraft(s, 'p1')
    expect(loadDraft(s, 'p1')).toBeNull()
  })

  it('an empty draft removes the entry; a broken one reads as none', () => {
    const s = memStore()
    saveDraft(s, 'p1', { text: 'x', quotes: [] })
    saveDraft(s, 'p1', { text: '   ', quotes: [] })
    expect(s.map.size).toBe(0)
    s.setItem(`${DRAFT_PREFIX}p2`, '{not json')
    expect(loadDraft(s, 'p2')).toBeNull()
    s.setItem(`${DRAFT_PREFIX}p3`, JSON.stringify({ text: 5, quotes: [{ text: 1 }, 'x'] }))
    expect(loadDraft(s, 'p3')).toBeNull()
    expect(loadDraft(null, 'p1')).toBeNull()
  })

  it('a full store keeps the old draft instead of throwing', () => {
    const s = memStore()
    saveDraft(s, 'p1', { text: 'old', quotes: [] })
    s.setItem = () => {
      throw new Error('QuotaExceededError')
    }
    expect(() => saveDraft(s, 'p1', { text: 'new', quotes: [] })).not.toThrow()
    expect(loadDraft(s, 'p1')?.text).toBe('old')
  })

  it('writes 300 ms after the last change, flushes on unmount, never after a send', () => {
    const s = memStore()
    const t = fakeTimers()
    const saver = draftSaver(s, 'p1', 300, t)
    saver.update({ text: 'h', quotes: [] })
    t.tick(200)
    saver.update({ text: 'he', quotes: [] })
    t.tick(200)
    expect(loadDraft(s, 'p1')).toBeNull()
    t.tick(100)
    expect(loadDraft(s, 'p1')?.text).toBe('he')

    saver.update({ text: 'hello', quotes: [] })
    saver.flush()
    expect(loadDraft(s, 'p1')?.text).toBe('hello')

    saver.update({ text: 'hello again', quotes: [] })
    saver.clear()
    t.tick(1000)
    expect(loadDraft(s, 'p1')).toBeNull()
  })
})

describe('prompt stash', () => {
  it('keeps newest first, moves a repeat up, and caps at the limit', () => {
    const s = memStore()
    pushStash(s, 'first', 1)
    pushStash(s, 'second', 2)
    pushStash(s, 'first', 3)
    expect(readStash(s).map((x) => x.text)).toEqual(['first', 'second'])
    for (let i = 0; i < STASH_MAX + 5; i++) pushStash(s, `p${i}`, 10 + i)
    const list = readStash(s)
    expect(list).toHaveLength(STASH_MAX)
    expect(list[0]!.text).toBe(`p${STASH_MAX + 4}`)
  })

  it('ignores blank text; take puts one back and removes it; drop deletes', () => {
    const s = memStore()
    expect(pushStash(s, '   ')).toEqual([])
    expect(s.map.has(STASH_KEY)).toBe(false)
    const [a] = pushStash(s, 'alpha', 1)
    const [b] = pushStash(s, 'beta', 2)
    expect(takeStash(s, a!.id)?.text).toBe('alpha')
    expect(readStash(s).map((x) => x.text)).toEqual(['beta'])
    expect(takeStash(s, 'nope')).toBeNull()
    dropStash(s, b!.id)
    expect(readStash(s)).toEqual([])
    expect(s.map.has(STASH_KEY)).toBe(false)
  })

  it('reads a broken list as empty and labels by the first line', () => {
    const s = memStore()
    s.setItem(STASH_KEY, '{"x":1}')
    expect(readStash(s)).toEqual([])
    s.setItem(STASH_KEY, JSON.stringify([{ id: 'a', text: 'ok', at: 1 }, { id: 2 }]))
    expect(readStash(s).map((x) => x.id)).toEqual(['a'])
    expect(stashLabel('\n  fix the build\nmore')).toBe('fix the build')
    expect(stashLabel('x'.repeat(100), 10)).toBe(`${'x'.repeat(9)}…`)
  })
})

describe('project actions', () => {
  const act = (id: string, name = 'Dev', command = 'bun run dev'): ProjectAction => ({
    id,
    name,
    command,
    icon: ''
  })

  it('cleans, adds, replaces and refuses past the limit', () => {
    expect(cleanAction(act('a', '  Dev ', ' bun dev  '))).toEqual(act('a', 'Dev', 'bun dev'))
    expect(cleanAction(act('a', ' ', 'x'))).toBeNull()
    expect(cleanAction(act('a', 'x', ''))).toBeNull()
    let list = upsertAction([], act('a'))
    list = upsertAction(list, act('b', 'Test', 'bun test'))
    list = upsertAction(list, act('a', 'Serve', 'bun run serve'))
    expect(list.map((a) => a.name)).toEqual(['Serve', 'Test'])
    expect(upsertAction(list, act('c', '', ''))).toEqual(list)
    const full = Array.from({ length: PROJECT_ACTIONS_MAX }, (_, i) => act(`x${i}`))
    expect(upsertAction(full, act('new'))).toHaveLength(PROJECT_ACTIONS_MAX)
  })

  it('types the command with Enter', () => {
    expect(actionInput('  bun run dev \n')).toBe('bun run dev\r')
    expect(actionInput('a\r\nb')).toBe('a\nb\r')
  })

  it('persists on the project and drops a broken action alone', () => {
    const base = defaultConfig()
    const raw = JSON.parse(JSON.stringify(base))
    raw.workspaces[0].actions = [
      { id: 'a1', name: ' Dev ', command: ' bun run dev ', icon: '' },
      { id: 'bad id', name: 'x', command: 'y' },
      { id: 'a2', name: 'Test', command: 'bun test' }
    ]
    const c = parsed(raw)
    expect(c.workspaces[0]!.actions).toEqual([
      { id: 'a1', name: 'Dev', command: 'bun run dev', icon: '' },
      { id: 'a2', name: 'Test', command: 'bun test', icon: '' }
    ])
    delete raw.workspaces[0].actions
    expect(parsed(raw).workspaces[0]!.actions).toEqual([])
  })
})

describe('pinned chats', () => {
  it('lists pinned chats in project order; a missing flag reads as unpinned', () => {
    const raw = JSON.parse(JSON.stringify(defaultConfig()))
    const pane = (id: string, pinned?: boolean) => ({
      id,
      accountId: null,
      cwd: '~',
      shell: true,
      ...(pinned === undefined ? {} : { pinned })
    })
    raw.workspaces[0].panes = [pane('p1', true), pane('p2')]
    raw.workspaces.push({
      id: 'ws2',
      name: 'two',
      panes: [pane('p3', true), pane('p4', 'yes' as unknown as boolean)],
      layout: null
    })
    const c = parsed(raw)
    expect(c.workspaces[0]!.panes[1]!.pinned).toBe(false)
    expect(c.workspaces[1]!.panes[1]!.pinned).toBe(false)
    expect(pinnedChats(c).map(({ pane, ws }) => `${ws.id}/${pane.id}`)).toEqual([
      'ws-default/p1',
      'ws2/p3'
    ])
  })
})

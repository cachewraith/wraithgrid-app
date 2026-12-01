import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
import { NO_FOLDER, byNeed, folderFacts } from '../../src/main/git-folder'
import type { GitRunner } from '../../src/main/git'
import {
  addToDraft,
  fileMention,
  isUnder,
  sameFolder,
  startersFor
} from '../../src/renderer/lib/first-screen'
import { earlier, rowState } from '../../src/renderer/lib/chat-rows'
import { newThread, EMPTY_THREAD, type ChatItem } from '../../src/renderer/lib/chat-thread'
import { parsedMarkdown } from '../../src/renderer/lib/markdown'

const ENV = {
  ...process.env,
  GIT_CONFIG_GLOBAL: '/dev/null',
  GIT_CONFIG_NOSYSTEM: '1',
  GIT_AUTHOR_NAME: 't',
  GIT_AUTHOR_EMAIL: 't@t',
  GIT_COMMITTER_NAME: 't',
  GIT_COMMITTER_EMAIL: 't@t'
}
const git = (dir: string, ...args: string[]): void => {
  execFileSync('git', args, { cwd: dir, env: ENV, stdio: 'pipe' })
}
const run: GitRunner = async (args, cwd) =>
  execFileSync('git', args, { cwd, env: ENV, encoding: 'utf8', stdio: 'pipe' })

const dirs: string[] = []
afterEach(() => dirs.splice(0).forEach((d) => fs.rmSync(d, { recursive: true, force: true })))
const scratch = (): string => {
  const d = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'wg-folder-')))
  dirs.push(d)
  return d
}
const repo = (dir: string): void => {
  fs.mkdirSync(dir, { recursive: true })
  git(dir, 'init', '-q', '-b', 'main')
  fs.writeFileSync(path.join(dir, 'a.txt'), 'one\ntwo\n')
  git(dir, 'add', '-A')
  git(dir, 'commit', '-q', '-m', 'first commit')
}

describe('folder facts (#176)', () => {
  it('a repository: changes from the pane folder, commits', async () => {
    const dir = scratch()
    repo(dir)
    fs.writeFileSync(path.join(dir, 'a.txt'), 'one\nTWO\nthree\n')
    fs.mkdirSync(path.join(dir, 'sub'))
    fs.writeFileSync(path.join(dir, 'sub/new.txt'), 'x\n')
    const f = await folderFacts(run, dir)
    expect(f).toMatchObject({ kind: 'repo', path: dir, branch: 'main', added: 2, removed: 1 })
    expect(f.files.map((x) => [x.path, x.status])).toEqual([
      ['a.txt', 'M'],
      ['sub/new.txt', '?']
    ])
    expect(f.commits[0]!.subject).toBe('first commit')
    const sub = await folderFacts(run, path.join(dir, 'sub'))
    expect(sub.files.map((x) => x.path)).toEqual(['new.txt'])
    expect(sub.changed).toBe(2)
  })

  it('a folder of repositories: changed first; empty; missing', async () => {
    const dir = scratch()
    repo(path.join(dir, 'aaa'))
    repo(path.join(dir, 'zzz'))
    fs.writeFileSync(path.join(dir, 'zzz/a.txt'), 'one\n')
    const f = await folderFacts(run, dir)
    expect(f.kind).toBe('folder')
    expect(f.repos.map((r) => [r.name, r.changed, r.removed])).toEqual([
      ['zzz', 1, 1],
      ['aaa', 0, 0]
    ])
    const empty = scratch()
    expect((await folderFacts(run, empty)).kind).toBe('empty')
    expect(await folderFacts(run, path.join(empty, 'no'))).toMatchObject({ kind: 'none' })
  })

  it('never reads more than 50, and one that hangs or fails is left out', async () => {
    const dir = scratch()
    for (let i = 0; i < 60; i++) fs.mkdirSync(path.join(dir, `r${i}`, '.git'), { recursive: true })
    const calls = new Set<string>()
    const fake: GitRunner = async (args, cwd) => {
      if (cwd === dir) throw new Error('not a git repository')
      calls.add(cwd)
      if (cwd.endsWith('r1')) throw new Error('broken')
      return args.includes('status') ? '## main\n' : ''
    }
    const f = await folderFacts(fake, dir)
    expect(calls.size).toBe(50)
    expect(f.repos).toHaveLength(49)
  })

  it('newest commit first among the clean ones', () => {
    const r = { branch: null, added: 0, removed: 0, subject: '' }
    const list = [
      { ...r, name: 'old', changed: 0, time: 1 },
      { ...r, name: 'new', changed: 0, time: 9 },
      { ...r, name: 'dirty', changed: 2, time: 0 }
    ]
    expect(list.sort(byNeed).map((x) => x.name)).toEqual(['dirty', 'new', 'old'])
  })
})

describe('first screen (#176)', () => {
  it('adds to what is typed, never replaces it', () => {
    expect(addToDraft('', 'Write tests for ')).toBe('Write tests for ')
    expect(addToDraft('look at', '@a.ts ')).toBe('look at @a.ts ')
    expect(addToDraft('look at ', '@a.ts ')).toBe('look at @a.ts ')
    expect(addToDraft('line\n', 'x')).toBe('line\nx')
    expect(fileMention('src/a.ts')).toBe('@src/a.ts ')
    expect(fileMention('my file.ts')).toBe('"my file.ts" ')
  })
  it('starters fit the folder', () => {
    expect(startersFor({ ...NO_FOLDER, kind: 'empty' })).toEqual([])
    expect(startersFor({ ...NO_FOLDER, kind: 'repo' })[0]!.label).toBe('Explain this repo')
    expect(startersFor(null).some((s) => /uncommitted/.test(s.text))).toBe(false)
  })
  it('compares folders whatever their slashes', () => {
    expect(sameFolder('/a/b/', '/a/b')).toBe(true)
    expect(sameFolder('C:\\a\\b', 'C:/a/b')).toBe(true)
    expect(sameFolder('/a/b', '/a/c')).toBe(false)
    expect(isUnder('~/p/api', '~/p')).toBe(true)
    expect(isUnder('~/pq', '~/p')).toBe(false)
  })
  it('only notes: nothing was said yet', () => {
    const note: ChatItem = { kind: 'notice', id: 'n', level: 'info', text: 'Restarted' }
    expect(newThread({ ...EMPTY_THREAD, items: [note] })).toBe(true)
    expect(newThread({ ...EMPTY_THREAD, busy: true })).toBe(false)
    const said: ChatItem = { kind: 'user', id: 'u', text: 'hi', images: 0 }
    expect(newThread({ ...EMPTY_THREAD, items: [said] })).toBe(false)
  })
})

describe('what a message is told (#178)', () => {
  const tool = (over: Record<string, unknown>): ChatItem =>
    ({
      kind: 'tool',
      id: 't',
      name: 'Bash',
      toolKind: 'shell',
      subtitle: '',
      preview: null,
      output: 'done',
      isError: false,
      approval: null,
      ...over
    }) as ChatItem
  const settled: ChatItem[] = [
    { kind: 'user', id: 'u', text: 'q', images: 0 },
    { kind: 'assistant', id: 'a', text: 'x' },
    { kind: 'turn', id: 'e', costUsd: null, durationMs: 1, error: null },
    tool({})
  ]
  it('a settled message is told the same on a switch and when a turn starts', () => {
    for (const it of settled) {
      const base = rowState(it, null, false, true)
      for (const busy of [true, false])
        for (const visible of [true, false])
          expect(rowState(it, 'other', busy, visible)).toEqual(base)
    }
  })
  it('a running tool and the streaming answer are told', () => {
    expect(rowState(tool({ output: null }), null, true, true).live).toBe(true)
    expect(rowState(settled[1]!, 'a', true, true)).toEqual({
      live: false,
      streaming: true,
      visible: true
    })
    expect(rowState(settled[1]!, 'a', true, false).visible).toBe(false)
  })
  it('draws the rest in pieces, a short rest at once', () => {
    expect(earlier(400)).toBe(360)
    expect(earlier(40)).toBe(0)
  })
  it('parses finished text once', () => {
    expect(parsedMarkdown('# one\n\ntwo')).toBe(parsedMarkdown('# one\n\ntwo'))
  })
})

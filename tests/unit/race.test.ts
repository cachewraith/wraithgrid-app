// Races (#168): names, stats and cleanup choices, and the git under them against a real repo:
// same base commit, a runner's work read without touching its index, keep and discard.
import { execFile } from 'node:child_process'
import { writeFileSync } from 'node:fs'
import { copyFile, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { raceSchema } from '@shared/schema'
import type { Race } from '@shared/types'
import {
  addWorktree,
  compareTrees,
  discardRunner,
  gitStatus,
  headCommit,
  keepRunner,
  parseNumstat,
  snapshotTree,
  type GitRunner
} from '../../src/main/git'
import { EMPTY_THREAD, type ChatThread } from '../../src/renderer/lib/chat-thread'
import {
  cleanupRows,
  clockTime,
  costLine,
  diffTotals,
  keepMessage,
  openRace,
  raceBranch,
  raceOfPane,
  raceSlug,
  runnerStats
} from '../../src/renderer/lib/race'

const runner = (id: string, n: number) => ({
  id,
  paneId: `p${n}`,
  accountId: 'a',
  model: null,
  branch: `race/x-${n}`,
  dir: `~/.wraithgrid/worktrees/r/race-x-${n}`
})
const race = (keptId: string | null = null): Race => ({
  id: 'r1',
  prompt: 'Fix the login form',
  createdAt: 1,
  base: { cwd: '~/r', branch: 'main', sha: 'abcdef1' },
  runners: [runner('a', 1), runner('b', 2), runner('c', 3)],
  keptId
})

describe('race names and numbers', () => {
  it('names branches from the prompt', () => {
    expect(raceSlug('Fix the login form, please and thanks')).toBe('fix-the-login-form-pleas')
    expect(raceSlug('  !!! ')).toBe('race')
    expect(raceBranch('fix', 2)).toBe('race/fix-2')
    expect(keepMessage('Add dark mode\nwith a toggle')).toBe('Race: Add dark mode')
    expect(keepMessage('x'.repeat(80))).toHaveLength(66)
  })

  it('sums what each runner reported; time counts the turn still running', () => {
    const t: Pick<ChatThread, 'items' | 'turnStartedAt'> = {
      items: [
        { kind: 'turn', id: 't1', costUsd: 0.25, durationMs: 30_000, error: null, tokens: 900 },
        { kind: 'turn', id: 't2', costUsd: 0.1, durationMs: 12_000, error: null, tokens: 300 }
      ],
      turnStartedAt: 100_000
    }
    const s = runnerStats(t, 105_000)
    expect(s).toEqual({ costUsd: 0.35, tokens: 1200, timeMs: 47_000, turns: 2 })
    expect(costLine(s)).toBe('$0.35')
    expect(costLine({ costUsd: null, tokens: 1200 })).toBe('1.2k tokens')
    expect(costLine({ costUsd: null, tokens: null })).toBe('–')
    expect(runnerStats(EMPTY_THREAD, 0)).toEqual({
      costUsd: null,
      tokens: null,
      timeMs: null,
      turns: 0
    })
    expect(clockTime(47_000)).toBe('0:47')
    expect(clockTime(3_725_000)).toBe('1:02:05')
    expect(diffTotals(parseNumstat('3\t1\ta.ts\n-\t-\timg.png\n0\t2\tb.ts\n'))).toEqual({
      files: 3,
      added: 3,
      removed: 3
    })
  })

  it('finds a pane’s race and the one still open', () => {
    const ws = { races: [race('a'), { ...race(), id: 'r2' }] }
    expect(openRace(ws)?.id).toBe('r2')
    expect(raceOfPane(ws, 'p2')?.id).toBe('r1')
    expect(raceOfPane(ws, 'nope')).toBeNull()
    expect(raceSchema.safeParse(race()).success).toBe(true)
    // One runner is no race.
    expect(raceSchema.safeParse({ ...race(), runners: [runner('a', 1)] }).success).toBe(false)
  })

  it('never ticks a runner with uncommitted work for deleting', () => {
    const rows = cleanupRows(race('a'), 'a', 'merge', { a: 0, b: 2, c: 0 })
    expect(rows.map((r) => [r.runner.id, r.kept, r.checked])).toEqual([
      ['a', true, true],
      ['b', false, false],
      ['c', false, true]
    ])
    // Kept as a pane: it stays, only the others are offered; unknown counts aren't ticked.
    const pane = cleanupRows(race('a'), 'a', 'pane', { b: null, c: 0 })
    expect(pane.map((r) => [r.runner.id, r.checked])).toEqual([
      ['b', false],
      ['c', true]
    ])
  })
})

// An empty global git config, so the user's own config can't change results.
const EMPTY_GITCONFIG = path.join(os.tmpdir(), `wg-empty-gitconfig-race-${process.pid}`)
writeFileSync(EMPTY_GITCONFIG, '')
const git: GitRunner = (args, cwd, opts) =>
  new Promise((resolve, reject) => {
    execFile(
      'git',
      args,
      {
        cwd,
        env: {
          ...process.env,
          GIT_AUTHOR_NAME: 't',
          GIT_AUTHOR_EMAIL: 't@t',
          GIT_COMMITTER_NAME: 't',
          GIT_COMMITTER_EMAIL: 't@t',
          GIT_CONFIG_NOSYSTEM: '1',
          GIT_CONFIG_GLOBAL: EMPTY_GITCONFIG,
          LC_ALL: 'C',
          ...opts?.env
        }
      },
      (err, stdout, stderr) =>
        err ? reject(Object.assign(err, { stderr })) : resolve(String(stdout))
    )
  })

describe('a race in a real repository', { timeout: 30_000 }, () => {
  let dir: string
  let wt: string
  let tmp: string
  beforeEach(async () => {
    dir = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-race-')))
    wt = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-race-wt-')))
    tmp = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-race-idx-')))
    await git(['init', '-q', '-b', 'main'], dir)
    await writeFile(path.join(dir, 'a.txt'), 'one\n')
    await git(['add', '.'], dir)
    await git(['commit', '-qm', 'init'], dir)
  })
  afterEach(async () => {
    for (const d of [dir, wt, tmp])
      await rm(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
  })
  let n = 0
  const snap = async (d: string): Promise<string> => {
    const r = await snapshotTree(git, d, path.join(tmp, `i${++n}`), copyFile)
    if (!r.ok) throw new Error(r.error)
    return r.tree
  }

  it('starts every runner from one commit, compares them and keeps one', async () => {
    const head = await headCommit(git, dir)
    if (!head.ok) throw new Error(head.error)
    expect(head.branch).toBe('main')
    await writeFile(path.join(dir, 'later.txt'), 'l\n')
    await git(['add', '.'], dir)
    await git(['commit', '-qm', 'later'], dir)
    const add = async (b: string): Promise<string> => {
      const r = await addWorktree(git, dir, b, wt, false, 'new', head.sha)
      if (!r.ok) throw new Error(r.error)
      return r.dir
    }
    const one = await add('race/fix-1')
    const two = await add('race/fix-2')
    expect((await addWorktree(git, dir, 'race/x', wt, false, 'new', 'HEAD~1')).ok).toBe(false)
    expect(await readFile(path.join(one, 'later.txt')).catch(() => null)).toBeNull()

    await writeFile(path.join(one, 'a.txt'), 'one\nfrom one\n')
    await writeFile(path.join(one, 'new.txt'), 'n\n')
    await writeFile(path.join(two, 'a.txt'), 'two\n')
    const [t1, t2] = [await snap(one), await snap(two)]
    // Its own index is untouched: the new file is still untracked, nothing staged.
    expect((await gitStatus(git, one)).changed).toBe(2)
    expect(await git(['diff', '--cached', '--name-only'], one)).toBe('')

    const d = await compareTrees(git, one, head.sha, t1, false)
    expect(d.ok && d.files).toEqual([
      { path: 'a.txt', added: 1, removed: 0 },
      { path: 'new.txt', added: 1, removed: 0 }
    ])
    const vs = await compareTrees(git, one, t2, t1, true)
    expect(vs.ok && vs.patch).toContain('+from one')
    expect((await compareTrees(git, one, '--output=x', t1, false)).ok).toBe(false)

    const wrong = await keepRunner(git, one, dir, 'develop', head.sha, 'merge', 'Race: fix')
    expect(!wrong.ok && wrong.error).toMatch(/switch it back to develop/)
    const kept = await keepRunner(git, one, dir, 'main', head.sha, 'merge', 'Race: fix')
    expect(kept).toEqual({ ok: true, detail: 'Merged race/fix-1 into main (1 commit)' })
    expect(await readFile(path.join(dir, 'new.txt'), 'utf8')).toBe('n\n')
    expect((await gitStatus(git, one)).changed).toBe(0)

    const refused = await discardRunner(git, two, false)
    expect(!refused.ok && refused.error).toMatch(/1 uncommitted/)
    expect(await discardRunner(git, two, true)).toEqual({ ok: true, detail: 'Deleted race/fix-2' })
    expect(await git(['branch', '--list'], dir)).not.toContain('race/fix-2')
    const other = await addWorktree(git, dir, 'feat/y', wt)
    expect(other.ok && (await discardRunner(git, other.dir, true))).toEqual({
      ok: false,
      error: 'Not a race branch.'
    })
  })

  it('cherry-picks a runner’s commits and undoes a conflicting merge', async () => {
    const head = await headCommit(git, dir)
    if (!head.ok) throw new Error(head.error)
    const one = await addWorktree(git, dir, 'race/c-1', wt, false, 'new', head.sha)
    if (!one.ok) throw new Error(one.error)
    await writeFile(path.join(one.dir, 'b.txt'), 'b\n')
    await git(['add', '.'], one.dir)
    await git(['commit', '-qm', 'b'], one.dir)
    expect(await keepRunner(git, one.dir, dir, 'main', head.sha, 'cherry-pick', 'x')).toEqual({
      ok: true,
      detail: 'Cherry-picked 1 commit of race/c-1 onto main'
    })
    const two = await addWorktree(git, dir, 'race/c-2', wt, false, 'new', head.sha)
    if (!two.ok) throw new Error(two.error)
    await writeFile(path.join(two.dir, 'a.txt'), 'theirs\n')
    await writeFile(path.join(dir, 'a.txt'), 'ours\n')
    await git(['commit', '-qam', 'ours'], dir)
    const r = await keepRunner(git, two.dir, dir, 'main', head.sha, 'merge', 'Race: c')
    expect(!r.ok && r.error).toMatch(/nothing was changed/)
    expect((await gitStatus(git, dir)).changed).toBe(0)
    expect(await readFile(path.join(dir, 'a.txt'), 'utf8')).toBe('ours\n')
  })
})

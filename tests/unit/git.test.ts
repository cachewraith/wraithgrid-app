import { execFile } from 'node:child_process'
import { writeFileSync } from 'node:fs'
import { lstat, mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  BRANCH_PATTERN,
  DIFF_MAX_BYTES,
  addWorktree,
  checkWorktree,
  commitAll,
  commitFiles,
  createPullRequest,
  defaultBase,
  discardFile,
  explainWorktreeError,
  gitDiff,
  gitLog,
  gitShow,
  gitStatus,
  isOwnWorktree,
  listBranches,
  parseBranches,
  parseNameStatus,
  parseStatus,
  parsePrUrl,
  parseRemoteBranches,
  prBody,
  prCreateArgs,
  prDraft,
  prTextProblem,
  pullBranch,
  pullRequestLink,
  pullRequestUrl,
  pushBranch,
  removeWorktree,
  switchBranch,
  worktreeDir,
  type GitRunner
} from '../../src/main/git'
import { newWorktreesRoot } from '../../src/main/paths'
import { lineNumbers, parsePatch, sameDiff } from '../../src/renderer/lib/diff'
import { matches } from '../../src/renderer/lib/search'

/** A name that needs quoting; Windows allows no `"` in one. */
const ODD = process.platform === 'win32' ? 'n ü.txt' : 'n ü".txt'

// An empty global git config, so the user's own config can't change results. Not
// os.devNull: on Windows that is \\.\nul, which git refuses to open.
const EMPTY_GITCONFIG = path.join(os.tmpdir(), `wg-empty-gitconfig-${process.pid}`)
writeFileSync(EMPTY_GITCONFIG, '')

const realGit: GitRunner = (args, cwd) =>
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
          LC_ALL: 'C'
        }
      },
      (err, stdout, stderr) =>
        err ? reject(Object.assign(err, { stderr })) : resolve(String(stdout))
    )
  })

describe('parseStatus', () => {
  it('reads the branch, ahead/behind and the change count', () => {
    expect(parseStatus('## main...origin/main [ahead 2, behind 1]\n M a.ts\n?? b.ts\n')).toEqual({
      branch: 'main',
      ahead: 2,
      behind: 1,
      changed: 2
    })
    expect(parseStatus('## feat/x\n')).toEqual({
      branch: 'feat/x',
      ahead: 0,
      behind: 0,
      changed: 0
    })
    expect(parseStatus('## No commits yet on main\n?? a\n').branch).toBe('main')
    expect(parseStatus('## HEAD (no branch)\n').branch).toBeNull()
  })

  it('reports a non-repo when git fails', async () => {
    const failing: GitRunner = () => Promise.reject(new Error('not a git repository'))
    expect(await gitStatus(failing, '/x')).toMatchObject({ repo: false, changed: 0 })
  })
})

describe('branch names', () => {
  it('accepts plain names and refuses option-like or unsafe ones', () => {
    for (const ok of ['feat/rate-limit', 'fix_1', 'v1.2'])
      expect(BRANCH_PATTERN.test(ok)).toBe(true)
    for (const bad of ['-b', '--force', 'a..b', 'a b', 'x.lock', 'x/', 'a//b', '', 'a;rm'])
      expect(BRANCH_PATTERN.test(bad)).toBe(false)
  })

  it('never runs git for a refused name', async () => {
    let called = false
    const spy: GitRunner = () => {
      called = true
      return Promise.resolve('')
    }
    expect(await addWorktree(spy, '/r', '--upload-pack=x', '/w')).toMatchObject({ ok: false })
    expect(called).toBe(false)
  })

  it('says plainly when a branch is checked out in another folder (#162)', () => {
    for (const line of [
      "'feat/x' is already checked out at '/w/api/feat-x'",
      "'feat/x' is already used by worktree at '/w/api/feat-x'"
    ])
      expect(explainWorktreeError(line, 'feat/x')).toBe(
        'feat/x is already checked out in /w/api/feat-x. A branch can be open in one folder at a time: open that folder, or pick another branch.'
      )
    expect(explainWorktreeError('something else', 'x')).toBe('something else')
  })

  it('opens only a branch git lists, never a name from outside as an option (#162)', async () => {
    const calls: string[][] = []
    const run: GitRunner = (args) => {
      calls.push(args)
      if (args[0] === 'rev-parse') return Promise.resolve('/r\n')
      if (args[0] === 'for-each-ref') return Promise.resolve('refs/heads/main\0now\0\n')
      return Promise.resolve('')
    }
    expect(await addWorktree(run, '/r', 'nope', '/w', false, 'local')).toEqual({
      ok: false,
      error: 'No branch nope here any more.'
    })
    expect(calls.some((a) => a[0] === 'worktree')).toBe(false)
  })

  it('puts worktrees under the root, one folder per repo, slashes flattened', () => {
    expect(worktreeDir('/h/wt', '/code/api', 'feat/x')).toBe(path.join('/h/wt', 'api', 'feat-x'))
  })
})

describe('gitDiff', () => {
  it('cuts a huge diff and says so', async () => {
    const big = 'x'.repeat(DIFF_MAX_BYTES + 10)
    const run: GitRunner = (args) => Promise.resolve(args[0] === 'diff' ? big : '')
    const r = await gitDiff(run, '/r')
    expect(r.ok && r.truncated).toBe(true)
    expect(r.ok && r.patch.length).toBe(DIFF_MAX_BYTES)
  })
})

// These suites spawn many Git processes; Windows runners can exceed the unit-test default.
const REAL_GIT_TIMEOUT = 30_000

describe('with a real repository', { timeout: REAL_GIT_TIMEOUT }, () => {
  let dir: string
  let wt: string
  beforeEach(async () => {
    dir = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-git-')))
    wt = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-wt-')))
    await realGit(['init', '-q', '-b', 'main'], dir)
    await writeFile(path.join(dir, 'a.txt'), 'one\n')
    await realGit(['add', '.'], dir)
    await realGit(['commit', '-qm', 'init'], dir)
  })
  afterEach(async () => {
    await rm(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
    await rm(wt, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
  })

  it('reads status and diff, and adds a worktree on a new branch', async () => {
    await writeFile(path.join(dir, 'a.txt'), 'two\n')
    await writeFile(path.join(dir, 'new.txt'), 'n\n')
    expect(await gitStatus(realGit, dir)).toEqual({
      repo: true,
      branch: 'main',
      ahead: 0,
      behind: 0,
      changed: 2
    })
    const d = await gitDiff(realGit, dir)
    expect(d.ok && d.changes.map((c) => [c.status, c.path])).toEqual([
      ['M', 'a.txt'],
      ['?', 'new.txt']
    ])
    const files = d.ok ? parsePatch(d.patch) : []
    expect(files).toHaveLength(1)
    expect(files[0]).toMatchObject({ path: 'a.txt', added: 1, removed: 1 })

    const r = await addWorktree(realGit, dir, 'feat/x', wt)
    expect(r).toEqual({ ok: true, dir: path.join(wt, path.basename(dir), 'feat-x') })
    expect(r.ok && (await gitStatus(realGit, r.dir)).branch).toBe('feat/x')
    // The same branch twice is git's error, passed on.
    const again = await addWorktree(realGit, dir, 'feat/x', wt)
    expect(again.ok).toBe(false)
    expect(!again.ok && again.error).toMatch(/already exists/)
    // A team agent (#79) takes the same folder again, or its branch once the folder is gone.
    expect(await addWorktree(realGit, dir, 'feat/x', wt, true)).toEqual(r)
    await rm(path.join(wt, path.basename(dir), 'feat-x'), { recursive: true, force: true })
    await realGit(['worktree', 'prune'], dir)
    expect(await addWorktree(realGit, dir, 'feat/x', wt, true)).toEqual(r)
  })

  it('opens an existing local or remote branch in a worktree, next to the repo (#162)', async () => {
    await realGit(['branch', 'feat/old'], dir)
    const r = await addWorktree(realGit, dir, 'feat/old', wt, false, 'local')
    expect(r).toEqual({ ok: true, dir: path.join(wt, path.basename(dir), 'feat-old') })
    expect(r.ok && (await gitStatus(realGit, r.dir)).branch).toBe('feat/old')
    // The main checkout stays where it was.
    expect((await gitStatus(realGit, dir)).branch).toBe('main')
    // Checked out there already: said plainly, with the folder.
    const twice = await addWorktree(realGit, dir, 'feat/old', wt, false, 'local')
    expect(!twice.ok && twice.error).toMatch(/^feat\/old is already checked out in .*feat-old\./)
    const main = await addWorktree(realGit, dir, 'main', wt, false, 'local')
    expect(!main.ok && main.error).toMatch(/^main is already checked out in /)

    // A worktree made from a worktree goes with the repo's others, not inside its folder name.
    const fromWt = await addWorktree(realGit, r.ok ? r.dir : dir, 'feat/next', wt)
    expect(fromWt).toEqual({ ok: true, dir: path.join(wt, path.basename(dir), 'feat-next') })

    // A remote branch nobody has locally: a new local branch tracking it.
    const bare = path.join(wt, 'remote.git')
    await realGit(['init', '-q', '--bare', bare], wt)
    await realGit(['remote', 'add', 'origin', bare], dir)
    await realGit(['push', '-q', 'origin', 'main:feat/remote'], dir)
    await realGit(['fetch', '-q', 'origin'], dir)
    const rem = await addWorktree(realGit, dir, 'origin/feat/remote', wt, false, 'remote')
    expect(rem).toEqual({ ok: true, dir: path.join(wt, path.basename(dir), 'feat-remote') })
    expect(rem.ok && (await realGit(['rev-parse', '--abbrev-ref', '@{u}'], rem.dir)).trim()).toBe(
      'origin/feat/remote'
    )
    expect(await addWorktree(realGit, dir, 'origin/nope', wt, false, 'remote')).toEqual({
      ok: false,
      error: 'No branch origin/nope here any more.'
    })
  })

  it('starts a new worktree from the fetched origin default branch, else from HEAD with a note', async () => {
    const none = await addWorktree(realGit, dir, 'feat/n', wt, false, 'new', null, {
      fromRemote: true
    })
    expect(none.ok && none.note).toMatch(/^This repo has no origin remote/)
    const bare = path.join(wt, 'origin.git')
    await realGit(['init', '-q', '--bare', '-b', 'main', bare], wt)
    await realGit(['remote', 'add', 'origin', bare], dir)
    await realGit(['push', '-q', '-u', 'origin', 'main'], dir)
    await realGit(['remote', 'set-head', 'origin', 'main'], dir)
    const pushed = (await realGit(['rev-parse', 'HEAD'], dir)).trim()
    await writeFile(path.join(dir, 'local.txt'), 'l\n')
    await realGit(['add', '.'], dir)
    await realGit(['commit', '-qm', 'local'], dir)
    const r = await addWorktree(realGit, dir, 'feat/r', wt, false, 'new', null, {
      fromRemote: true
    })
    expect(r).toEqual({ ok: true, dir: path.join(wt, path.basename(dir), 'feat-r') })
    expect(r.ok && (await realGit(['rev-parse', 'HEAD'], r.dir)).trim()).toBe(pushed)
    // No upstream: a push never goes to main.
    await expect(
      realGit(['rev-parse', '--abbrev-ref', '@{u}'], r.ok ? r.dir : dir)
    ).rejects.toThrow()
    await rm(bare, { recursive: true, force: true })
    const off = await addWorktree(realGit, dir, 'feat/o', wt, false, 'new', null, {
      fromRemote: true
    })
    expect(off.ok && off.note).toMatch(/^Couldn’t fetch origin .*this folder's commit\.$/)
    expect(off.ok && (await realGit(['rev-parse', 'HEAD'], off.dir)).trim()).not.toBe(pushed)
  })

  it('commits everything, then pushes the branch with an upstream on the first push', async () => {
    expect(await commitAll(realGit, dir, '  ')).toEqual({
      ok: false,
      error: 'Write a commit message first.'
    })
    expect(await pushBranch(realGit, dir)).toEqual({
      ok: false,
      error: 'This repository has no remote to push to.'
    })
    await writeFile(path.join(dir, 'a.txt'), 'two\n')
    await writeFile(path.join(dir, 'b.txt'), 'b\n')
    const c = await commitAll(realGit, dir, 'feat: two files')
    expect(c.ok && c.detail).toMatch(/^Committed [0-9a-f]+$/)
    expect((await gitStatus(realGit, dir)).changed).toBe(0)
    expect((await realGit(['log', '-1', '--format=%s'], dir)).trim()).toBe('feat: two files')

    const bare = path.join(wt, 'remote.git')
    await realGit(['init', '-q', '--bare', bare], wt)
    await realGit(['remote', 'add', 'origin', bare], dir)
    expect(await pushBranch(realGit, dir)).toEqual({ ok: true, detail: 'Pushed main to origin' })
    await writeFile(path.join(dir, 'c.txt'), 'c\n')
    await commitAll(realGit, dir, 'more')
    expect(await pushBranch(realGit, dir)).toEqual({ ok: true, detail: 'Pushed main' })
    expect((await realGit(['log', '-1', '--format=%s', 'main'], bare)).trim()).toBe('more')

    // The remote is a local folder, not GitHub or GitLab.
    expect(await pullRequestLink(realGit, dir)).toEqual({
      ok: false,
      error: 'Pull requests open for GitHub and GitLab remotes only.'
    })
  })

  const write = (name: string, text: string): Promise<void> => writeFile(path.join(dir, name), text)
  const read = (name: string): Promise<string> => readFile(path.join(dir, name), 'utf8')
  const status = async (): Promise<string[]> =>
    (await realGit(['status', '--porcelain', '-z', '--untracked-files=all'], dir))
      .split('\0')
      .filter(Boolean)
  const changed = async () => {
    const d = await gitDiff(realGit, dir)
    return d.ok ? d.changes : []
  }
  const discard = async (file: string, cwd = dir) =>
    discardFile(realGit, cwd, file, (await changed()).find((c) => c.path === file)?.stamp ?? '')

  /** a.txt edited, b partly staged, c.txt → d.txt, gone.txt deleted, two new files. */
  const messy = async (): Promise<void> => {
    await mkdir(path.join(dir, 'sub'))
    await write('b.txt', 'b\n')
    await write('c.txt', 'c1\nc2\nc3\n')
    await write('gone.txt', 'g\n')
    await write('sub/t[1].txt', 'x\n')
    await write('sub/t1.txt', 'x\n')
    await commitAll(realGit, dir, 'base')
    await write('a.txt', 'two\n')
    await write('b.txt', 'staged\n')
    await realGit(['add', 'b.txt'], dir)
    await write('b.txt', 'unstaged\n')
    await realGit(['mv', 'c.txt', 'd.txt'], dir)
    await rm(path.join(dir, 'gone.txt'))
    await write('sub/t[1].txt', 'y\n')
    await write('sub/t1.txt', 'y\n')
    await write(ODD, 'new\n')
    await write('other.txt', 'other\n')
  }

  it('commits only the chosen files and leaves the others as they were', async () => {
    await messy()
    expect((await changed()).map((c) => [c.status, c.from, c.path])).toEqual([
      ['M', null, 'a.txt'],
      ['M', null, 'b.txt'],
      ['R', 'c.txt', 'd.txt'],
      ['D', null, 'gone.txt'],
      ['M', null, 'sub/t1.txt'],
      ['M', null, 'sub/t[1].txt'],
      ['?', null, ODD],
      ['?', null, 'other.txt']
    ])
    // From a subfolder too: paths are the repo's. `t[1].txt` is a name, not a pattern.
    const files = ['d.txt', 'gone.txt', 'sub/t[1].txt', ODD]
    const r = await commitFiles(realGit, path.join(dir, 'sub'), 'some', files)
    expect(r.ok && r.detail).toMatch(/^Committed [0-9a-f]+$/)
    expect(
      (await realGit(['show', '--name-status', '-M', '-z', '--format=', 'HEAD'], dir))
        .split('\0')
        .filter(Boolean)
    ).toEqual(['R100', 'c.txt', 'd.txt', 'D', 'gone.txt', 'A', ODD, 'M', 'sub/t[1].txt'])
    expect(await status()).toEqual([' M a.txt', 'MM b.txt', ' M sub/t1.txt', '?? other.txt'])
    expect(await realGit(['show', ':b.txt'], dir)).toBe('staged\n')
    expect(await read('b.txt')).toBe('unstaged\n')
  })

  it('refuses paths git does not list, and puts new files back when a commit fails', async () => {
    await messy()
    const before = await status()
    for (const bad of ['../x', '/etc/passwd', '--amend', ':/', '.', '.git/config', 'a.tx?'])
      expect(await commitFiles(realGit, dir, 'm', ['a.txt', bad])).toEqual({
        ok: false,
        error: `${bad} has no changes any more.`
      })
    expect(await commitFiles(realGit, dir, 'm', [])).toMatchObject({ ok: false })
    expect(await commitFiles(realGit, dir, ' ', ['a.txt'])).toMatchObject({ ok: false })
    await writeFile(path.join(dir, '.git/hooks/pre-commit'), '#!/bin/sh\nexit 1\n', { mode: 0o755 })
    expect((await commitFiles(realGit, dir, 'm', ['a.txt', 'other.txt'])).ok).toBe(false)
    expect(await status()).toEqual(before)
  })

  it('makes a first commit of chosen files', async () => {
    const fresh = path.join(wt, 'fresh')
    await mkdir(fresh)
    await realGit(['init', '-q'], fresh)
    await writeFile(path.join(fresh, 'x'), 'x')
    await writeFile(path.join(fresh, 'y'), 'y')
    const d = await gitDiff(realGit, fresh)
    expect(d.ok && d.changes.map((c) => c.path)).toEqual(['x', 'y'])
    expect((await commitFiles(realGit, fresh, 'first', ['x'])).ok).toBe(true)
    expect(await realGit(['status', '--porcelain'], fresh)).toBe('?? y\n')
  })

  it('discards one file of any kind and touches nothing else', async () => {
    await messy()
    await write('added.txt', 'a\n')
    await realGit(['add', 'added.txt'], dir)
    expect(await discard('a.txt')).toEqual({ ok: true, detail: 'Discarded a.txt' })
    expect(await read('a.txt')).toBe('one\n')
    for (const f of ['b.txt', 'd.txt', 'gone.txt', 'sub/t[1].txt', 'added.txt'])
      expect(await discard(f, path.join(dir, 'sub'))).toEqual({
        ok: true,
        detail: `Discarded ${f}`
      })
    expect(await read('c.txt')).toBe('c1\nc2\nc3\n')
    expect(await read('gone.txt')).toBe('g\n')
    expect(await discard(ODD)).toEqual({ ok: true, detail: `Deleted ${ODD}` })
    expect(await status()).toEqual([' M sub/t1.txt', '?? other.txt'])
  })

  it('discards nothing that was not shown: changed, gone, in the way or outside', async () => {
    await messy()
    const listed = await changed()
    const stampOf = (f: string): string => listed.find((c) => c.path === f)!.stamp
    await write('a.txt', 'six\n')
    await write('other.txt', 'more\n')
    for (const f of ['a.txt', 'other.txt'])
      expect(await discardFile(realGit, dir, f, stampOf(f))).toEqual({
        ok: false,
        error: `${f} changed just now. Look at it again first.`
      })
    expect(await read('a.txt')).toBe('six\n')
    for (const bad of ['../x', '/etc/passwd', '--', '.git/config', 'sub', ''])
      expect((await discardFile(realGit, dir, bad, 'gone')).ok).toBe(false)
    // A new file where the renamed one was, or a deleted one put back, is not overwritten.
    await write('c.txt', 'mine\n')
    expect((await discard('d.txt')).ok).toBe(false)
    expect(await read('c.txt')).toBe('mine\n')
    await realGit(['rm', '-q', '--cached', 'a.txt'], dir)
    expect((await discard('a.txt')).ok).toBe(false)
    expect(await read('a.txt')).toBe('six\n')
    // A repository inside this one is a folder.
    await mkdir(path.join(dir, 'nested'))
    await realGit(['init', '-q'], path.join(dir, 'nested'))
    await writeFile(path.join(dir, 'nested', 'f'), 'f')
    await realGit(['add', 'f'], path.join(dir, 'nested'))
    await realGit(['commit', '-qm', 'n'], path.join(dir, 'nested'))
    expect(await discard('nested/')).toMatchObject({ ok: false })
    expect((await lstat(path.join(dir, 'nested', 'f'))).isFile()).toBe(true)
  })

  it.skipIf(process.platform === 'win32')('never follows a symlink out of the repo', async () => {
    const out = path.join(wt, 'out')
    await mkdir(out)
    await writeFile(path.join(out, 'f.txt'), 'outside\n')
    // An untracked link goes; what it points at stays.
    await symlink(path.join(out, 'f.txt'), path.join(dir, 'link'))
    expect((await discard('link')).ok).toBe(true)
    expect(await readFile(path.join(out, 'f.txt'), 'utf8')).toBe('outside\n')
    // A tracked folder swapped for a link: its files are listed as deleted.
    await mkdir(path.join(dir, 'sub'))
    await write('sub/f.txt', 'in\n')
    await write('sub/g.txt', 'in\n')
    await commitAll(realGit, dir, 'sub')
    await rm(path.join(dir, 'sub'), { recursive: true })
    await symlink(out, path.join(dir, 'sub'))
    for (const f of ['sub/f.txt', 'sub/g.txt']) expect((await discard(f)).ok).toBe(false)
    expect(await readFile(path.join(out, 'f.txt'), 'utf8')).toBe('outside\n')
    await expect(lstat(path.join(out, 'g.txt'))).rejects.toThrow()
    expect((await lstat(path.join(dir, 'sub'))).isSymbolicLink()).toBe(true)
  })

  it('leaves a conflicted file alone', async () => {
    await realGit(['checkout', '-qb', 'feat'], dir)
    await write('a.txt', 'feat\n')
    await commitAll(realGit, dir, 'feat')
    await realGit(['checkout', '-q', 'main'], dir)
    await write('a.txt', 'main\n')
    await commitAll(realGit, dir, 'main')
    await realGit(['merge', 'feat'], dir).catch(() => undefined)
    expect(await discard('a.txt')).toEqual({
      ok: false,
      error: 'a.txt is in conflict: resolve it first.'
    })
  })

  it('lists branches newest first and switches local, remote and new ones', async () => {
    const bare = path.join(wt, 'remote.git')
    await realGit(['init', '-q', '--bare', bare], wt)
    await realGit(['remote', 'add', 'origin', bare], dir)
    await realGit(['push', '-q', '-u', 'origin', 'main'], dir)
    // A branch only the remote has (pushed from another checkout).
    await realGit(['push', '-q', 'origin', 'main:refs/heads/theirs'], dir)
    await realGit(['fetch', '-q', 'origin'], dir)
    await realGit(['branch', '-q', 'older'], dir)

    const list = await listBranches(realGit, dir)
    if (!list.ok) throw new Error(list.error)
    expect(list.current).toBe('main')
    expect(list.local.map((b) => b.name).sort()).toEqual(['main', 'older'])
    expect(list.local.find((b) => b.name === 'main')!.upstream).toBe('origin/main')
    expect(list.remote.map((b) => b.name)).toEqual(['origin/theirs'])

    expect(await switchBranch(realGit, dir, { kind: 'local', name: 'older' })).toEqual({
      ok: true,
      detail: 'Switched to older'
    })
    expect(await switchBranch(realGit, dir, { kind: 'remote', name: 'origin/theirs' })).toEqual({
      ok: true,
      detail: 'Switched to theirs'
    })
    expect((await realGit(['rev-parse', '--abbrev-ref', '@{u}'], dir)).trim()).toBe('origin/theirs')
    expect(await switchBranch(realGit, dir, { kind: 'create', name: 'feat/new' })).toEqual({
      ok: true,
      detail: 'Switched to feat/new'
    })
    expect(await switchBranch(realGit, dir, { kind: 'local', name: 'feat/new' })).toEqual({
      ok: true,
      detail: 'Already on feat/new'
    })
  })

  it('refuses names git did not list, bad new names, and a switch that would lose changes', async () => {
    expect(await switchBranch(realGit, dir, { kind: 'local', name: '--orphan=x' })).toEqual({
      ok: false,
      error: 'No branch --orphan=x here any more.'
    })
    expect(await switchBranch(realGit, dir, { kind: 'create', name: '-x' })).toEqual({
      ok: false,
      error: 'Not a valid branch name.'
    })
    await realGit(['switch', '-qc', 'other'], dir)
    await writeFile(path.join(dir, 'a.txt'), 'other\n')
    await realGit(['commit', '-qam', 'other'], dir)
    await realGit(['switch', '-q', 'main'], dir)
    await writeFile(path.join(dir, 'a.txt'), 'uncommitted\n')
    const r = await switchBranch(realGit, dir, { kind: 'local', name: 'other' })
    expect(r.ok).toBe(false)
    expect(!r.ok && r.error).toMatch(/local changes/)
    expect((await gitStatus(realGit, dir)).branch).toBe('main')
  })

  it('removes only linked worktrees, and dirty ones only when forced', async () => {
    expect(await checkWorktree(realGit, dir)).toEqual({
      ok: false,
      error: 'Not a linked worktree.'
    })
    const r = await addWorktree(realGit, dir, 'feat/y', wt)
    if (!r.ok) throw new Error(r.error)
    expect(await checkWorktree(realGit, r.dir)).toEqual({
      ok: true,
      branch: 'feat/y',
      changed: 0,
      mainRoot: dir
    })
    await writeFile(path.join(r.dir, 'wip.txt'), 'w\n')
    const refused = await removeWorktree(realGit, r.dir, false)
    expect(refused.ok).toBe(false)
    expect(!refused.ok && refused.error).toMatch(/^1 uncommitted files/)
    expect(await removeWorktree(realGit, r.dir, true)).toEqual({
      ok: true,
      detail: 'Kept branch feat/y'
    })
    expect((await realGit(['worktree', 'list'], dir)).split('\n').filter(Boolean)).toHaveLength(1)
    // The branch stays.
    expect((await realGit(['branch', '--list', 'feat/y'], dir)).trim()).toBe('feat/y')
  })

  it('knows its own worktrees in a chosen folder, and never the user’s', async () => {
    const r = await addWorktree(realGit, dir, 'feat/z', wt)
    if (!r.ok) throw new Error(r.error)
    expect(await isOwnWorktree(r.dir)).toBe(true)
    const theirs = path.join(wt, 'theirs')
    await realGit(['worktree', 'add', '-b', 'own', theirs], dir)
    expect(await isOwnWorktree(theirs)).toBe(false)
    expect(await isOwnWorktree(dir)).toBe(false)
    // A folder that holds the project would put the worktree inside the checkout.
    expect(await addWorktree(realGit, dir, 'feat/in', path.dirname(dir))).toMatchObject({
      ok: false,
      error: expect.stringContaining('Pick another folder')
    })
  })

  it('can leave whitespace out of the diff', async () => {
    await writeFile(path.join(dir, 'a.txt'), '  one\n')
    const d = await gitDiff(realGit, dir, true)
    expect(d.ok && d.patch).toBe('')
    const all = await gitDiff(realGit, dir)
    expect(all.ok && all.patch).not.toBe('')
  })

  it('takes only a full path as the worktree folder', () => {
    const home = path.resolve('/home/u')
    expect(newWorktreesRoot(home, ' ')).toBe(path.join(home, '.wraithgrid', 'worktrees'))
    expect(newWorktreesRoot(home, '~/wt/../trees')).toBe(path.join(home, 'trees'))
    expect(newWorktreesRoot(home, '../trees')).toBeNull()
  })
})

describe('parseBranches', () => {
  it('skips remote HEAD and remote branches checked out locally', () => {
    const out = [
      'refs/heads/main\x002 hours ago\x00origin/main',
      'refs/heads/fix\x003 days ago\x00',
      'refs/remotes/origin/HEAD\x002 hours ago\x00',
      'refs/remotes/origin/main\x002 hours ago\x00',
      'refs/remotes/origin/fix\x003 days ago\x00',
      'refs/remotes/origin/new\x001 hour ago\x00'
    ].join('\n')
    expect(parseBranches(out, 'main')).toEqual({
      current: 'main',
      local: [
        { name: 'main', when: '2 hours ago', upstream: 'origin/main' },
        { name: 'fix', when: '3 days ago', upstream: null }
      ],
      remote: [{ name: 'origin/new', when: '1 hour ago' }]
    })
  })
})

describe('pullRequestUrl', () => {
  it('builds GitHub and GitLab pages from https and ssh remotes', () => {
    expect(pullRequestUrl('git@github.com:acme/app.git', 'feat/x')).toBe(
      'https://github.com/acme/app/compare/feat%2Fx?expand=1'
    )
    expect(pullRequestUrl('https://github.com/acme/app', 'b')).toBe(
      'https://github.com/acme/app/compare/b?expand=1'
    )
    expect(pullRequestUrl('https://token@github.com/acme/app.git\n', 'b')).toBe(
      'https://github.com/acme/app/compare/b?expand=1'
    )
    expect(pullRequestUrl('ssh://git@gitlab.com/group/sub/app.git', 'b')).toBe(
      'https://gitlab.com/group/sub/app/-/merge_requests/new?merge_request%5Bsource_branch%5D=b'
    )
    expect(pullRequestUrl('https://example.com/acme/app.git', 'b')).toBeNull()
    expect(pullRequestUrl('https://github.com.evil.io/acme/app', 'b')).toBeNull()
  })
})

describe('pull requests through gh', () => {
  /** A fake git for a branch `feat` on a github.com remote; `upstream`: it was pushed. */
  const fakeGit =
    (upstream: boolean, calls: string[] = []): GitRunner =>
    async (args) => {
      calls.push(args.join(' '))
      if (args[0] === 'rev-parse' && args.includes('@{u}')) {
        if (!upstream) throw new Error('no upstream')
        return 'origin/feat\n'
      }
      if (args[0] === 'rev-parse') return 'feat\n'
      if (args[0] === 'rev-list') return '0\t0\n'
      if (args[0] === 'remote')
        return args.length === 1 ? 'origin\n' : 'git@github.com:acme/app.git\n'
      if (args[0] === 'for-each-ref') return 'refs/remotes/origin/HEAD\nrefs/remotes/origin/main\n'
      if (args[0] === 'symbolic-ref') return 'refs/remotes/origin/main\n'
      if (args[0] === 'log' && args.includes('-1')) return 'fix: c\n'
      if (args[0] === 'log') return 'feat: b\nfix: c\n'
      return ''
    }
  const req = { title: 'Fix c', body: '- a', base: 'main', draft: false }

  it('builds argv words that keep dashes as text, and reads the link back', () => {
    expect(prCreateArgs({ title: ' -x ', body: '--b\nl', base: 'main', draft: true })).toEqual([
      'pr',
      'create',
      '--title=-x',
      '--body=--b\nl',
      '--base=main',
      '--draft'
    ])
    expect(parsePrUrl('Creating pull request\n\nhttps://github.com/acme/app/pull/12\n')).toBe(
      'https://github.com/acme/app/pull/12'
    )
    expect(parsePrUrl('https://github.com/acme/app/compare/x')).toBeNull()
    expect(
      parseRemoteBranches(
        'refs/remotes/origin/HEAD\nrefs/remotes/origin/dev\nrefs/remotes/origin/feat\n',
        'origin',
        'feat'
      )
    ).toEqual(['dev'])
    expect(defaultBase('', 'origin', ['dev', 'master'])).toBe('master')
    expect(prBody('a\n\nb\n')).toBe('- a\n- b')
    expect(prTextProblem(' ', '')).not.toBeNull()
    expect(prTextProblem('a\nb', '')).not.toBeNull()
    expect(prTextProblem('ok', 'multi\nline')).toBeNull()
  })

  it('fills the form when gh is signed in, and says why not otherwise', async () => {
    const ok: GitRunner = async () => ''
    const r = await prDraft(fakeGit(true), ok, '/r')
    expect(r).toEqual({
      ok: true,
      draft: {
        gh: 'ready',
        branch: 'feat',
        base: 'main',
        bases: ['main'],
        title: 'fix: c',
        body: '- feat: b\n- fix: c'
      }
    })
    const missing: GitRunner = () =>
      Promise.reject(Object.assign(new Error('spawn gh ENOENT'), { code: 'ENOENT' }))
    const out: GitRunner = () => Promise.reject(Object.assign(new Error('x'), { code: 1 }))
    expect(await prDraft(fakeGit(true), missing, '/r')).toMatchObject({ draft: { gh: 'missing' } })
    expect(await prDraft(fakeGit(true), out, '/r')).toMatchObject({ draft: { gh: 'signed-out' } })
  })

  it('pushes a branch without an upstream first, and only to a listed base', async () => {
    const calls: string[] = []
    let ghArgs: string[] = []
    const gh: GitRunner = async (args) => {
      ghArgs = args
      return 'https://github.com/acme/app/pull/9\n'
    }
    expect(await createPullRequest(fakeGit(false), gh, '/r', { ...req, base: '--exec=x' })).toEqual(
      {
        ok: false,
        error: 'origin has no branch --exec=x.'
      }
    )
    expect(ghArgs).toEqual([])
    expect(await createPullRequest(fakeGit(false, calls), gh, '/r', req)).toEqual({
      ok: true,
      url: 'https://github.com/acme/app/pull/9',
      existed: false
    })
    expect(calls).toContain('push --set-upstream origin feat')
    expect(ghArgs.slice(0, 2)).toEqual(['pr', 'create'])
    const exists: GitRunner = () =>
      Promise.reject(
        Object.assign(new Error('Command failed'), {
          stderr:
            'a pull request for branch "feat" into branch "main" already exists:\nhttps://github.com/acme/app/pull/4\n'
        })
      )
    expect(await createPullRequest(fakeGit(true), exists, '/r', req)).toEqual({
      ok: true,
      url: 'https://github.com/acme/app/pull/4',
      existed: true
    })
  })
})

describe('parsePatch', () => {
  it('splits files and counts lines, with renames, new files and binaries', () => {
    const patch = [
      'diff --git a/src/x.ts b/src/x.ts',
      'index 1..2 100644',
      '--- a/src/x.ts',
      '+++ b/src/x.ts',
      '@@ -1,2 +1,2 @@',
      ' keep',
      '-old',
      '+new',
      '\\ No newline at end of file',
      'diff --git a/n.md b/n.md',
      'new file mode 100644',
      '--- /dev/null',
      '+++ b/n.md',
      '@@ -0,0 +1 @@',
      '+hi',
      'diff --git a/old.ts b/new.ts',
      'similarity index 100%',
      'rename from old.ts',
      'rename to new.ts',
      'diff --git a/img.png b/img.png',
      'Binary files a/img.png and b/img.png differ',
      ''
    ].join('\n')
    const files = parsePatch(patch)
    expect(files.map((f) => [f.path, f.status, f.added, f.removed, f.binary])).toEqual([
      ['src/x.ts', 'modified', 1, 1, false],
      ['n.md', 'added', 1, 0, false],
      ['new.ts', 'renamed', 0, 0, false],
      ['img.png', 'modified', 0, 0, true]
    ])
    expect(files[0]!.lines.map((l) => l.kind)).toEqual(['hunk', 'ctx', 'del', 'add', 'meta'])
    expect(files[2]!.oldPath).toBe('old.ts')
  })

  it('returns nothing for an empty diff', () => {
    expect(parsePatch('')).toEqual([])
  })
})

describe('palette search', () => {
  it('needs every word, in any order, case-insensitive', () => {
    expect(matches('api work', 'api-server work · main')).toBe(true)
    expect(matches('WORK api', 'api-server work')).toBe(true)
    expect(matches('api infra', 'api-server work')).toBe(false)
    expect(matches('  ', 'anything')).toBe(true)
  })
})

describe('pull and history (real git)', { timeout: REAL_GIT_TIMEOUT }, () => {
  let root: string
  const init = async (): Promise<{ dir: string; other: string }> => {
    root = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-pull-')))
    const bare = path.join(root, 'remote.git')
    const dir = path.join(root, 'mine')
    const other = path.join(root, 'theirs')
    await realGit(['init', '-q', '--bare', '-b', 'main', bare], root)
    await realGit(['clone', '-q', bare, dir], root)
    await realGit(['checkout', '-q', '-b', 'main'], dir)
    await writeFile(path.join(dir, 'a.txt'), 'one\n')
    await commitAll(realGit, dir, 'first')
    await realGit(['push', '-q', '-u', 'origin', 'main'], dir)
    await realGit(['clone', '-q', bare, other], root)
    return { dir, other }
  }
  afterEach(async () => {
    if (root) await rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
  })

  it('says up to date, pulls new commits, and reports what git refuses', async () => {
    const { dir, other } = await init()
    expect(await pullBranch(realGit, dir)).toEqual({ ok: true, detail: 'Up to date' })

    for (const n of ['2', '3']) {
      await writeFile(path.join(other, 'a.txt'), `${n}\n`)
      await commitAll(realGit, other, `theirs ${n}`)
    }
    await realGit(['push', '-q'], other)
    expect(await pullBranch(realGit, dir)).toEqual({ ok: true, detail: 'Pulled 2 commits' })
    expect((await realGit(['log', '-1', '--format=%s'], dir)).trim()).toBe('theirs 3')

    // A local change in the way: git's own error, nothing pulled.
    await writeFile(path.join(other, 'a.txt'), '4\n')
    await commitAll(realGit, other, 'theirs 4')
    await realGit(['push', '-q'], other)
    await writeFile(path.join(dir, 'a.txt'), 'mine, not committed\n')
    const r = await pullBranch(realGit, dir)
    expect(r.ok).toBe(false)
    expect(!r.ok && r.error).toMatch(/local changes|overwritten/)
    expect((await realGit(['log', '-1', '--format=%s'], dir)).trim()).toBe('theirs 3')
  })

  it('refuses without an upstream or on a detached HEAD', async () => {
    const { dir } = await init()
    await realGit(['checkout', '-q', '-b', 'solo'], dir)
    expect(await pullBranch(realGit, dir)).toEqual({
      ok: false,
      error: 'solo has no upstream branch to pull from. Push it first.'
    })
    await realGit(['checkout', '-q', '--detach'], dir)
    expect(await pullBranch(realGit, dir)).toMatchObject({ ok: false, error: /detached/ })
  })

  it('lists history with merges and refs, a page at a time, and shows a commit', async () => {
    const { dir } = await init()
    await realGit(['checkout', '-q', '-b', 'feat'], dir)
    await writeFile(path.join(dir, 'f.txt'), 'f\n')
    await commitAll(realGit, dir, 'feature')
    await realGit(['checkout', '-q', 'main'], dir)
    await writeFile(path.join(dir, 'm.txt'), 'm\n')
    await commitAll(realGit, dir, 'on main')
    await realGit(['merge', '-q', '--no-ff', '-m', 'Merge feat', 'feat'], dir)
    await realGit(['tag', 'v1'], dir)

    const log = await gitLog(realGit, dir, 0)
    expect(log.ok).toBe(true)
    if (!log.ok) return
    expect(log.more).toBe(false)
    expect(log.commits.map((c) => c.subject)).toEqual(['Merge feat', 'on main', 'feature', 'first'])
    expect(log.commits[0]!.parents).toHaveLength(2)
    expect(log.commits[0]!.refs).toEqual(expect.arrayContaining(['HEAD -> main', 'tag: v1']))
    expect((await gitLog(realGit, dir, 3)).ok && (await gitLog(realGit, dir, 3))).toMatchObject({
      commits: [{ subject: 'first' }]
    })

    const feature = log.commits.find((c) => c.subject === 'feature')!
    const shown = await gitShow(realGit, dir, feature.sha)
    expect(shown.ok && parsePatch(shown.patch).map((f) => f.path)).toEqual(['f.txt'])
    expect(await gitShow(realGit, dir, '--all')).toEqual({ ok: false, error: 'Not a commit id.' })
  })
})

describe('changed files', () => {
  it('reads statuses, renames and conflicts', () => {
    const of = (out: string) => parseNameStatus(out).map((c) => [c.status, c.from, c.path])
    expect(of('M\0a b\0R087\0old\0new\0D\0x\0')).toEqual([
      ['M', null, 'a b'],
      ['R', 'old', 'new'],
      ['D', null, 'x']
    ])
    expect(of('U\0c\0M\0c\0')).toEqual([['U', null, 'c']])
    expect(of('')).toEqual([])
  })

  it('names quoted files as they are on disk', () => {
    const files = parsePatch(
      [
        'diff --git "a/n \\303\\274\\".txt" "b/n \\303\\274\\".txt"',
        '--- "a/n \\303\\274\\".txt"',
        '+++ "b/n \\303\\274\\".txt"',
        '@@ -1 +1 @@',
        '-a',
        '+b',
        'diff --git "a/\\tq" b/r',
        'similarity index 100%',
        'rename from "\\tq"',
        'rename to r'
      ].join('\n')
    )
    expect(files.map((f) => [f.oldPath, f.path])).toEqual([
      [null, 'n ü".txt'],
      ['\tq', 'r']
    ])
  })

  it('numbers each line from its hunk', () => {
    const [f] = parsePatch(
      [
        'diff --git a/x b/x',
        '@@ -9,3 +9,3 @@ fn',
        ' keep',
        '-old',
        '+new',
        '+more',
        ' end',
        '@@ -40 +41,0 @@',
        '-last',
        '\\ No newline at end of file'
      ].join('\n')
    )
    expect(lineNumbers(f!.lines).map((l) => [l.old, l.new])).toEqual([
      [null, null],
      [9, 9],
      [10, null],
      [null, 10],
      [null, 11],
      [11, 12],
      [null, null],
      [40, null],
      [null, null]
    ])
  })
})

describe('same diff (#139)', () => {
  const ok = (patch: string, untracked: string[] = [], stamp = '1') => ({
    ok: true as const,
    patch,
    truncated: false,
    changes: untracked.map((path) => ({ path, from: null, status: '?', stamp }))
  })
  it('tells a changed patch or untracked list apart, and errors by message', () => {
    expect(sameDiff(ok('a'), ok('a', []))).toBe(true)
    expect(sameDiff(ok('a'), ok('a2'))).toBe(false)
    expect(sameDiff(ok('a', ['x']), ok('a', ['y']))).toBe(false)
    // Touched on disk: its stamp moves, so a discard is not refused for it.
    expect(sameDiff(ok('a', ['x']), ok('a', ['x'], '2'))).toBe(false)
    expect(sameDiff({ ok: false, error: 'e' }, { ok: false, error: 'e' })).toBe(true)
    expect(sameDiff({ ok: false, error: 'e' }, ok(''))).toBe(false)
  })
})

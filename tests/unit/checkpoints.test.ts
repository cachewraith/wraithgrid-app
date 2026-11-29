// The Electron app's checkpoints (#170, src/main/chat/checkpoints.ts) against real temp
// repositories, like the Rust crate's tests/checkpoints.rs: byte-for-byte restores of
// tracked, untracked, deleted and binary files; branch, index and stash untouched.
import { execFile } from 'node:child_process'
import { writeFileSync } from 'node:fs'
import { mkdir, mkdtemp, readFile, readdir, realpath, rm, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  CHECKPOINT_NS,
  Checkpoints,
  NOT_GIT,
  systemCheckpointGit
} from '../../src/main/chat/checkpoints'

const EMPTY_GITCONFIG = path.join(os.tmpdir(), `wg-empty-gitconfig-cp-${process.pid}`)
writeFileSync(EMPTY_GITCONFIG, '')
const ENV = {
  ...process.env,
  GIT_AUTHOR_NAME: 't',
  GIT_AUTHOR_EMAIL: 't@t',
  GIT_COMMITTER_NAME: 't',
  GIT_COMMITTER_EMAIL: 't@t',
  GIT_CONFIG_NOSYSTEM: '1',
  GIT_CONFIG_GLOBAL: EMPTY_GITCONFIG
}
const git = (args: string[], cwd: string): Promise<string> =>
  new Promise((resolve, reject) =>
    execFile('git', args, { cwd, env: ENV }, (err, out, stderr) =>
      err ? reject(new Error(String(stderr))) : resolve(String(out))
    )
  )

const binary = (seed: number): Buffer =>
  Buffer.concat([
    Buffer.from(Array.from({ length: 256 }, (_, i) => (i + seed) & 255)),
    Buffer.from('\r\n\0\r\n')
  ])

describe('Checkpoints (Electron)', { timeout: 30_000 }, () => {
  let dir: string
  let cp: Checkpoints
  const put = async (rel: string, data: string | Buffer): Promise<void> => {
    await mkdir(path.dirname(path.join(dir, rel)), { recursive: true })
    await writeFile(path.join(dir, rel), data)
  }
  const get = (rel: string): Promise<Buffer | null> =>
    readFile(path.join(dir, rel)).catch(() => null)
  const userState = async (): Promise<string[]> => [
    await git(['rev-parse', 'HEAD'], dir),
    await git(['symbolic-ref', 'HEAD'], dir),
    (await readFile(path.join(dir, '.git/index'))).toString('base64'),
    await git(['stash', 'list'], dir),
    await git(['for-each-ref', 'refs/heads', 'refs/tags', 'refs/stash'], dir)
  ]

  beforeEach(async () => {
    dir = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-cp-')))
    cp = new Checkpoints(systemCheckpointGit(ENV))
    await git(['init', '-q', '-b', 'main'], dir)
    await put('a.txt', 'alpha\n')
    await put('b.txt', 'bravo\n')
    await put('bin.dat', binary(0))
    await put('sub/deep.txt', 'deep\n')
    await put('staged.txt', 'one\n')
    await put('.gitignore', 'build.log\n')
    await git(['add', '-A'], dir)
    await git(['commit', '-q', '-m', 'init'], dir)
    await put('a.txt', 'stashed\n')
    await git(['stash', '-q'], dir)
    await put('staged.txt', 'two\n')
    await git(['add', 'staged.txt'], dir)
    await put('notes.txt', 'my notes\n')
    await put('build.log', 'ignored\n')
  })
  afterEach(async () => {
    await rm(dir, { recursive: true, force: true, maxRetries: 3 })
  })

  it('restores the files byte for byte and leaves branch, index and stash alone', async () => {
    const files = [
      'a.txt',
      'b.txt',
      'bin.dat',
      'sub/deep.txt',
      'staged.txt',
      'notes.txt',
      'build.log'
    ]
    const original = await Promise.all(files.map(get))
    const before = await userState()
    await cp.beforeTurn('p1', dir, 'u-1')
    expect(await userState()).toEqual(before)

    await put('a.txt', 'by agent\n')
    await rm(path.join(dir, 'b.txt'))
    await rm(path.join(dir, 'sub'), { recursive: true })
    await put('new.bin', binary(7))
    await put('bin.dat', binary(3))
    await put('notes.txt', 'agent notes\n')
    await cp.turnEnded('p1')
    // Outside the agent, after its turn.
    await put('mine.txt', 'mine\n')

    const plan = await cp.preview('p1', dir, 'u-1')
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect([...plan.files].sort((x, y) => x.path.localeCompare(y.path))).toEqual([
      { path: 'a.txt', change: 'modify' },
      { path: 'b.txt', change: 'add' },
      { path: 'bin.dat', change: 'modify' },
      { path: 'mine.txt', change: 'delete' },
      { path: 'new.bin', change: 'delete' },
      { path: 'notes.txt', change: 'modify' },
      { path: 'sub/deep.txt', change: 'add' }
    ])
    expect(plan.outside).toEqual(['mine.txt'])
    expect(plan.headMoved).toBe(false)

    const done = await cp.rewind('p1', dir, 'u-1')
    expect(done).toMatchObject({ ok: true })
    for (const [i, f] of files.entries()) expect(await get(f), f).toEqual(original[i])
    expect(await get('new.bin')).toBeNull()
    expect(await userState()).toEqual(before)
    expect((await readdir(path.join(dir, '.git'))).filter((n) => n.includes('wraithgrid'))).toEqual(
      []
    )
    const again = await cp.preview('p1', dir, 'u-1')
    expect(again.ok && again.files).toEqual([])
  })

  it('deletes a chat’s checkpoints and never touches a folder that is not a repo', async () => {
    await cp.beforeTurn('p1', dir, 'u-1')
    await cp.beforeTurn('p2', dir, 'u-1')
    cp.forget('p1', dir)
    await cp.preview('p2', dir, 'u-1')
    const refs = await git(['for-each-ref', '--format=%(refname)', 'refs/wraithgrid'], dir)
    expect(refs.trim()).toBe(`${CHECKPOINT_NS}/p2/u-1`)

    const plain = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-cp-plain-')))
    try {
      await cp.beforeTurn('p1', plain, 'u-1')
      expect(await cp.preview('p1', plain, 'u-1')).toEqual({
        ok: false,
        reason: 'notGit',
        error: NOT_GIT
      })
      expect(await cp.rewind('p1', plain, 'u-1')).toEqual({ ok: false, error: NOT_GIT })
      expect(await readdir(plain)).toEqual([])
    } finally {
      await rm(plain, { recursive: true, force: true })
    }
  })

  it('says when there is no checkpoint for a message', async () => {
    const r = await cp.preview('p1', dir, 'u-5')
    expect(r).toMatchObject({ ok: false, reason: 'missing' })
    expect(await cp.preview('p1', dir, '../../x')).toMatchObject({ ok: false, reason: 'missing' })
  })
})

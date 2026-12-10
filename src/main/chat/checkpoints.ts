// Rewinding a chat turn (#170) in the Electron app: the same git checkpoints as the Tauri
// app's `app-rs/crates/git/src/checkpoint.rs` (see there for the design; keep the two alike).
// The working tree is saved before each message and at each turn's end as commits under
// refs/wraithgrid/checkpoints/<pane>/<turn>, built in a temporary index, so the user's branch,
// index and stash list are never touched. Jobs run one at a time, in the order asked.
import { execFile } from 'node:child_process'
import { copyFile, lstat, rm, rmdir, stat, utimes } from 'node:fs/promises'
import path from 'node:path'
import type { RewindChange, RewindFile, RewindPreview, RewindResult } from '@shared/chat'
import type { GitSourceDiffResult } from '@shared/ipc-contract'
import { diffHow, readPatch } from '../git-review'

export const CHECKPOINT_NS = 'refs/wraithgrid/checkpoints'
export const UNDO_NS = 'refs/wraithgrid/undo'
export const CHECKPOINTS_KEPT = 50
const FILE_MAX = 50 * 1024 * 1024
const UNTRACKED_MAX = 20_000
const PATHS_PER_CALL = 100
const END = '.end'
const KEY = /^[A-Za-z0-9_-]{1,64}$/

export const NOT_GIT =
  'This folder isn’t a git repository, so its files can’t be rewound. The conversation can.'
const NO_TURN = 'No turn of this chat has a checkpoint yet: send a message first.'
const MISSING =
  'There is no checkpoint for this message: it was sent before checkpoints, or too long ago.'

/** git with extra environment; rejects with git's own error line. */
export type CheckpointGit = (
  args: string[],
  cwd: string,
  env?: Record<string, string>
) => Promise<string>

export const systemCheckpointGit =
  (base: NodeJS.ProcessEnv = process.env): CheckpointGit =>
  (args, cwd, env) =>
    new Promise((resolve, reject) => {
      execFile(
        'git',
        args,
        {
          cwd,
          timeout: 60_000,
          maxBuffer: 8 * 1024 * 1024,
          windowsHide: true,
          env: {
            ...base,
            GIT_OPTIONAL_LOCKS: '0',
            GIT_TERMINAL_PROMPT: '0',
            LC_ALL: 'C',
            ...env
          }
        },
        (err, stdout, stderr) => {
          if (!err) return resolve(String(stdout))
          const lines = String(stderr || err.message)
            .split('\n')
            .map((l) => l.trim())
            .filter(Boolean)
          const line = lines.find((l) => /^(fatal|error): /.test(l)) ?? lines[0] ?? 'git failed'
          reject(
            Object.assign(new Error(line.replace(/^(fatal|error): /, '')), {
              overflow: (err as { code?: unknown }).code === 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER'
            })
          )
        }
      )
    })

interface Repo {
  top: string
  index: string
}

const msg = (e: unknown): string => (e instanceof Error ? e.message : String(e))

let tmpN = 0

export class Checkpoints {
  private chain: Promise<unknown> = Promise.resolve()
  private readonly marks = new Map<string, { cwd: string; turn: string | null }>()

  constructor(private readonly git: CheckpointGit = systemCheckpointGit()) {}

  /** Runs `f` after every job asked for before it. */
  private queue<T>(f: () => Promise<T>): Promise<T> {
    const next = this.chain.then(f, f)
    this.chain = next.catch(() => {})
    return next
  }

  remember(paneId: string, cwd: string): void {
    if (this.marks.get(paneId)?.cwd !== cwd) this.marks.set(paneId, { cwd, turn: null })
  }

  /** Saves the checkpoint before message `turn`; resolves once it is on disk. */
  beforeTurn(paneId: string, cwd: string, turn: string): Promise<void> {
    return this.queue(async () => {
      let ok = false
      try {
        ok = (await this.snapshot(cwd, paneId, turn)) === 'saved'
      } catch (e) {
        console.error(`[wraithgrid] no checkpoint for ${paneId}/${turn}: ${msg(e)}`)
      }
      this.marks.set(paneId, { cwd, turn: ok ? turn : null })
    })
  }

  /** A turn ended: the tree is saved as its end (callers need not wait). */
  turnEnded(paneId: string): Promise<void> {
    return this.queue(async () => {
      const m = this.marks.get(paneId)
      if (m?.turn) await this.markEnd(m.cwd, paneId, m.turn).catch(() => {})
    })
  }

  preview(paneId: string, cwd: string, turn: string): Promise<RewindPreview> {
    return this.queue(() => this.plan(cwd, paneId, turn))
  }

  rewind(paneId: string, cwd: string, turn: string): Promise<RewindResult> {
    return this.queue(async () => {
      const r = await this.restore(cwd, paneId, turn)
      const latest = this.marks.get(paneId)?.turn
      if (r.ok && latest) await this.markEnd(cwd, paneId, latest).catch(() => {})
      return r
    })
  }

  /**
   * The pane's latest turn as a patch (Changes → Last turn): its checkpoint against its end,
   * or against the work tree now while it runs. Read-only (a temporary index, refs listed).
   */
  turnDiff(paneId: string, cwd: string, ignoreWhitespace: boolean): Promise<GitSourceDiffResult> {
    return this.queue(async () => {
      try {
        if (!KEY.test(paneId)) return { ok: false, error: NO_TURN }
        const repo = await this.open(cwd)
        if (!repo) return { ok: false, error: 'This folder isn’t a git repository.' }
        const last = (await this.list(repo.top, paneId)).at(-1)
        if (!last) return { ok: false, error: NO_TURN }
        const to = last.end ?? (await this.workTree(repo))
        const { patch, truncated } = await readPatch(
          (args, at) => this.git(args, at),
          ['diff', ...diffHow(ignoreWhitespace), last.commit, to, '--'],
          repo.top
        )
        return { ok: true, patch, truncated, base: last.turn, live: !last.end, at: last.time }
      } catch (e) {
        return { ok: false, error: msg(e) }
      }
    })
  }

  forget(paneId: string, cwd: string | null): void {
    const known = cwd ?? this.marks.get(paneId)?.cwd ?? null
    this.marks.delete(paneId)
    if (known) void this.queue(() => this.deleteAll(known, paneId).catch(() => 0))
  }

  // ---- git ---------------------------------------------------------------------------

  private async open(cwd: string): Promise<Repo | null> {
    try {
      if ((await this.git(['rev-parse', '--is-inside-work-tree'], cwd)).trim() !== 'true')
        return null
    } catch (e) {
      if (/not a git repository/.test(msg(e))) return null
      throw e
    }
    const [top, index] = (
      await this.git(['rev-parse', '--show-toplevel', '--git-path', 'index'], cwd)
    )
      .split('\n')
      .map((l) => l.trim())
    if (!top || !index) throw new Error('git did not say where the repository is')
    return { top: path.normalize(top), index: path.resolve(cwd, index) }
  }

  private async withTempIndex<T>(
    repo: Repo,
    seed: boolean,
    f: (env: Record<string, string>) => Promise<T>
  ): Promise<T> {
    const file = `${repo.index}.wraithgrid-${process.pid}-${tmpN++}-${Date.now()}`
    try {
      // The copy keeps the stat cache (only changed files are hashed) and the index's time:
      // git re-reads files changed in the same second the index was written ("racily
      // clean"); a newer copy would hide those edits.
      const st = seed ? await stat(repo.index).catch(() => null) : null
      if (st?.isFile()) {
        await copyFile(repo.index, file)
        await utimes(file, st.atime, st.mtime)
      }
      return await f({ GIT_INDEX_FILE: file })
    } finally {
      await rm(file, { force: true }).catch(() => {})
      await rm(`${file}.lock`, { force: true }).catch(() => {})
    }
  }

  private async workTree(repo: Repo): Promise<string> {
    return this.withTempIndex(repo, true, async (env) => {
      let out: string
      try {
        out = await this.git(['ls-files', '-z', '--others', '--exclude-standard'], repo.top, env)
      } catch (e) {
        if ((e as { overflow?: boolean }).overflow)
          throw new Error('Too many untracked files for a checkpoint: add them to .gitignore', {
            cause: e
          })
        throw e
      }
      const untracked = out.split('\0').filter(Boolean)
      if (untracked.length > UNTRACKED_MAX)
        throw new Error(`Too many untracked files for a checkpoint (${untracked.length})`)
      const big: string[] = []
      for (const p of untracked) {
        const s = await lstat(path.join(repo.top, p)).catch(() => null)
        if (s?.isFile() && s.size > FILE_MAX) big.push(p)
      }
      await this.git(
        ['add', '-A', '--', '.', ...big.map((p) => `:(exclude,literal)${p}`)],
        repo.top,
        env
      )
      return (await this.git(['write-tree'], repo.top, env)).trim()
    })
  }

  private async resolve(top: string, rev: string): Promise<string | null> {
    try {
      return (await this.git(['rev-parse', '-q', '--verify', rev], top)).trim() || null
    } catch {
      return null
    }
  }

  private async commitTree(top: string, tree: string, message: string): Promise<string> {
    const parent = await this.resolve(top, 'HEAD^{commit}')
    const id = {
      GIT_AUTHOR_NAME: 'Wraithgrid',
      GIT_AUTHOR_EMAIL: 'checkpoint@wraithgrid.invalid',
      GIT_COMMITTER_NAME: 'Wraithgrid',
      GIT_COMMITTER_EMAIL: 'checkpoint@wraithgrid.invalid'
    }
    const args = ['-c', 'commit.gpgSign=false', 'commit-tree', tree, '-m', message]
    if (parent) args.push('-p', parent)
    return (await this.git(args, top, id)).trim()
  }

  private async setRef(top: string, name: string, commit: string): Promise<void> {
    await this.git(
      [
        '-c',
        'core.logAllRefUpdates=false',
        'update-ref',
        '-m',
        'wraithgrid checkpoint',
        name,
        commit
      ],
      top
    )
  }

  private async deleteRef(top: string, name: string): Promise<void> {
    await this.git(['update-ref', '-d', name], top).catch(() => {})
  }

  private async save(repo: Repo, name: string, message: string): Promise<void> {
    const tree = await this.workTree(repo)
    await this.setRef(repo.top, name, await this.commitTree(repo.top, tree, message))
  }

  async snapshot(cwd: string, pane: string, turn: string): Promise<'saved' | 'notGit'> {
    if (!KEY.test(pane) || !KEY.test(turn)) throw new Error('Not a checkpoint name.')
    const repo = await this.open(cwd)
    if (!repo) return 'notGit'
    const name = `${CHECKPOINT_NS}/${pane}/${turn}`
    await this.deleteRef(repo.top, name + END)
    try {
      await this.save(repo, name, `Wraithgrid checkpoint\n\npane: ${pane}\nturn: ${turn}\n`)
    } catch (e) {
      await this.deleteRef(repo.top, name)
      throw e
    }
    await this.prune(repo.top, pane, CHECKPOINTS_KEPT).catch(() => {})
    return 'saved'
  }

  async markEnd(cwd: string, pane: string, turn: string): Promise<void> {
    if (!KEY.test(pane) || !KEY.test(turn)) return
    const repo = await this.open(cwd)
    const name = `${CHECKPOINT_NS}/${pane}/${turn}`
    if (!repo || !(await this.resolve(repo.top, name))) return
    await this.save(repo, name + END, `Wraithgrid turn end\n\npane: ${pane}\nturn: ${turn}\n`)
  }

  private async list(
    top: string,
    pane: string
  ): Promise<{ turn: string; commit: string; time: number; end: string | null }[]> {
    const out = await this.git(
      [
        'for-each-ref',
        '--format=%(refname)%00%(objectname)%00%(creatordate:unix)',
        `${CHECKPOINT_NS}/${pane}`
      ],
      top
    )
    const prefix = `${CHECKPOINT_NS}/${pane}/`
    const ends = new Map<string, string>()
    const starts: { turn: string; commit: string; time: number; end: string | null }[] = []
    for (const line of out.split('\n')) {
      const [name, commit, time] = line.split('\0')
      if (!name?.startsWith(prefix) || !commit) continue
      const key = name.slice(prefix.length)
      if (key.endsWith(END)) ends.set(key.slice(0, -END.length), commit)
      else if (KEY.test(key)) starts.push({ turn: key, commit, time: Number(time) || 0, end: null })
    }
    const num = (t: string): number => Number(/-(\d+)$/.exec(t)?.[1] ?? NaN)
    starts.sort(
      (a, b) =>
        a.time - b.time ||
        (Number.isNaN(num(a.turn) - num(b.turn))
          ? a.turn.localeCompare(b.turn)
          : num(a.turn) - num(b.turn))
    )
    for (const s of starts) s.end = ends.get(s.turn) ?? null
    return starts
  }

  private async prune(top: string, pane: string, keep: number): Promise<void> {
    const all = await this.list(top, pane)
    for (const e of all.slice(0, Math.max(0, all.length - keep))) {
      await this.deleteRef(top, `${CHECKPOINT_NS}/${pane}/${e.turn}${END}`)
      await this.deleteRef(top, `${CHECKPOINT_NS}/${pane}/${e.turn}`)
    }
  }

  async deleteAll(cwd: string, pane: string): Promise<number> {
    if (!KEY.test(pane)) return 0
    const repo = await this.open(cwd)
    if (!repo) return 0
    const names = (
      await this.git(
        ['for-each-ref', '--format=%(refname)', `${CHECKPOINT_NS}/${pane}`, `${UNDO_NS}/${pane}`],
        repo.top
      )
    )
      .split('\n')
      .map((l) => l.trim())
      .filter(Boolean)
    for (const n of names) await this.deleteRef(repo.top, n)
    return names.length
  }

  private async diffTrees(top: string, from: string, to: string): Promise<[string, string][]> {
    const parts = (
      await this.git(['diff-tree', '-r', '-z', '--no-renames', '--no-ext-diff', from, to], top)
    ).split('\0')
    const out: [string, string][] = []
    for (let i = 0; i + 1 < parts.length; i += 2) {
      const f = parts[i]!.replace(/^\n/, '').replace(/^:/, '').split(' ')
      if (f.length < 5) continue
      if (f[0] === '160000' || f[1] === '160000') continue
      out.push([f[4]![0]!, parts[i + 1]!])
    }
    return out
  }

  private async treeOf(top: string, commit: string): Promise<string> {
    const t = await this.resolve(top, `${commit}^{tree}`)
    if (!t) throw new Error('Checkpoint is damaged')
    return t
  }

  private async find(
    cwd: string,
    pane: string,
    turn: string
  ): Promise<
    | { error: 'notGit' | 'missing' }
    | { repo: Repo; entries: Awaited<ReturnType<Checkpoints['list']>>; at: number }
  > {
    if (!KEY.test(pane) || !KEY.test(turn)) return { error: 'missing' }
    const repo = await this.open(cwd)
    if (!repo) return { error: 'notGit' }
    const entries = await this.list(repo.top, pane)
    const at = entries.findIndex((e) => e.turn === turn)
    if (at < 0) return { error: 'missing' }
    return { repo, entries, at }
  }

  private files(changes: [string, string][]): RewindFile[] {
    const kind = (s: string): RewindChange => (s === 'A' ? 'add' : s === 'D' ? 'delete' : 'modify')
    return changes.map(([s, p]) => ({ path: p, change: kind(s) }))
  }

  async plan(cwd: string, pane: string, turn: string): Promise<RewindPreview> {
    try {
      const t = await this.find(cwd, pane, turn)
      if ('error' in t)
        return { ok: false, reason: t.error, error: t.error === 'notGit' ? NOT_GIT : MISSING }
      const { repo, entries, at } = t
      const now = await this.workTree(repo)
      const target = await this.treeOf(repo.top, entries[at]!.commit)
      const files = this.files(await this.diffTrees(repo.top, now, target))
      const outside = new Set<string>()
      const later = entries.slice(at)
      for (const [i, e] of later.entries()) {
        if (!e.end) continue
        const next = later[i + 1] ? await this.treeOf(repo.top, later[i + 1]!.commit) : now
        const end = await this.treeOf(repo.top, e.end)
        for (const [, p] of await this.diffTrees(repo.top, end, next)) outside.add(p)
      }
      const parent = await this.resolve(repo.top, `${entries[at]!.commit}^1`)
      return {
        ok: true,
        files,
        outside: files.filter((f) => outside.has(f.path)).map((f) => f.path),
        headMoved: parent !== (await this.resolve(repo.top, 'HEAD^{commit}')),
        at: entries[at]!.time
      }
    } catch (e) {
      return { ok: false, reason: 'error', error: msg(e) }
    }
  }

  private inside(top: string, rel: string): string | null {
    const parts = rel.split('/')
    if (!rel || path.isAbsolute(rel) || parts.some((p) => !p || p === '.' || p === '..'))
      return null
    return path.join(top, ...parts)
  }

  async restore(cwd: string, pane: string, turn: string): Promise<RewindResult> {
    try {
      const t = await this.find(cwd, pane, turn)
      if ('error' in t) return { ok: false, error: t.error === 'notGit' ? NOT_GIT : MISSING }
      const { repo, entries, at } = t
      const now = await this.workTree(repo)
      const undo = await this.commitTree(
        repo.top,
        now,
        `Wraithgrid: before rewinding to ${turn}\n\npane: ${pane}\n`
      )
      await this.setRef(repo.top, `${UNDO_NS}/${pane}`, undo)
      const target = await this.treeOf(repo.top, entries[at]!.commit)
      const changes = await this.diffTrees(repo.top, now, target)
      for (const [s, p] of changes) {
        if (s !== 'D' && s !== 'T') continue
        const file = this.inside(repo.top, p)
        if (!file) throw new Error(`Refused a path outside the repository: ${p}`)
        const st = await lstat(file).catch(() => null)
        if (!st || st.isDirectory()) continue
        await rm(file)
        for (let d = path.dirname(file); d !== repo.top && d.startsWith(repo.top);) {
          if (
            !(await rmdir(d).then(
              () => true,
              () => false
            ))
          )
            break
          d = path.dirname(d)
        }
      }
      const writes = changes.filter(([s]) => s !== 'D').map(([, p]) => p)
      for (const p of writes)
        if (!this.inside(repo.top, p))
          throw new Error(`Refused a path outside the repository: ${p}`)
      if (writes.length)
        await this.withTempIndex(repo, false, async (env) => {
          await this.git(['read-tree', target], repo.top, env)
          for (let i = 0; i < writes.length; i += PATHS_PER_CALL)
            await this.git(
              ['checkout-index', '-f', '--', ...writes.slice(i, i + PATHS_PER_CALL)],
              repo.top,
              env
            )
        })
      return { ok: true, files: this.files(changes) }
    } catch (e) {
      return { ok: false, error: msg(e) }
    }
  }
}

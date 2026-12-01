// What a new chat's first screen says about the pane's folder (#176): its changes and last
// commits, or the repositories directly inside it. Read only; port of app-rs/crates/git/src/
// folder.rs. Anything that fails or takes too long is left out, the screen never waits.
import { readdir, stat } from 'node:fs/promises'
import path from 'node:path'
import type { FolderFacts, FolderFile, FolderRepo } from '@shared/ipc-contract'
import { parseNameStatus, parseNumstat, parseStatus, type GitRunner } from './git'

export const FOLDER_REPOS_MAX = 50
const FILES_MAX = 50
const COMMITS = 3
const AT_ONCE = 4
const REPO_MS = 4000

export const NO_FOLDER: FolderFacts = {
  kind: 'none',
  path: '',
  branch: null,
  changed: 0,
  added: 0,
  removed: 0,
  files: [],
  commits: [],
  repos: []
}

/** A repository the user hasn't opened: nothing its own config names is run. */
const QUIET = ['-c', 'core.fsmonitor=false']
const NUMSTAT = ['diff', '--no-ext-diff', '--no-textconv', '--no-renames', '--numstat', '-z']
const STATUS = ['status', '--porcelain=1', '--branch', '--untracked-files=normal']

const soon = <T>(p: Promise<T>): Promise<T> =>
  new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('timed out')), REPO_MS)
    p.then(resolve, reject).finally(() => clearTimeout(t))
  })

const count = (n: number): number => Math.max(0, n)

function lastCommits(out: string): FolderFacts['commits'] {
  return out
    .split('\x1e')
    .map((r) => r.replace(/^\n/, '').split('\x1f'))
    .flatMap(([sha, time, subject]) =>
      sha && /^[0-9a-f]{4,40}$/.test(sha)
        ? [{ sha, time: Number(time) * 1000 || 0, subject: (subject ?? '').slice(0, 300) }]
        : []
    )
}
const commitArgs = (n: number): string[] => [
  'log',
  `--max-count=${n}`,
  '--format=%h%x1f%ct%x1f%s%x1e',
  '--no-color',
  'HEAD'
]

async function repoFacts(run: GitRunner, cwd: string): Promise<FolderFacts | null> {
  let status: ReturnType<typeof parseStatus>
  let prefix: string
  try {
    prefix = (await run(['rev-parse', '--show-prefix'], cwd)).replace(/\r?\n$/, '')
    status = parseStatus(await run(STATUS, cwd))
  } catch {
    return null
  }
  const or = (args: string[]): Promise<string> => run(args, cwd).catch(() => '')
  const [names, numbers, others, log] = await Promise.all([
    or(['diff', '--no-ext-diff', '--no-renames', '--name-status', '-z', 'HEAD']),
    or([...NUMSTAT, 'HEAD']),
    or(['ls-files', '--others', '--exclude-standard', '--full-name', '-z', '--', ':/']),
    or(commitArgs(COMMITS))
  ])
  const lines = new Map(parseNumstat(numbers.replaceAll('\0', '\n')).map((f) => [f.path, f]))
  const all: FolderFile[] = [
    ...parseNameStatus(names).map((f) => ({
      path: f.path,
      status: f.status,
      added: lines.get(f.path)?.added ?? -1,
      removed: lines.get(f.path)?.removed ?? -1
    })),
    ...others
      .split('\0')
      .filter(Boolean)
      .map((p) => ({ path: p, status: '?', added: -1, removed: -1 }))
  ]
  return {
    ...NO_FOLDER,
    kind: 'repo',
    path: cwd,
    branch: status.branch,
    changed: status.changed,
    added: all.reduce((n, f) => n + count(f.added), 0),
    removed: all.reduce((n, f) => n + count(f.removed), 0),
    // Paths as the `@` menu writes them, from the pane's folder; what is outside it is counted.
    files: all
      .filter((f) => f.path.startsWith(prefix))
      .slice(0, FILES_MAX)
      .map((f) => ({ ...f, path: f.path.slice(prefix.length) })),
    commits: lastCommits(log)
  }
}

async function nestedRepo(run: GitRunner, dir: string): Promise<FolderRepo | null> {
  try {
    const status = parseStatus(await soon(run([...QUIET, ...STATUS], dir)))
    const or = (args: string[]): Promise<string> =>
      soon(run([...QUIET, ...args], dir)).catch(() => '')
    const [numbers, log] = await Promise.all([
      status.changed ? or([...NUMSTAT, 'HEAD']) : '',
      or(commitArgs(1))
    ])
    const stats = parseNumstat(numbers.replaceAll('\0', '\n'))
    const last = lastCommits(log)[0]
    return {
      name: path.basename(dir),
      branch: status.branch,
      changed: status.changed,
      added: stats.reduce((n, f) => n + count(f.added), 0),
      removed: stats.reduce((n, f) => n + count(f.removed), 0),
      subject: last?.subject ?? '',
      time: last?.time ?? 0
    }
  } catch {
    return null
  }
}

/** Changed ones first, then the newest commit. */
export const byNeed = (a: FolderRepo, b: FolderRepo): number =>
  Number(b.changed > 0) - Number(a.changed > 0) || b.time - a.time || (a.name < b.name ? -1 : 1)

export async function folderFacts(run: GitRunner, cwd: string): Promise<FolderFacts> {
  const repo = await repoFacts(run, cwd)
  if (repo) return repo
  let names: string[]
  try {
    names = (await readdir(cwd)).sort()
  } catch {
    return { ...NO_FOLDER, path: cwd }
  }
  if (!names.some((n) => n !== '.DS_Store')) return { ...NO_FOLDER, kind: 'empty', path: cwd }
  const dirs: string[] = []
  for (const name of names) {
    if (dirs.length >= FOLDER_REPOS_MAX) break
    const git = await stat(path.join(cwd, name, '.git')).catch(() => null)
    if (git) dirs.push(path.join(cwd, name))
  }
  const repos: FolderRepo[] = []
  const queue = [...dirs]
  await Promise.all(
    Array.from({ length: AT_ONCE }, async () => {
      for (let dir = queue.shift(); dir; dir = queue.shift()) {
        const r = await nestedRepo(run, dir)
        if (r) repos.push(r)
      }
    })
  )
  return { ...NO_FOLDER, kind: 'folder', path: cwd, repos: repos.sort(byNeed) }
}

// Git facts for a pane's folder (branch, changed files, diff, branches) and the few writes the
// user asks for: a worktree for a new pane (and removing it), switching branch, commit, push,
// pull, a pull-request link or a pull request made through gh; and the commit history (a page
// at a time) with each commit's diff.
// git runs through an injected runner (execFile, never a shell), so parsing and argument
// building stay unit-testable.
import { existsSync } from 'node:fs'
import path from 'node:path'
import { lstat, readFile, realpath, stat, unlink, writeFile } from 'node:fs/promises'
import { repoDirName, validBranch, validCloneUrl } from '@shared/git-url'
import type {
  DiffStat,
  GitActionResult,
  GitHeadResult,
  GitRaceCompareResult,
  GitBranches,
  GitChange,
  GitCloneResult,
  GitCommit,
  GitCreatePrArgs,
  GitCreatePrResult,
  GitDiffResult,
  GitLogResult,
  GitPrDraftResult,
  GitShowResult,
  GitStatus,
  GitWorktreeCheck,
  GitWorktreeResult,
  PrDraft
} from '@shared/ipc-contract'
import { PR_BODY_MAX, PR_TITLE_MAX } from '@shared/ipc-contract'

/**
 * `slow`: a commit (hooks) or push (network) may take minutes, not the polling timeout. `env`
 * is added to git's (a race's throwaway GIT_INDEX_FILE, #168).
 */
export type GitRunner = (
  args: string[],
  cwd: string,
  opts?: { slow?: boolean; env?: Record<string, string> }
) => Promise<string>

export const COMMIT_MESSAGE_MAX = 5000

/** A commit or tree id as git prints it. */
export const COMMIT_ID = /^[0-9a-f]{7,64}$/

/** A diff bigger than this is cut, so one huge generated file can't stall the renderer. */
export const DIFF_MAX_BYTES = 1_000_000

/** Branch names we create: git's own rules are checked too, this keeps them simple and safe. */
export const BRANCH_PATTERN =
  /^(?!-)(?!.*\.\.)(?!.*\/\/)(?!.*\.lock$)[A-Za-z0-9._/-]{1,100}(?<![./])$/

/** Parses `git status --porcelain=1 --branch` output. */
export function parseStatus(out: string): Omit<GitStatus, 'repo'> {
  const lines = out.split('\n').filter(Boolean)
  let branch: string | null = null
  let ahead = 0
  let behind = 0
  const head = lines[0]?.startsWith('## ') ? lines.shift()!.slice(3) : ''
  if (head) {
    if (head.startsWith('No commits yet on ')) branch = head.slice('No commits yet on '.length)
    else if (head.startsWith('HEAD (no branch)')) branch = null
    else branch = head.split('...')[0]!.split(' ')[0]!
    ahead = Number(/ahead (\d+)/.exec(head)?.[1] ?? 0)
    behind = Number(/behind (\d+)/.exec(head)?.[1] ?? 0)
  }
  return { branch, ahead, behind, changed: lines.length }
}

/** The output git gave before it outran the runner's buffer, or null for any other failure. */
export function overflowed(err: unknown): string | null {
  const e = err as { code?: unknown; message?: unknown; stdout?: unknown }
  const over =
    e?.code === 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER' || /maxBuffer/.test(String(e?.message))
  return over && typeof e.stdout === 'string' ? e.stdout : null
}

export async function gitStatus(run: GitRunner, cwd: string): Promise<GitStatus> {
  try {
    const out = await run(['status', '--porcelain=1', '--branch', '--untracked-files=normal'], cwd)
    return { repo: true, ...parseStatus(out) }
  } catch (err) {
    // Too many changed files to list is still a repo: count what was listed (#140).
    const part = overflowed(err)
    if (part !== null)
      return { repo: true, ...parseStatus(part.slice(0, part.lastIndexOf('\n') + 1)) }
    return { repo: false, branch: null, ahead: 0, behind: 0, changed: 0 }
  }
}

/** Untracked files listed at most; past it the panel says so by showing only these. */
const UNTRACKED_MAX = 500

/** Parses `git diff --name-status -z`: the status, then a path (a rename: old, then new). */
export function parseNameStatus(out: string): Omit<GitChange, 'stamp'>[] {
  const files: Omit<GitChange, 'stamp'>[] = []
  const parts = out.split('\0')
  for (let i = 0; i + 1 < parts.length; i += 2) {
    const status = parts[i]!.charAt(0)
    const renamed = status === 'R' || status === 'C'
    const path = renamed ? parts[i + 2] : parts[i + 1]
    if (!path) break
    files.push({ path, from: renamed ? parts[i + 1]! : null, status })
    if (renamed) i++
  }
  // An unmerged file is listed as conflicted, then again as modified: the conflict stands.
  const conflicted = new Set(files.filter((f) => f.status === 'U').map((f) => f.path))
  return files.filter((f) => f.status === 'U' || !conflicted.has(f.path))
}

/** What a file on disk looks like now; a discard goes ahead only if it still does. */
async function fileStamp(file: string): Promise<string> {
  try {
    const s = await lstat(file, { bigint: true })
    return s.isDirectory() ? 'dir' : `${s.size}-${s.mtimeNs}-${s.ctimeNs}`
  } catch {
    return 'gone'
  }
}

/** Every changed file of the repo (whole repo, wherever the pane's folder is in it). */
async function listChanges(
  run: GitRunner,
  cwd: string
): Promise<{ root: string; unborn: boolean; changes: GitChange[] }> {
  const root = (await run(['rev-parse', '--show-toplevel'], cwd)).replace(/\r?\n$/, '')
  const names = ['--name-status', '-z', '-M']
  let out: string
  let unborn = false
  try {
    out = await run(['diff', 'HEAD', ...names], cwd)
  } catch (err) {
    const head = ['rev-parse', '--verify', '-q', 'HEAD']
    const born = await run(head, cwd).then(
      () => true,
      () => false
    )
    if (born) throw err
    // No commits yet: there is no HEAD to compare against.
    out = await run(['diff', ...names], cwd)
    unborn = true
  }
  const others = await run(
    ['ls-files', '--others', '--exclude-standard', '--full-name', '-z', '--', ':/'],
    cwd
  )
  const files = [
    ...parseNameStatus(out),
    ...others
      .split('\0')
      .filter(Boolean)
      .slice(0, UNTRACKED_MAX)
      .map((p) => ({ path: p, from: null, status: '?' }))
  ]
  const changes = await Promise.all(
    files.map(async (f) => ({ ...f, stamp: await fileStamp(path.join(root, f.path)) }))
  )
  return { root, unborn, changes }
}

export async function gitDiff(
  run: GitRunner,
  cwd: string,
  ignoreWhitespace = false
): Promise<GitDiffResult> {
  // Listed before the diff is read: a file edited in between has an old stamp, and a discard
  // of it is refused rather than losing what was not shown.
  let changes: GitChange[] = []
  try {
    changes = (await listChanges(run, cwd)).changes
  } catch {
    // Without the list there is no choosing files; the diff still stands.
  }
  // The prefixes and renames as the panel reads them, whatever the user's git config says.
  const how = ['--no-color', '--no-ext-diff', '-M', '--src-prefix=a/', '--dst-prefix=b/']
  if (ignoreWhitespace) how.push('-w')
  let patch: string
  let over = false
  try {
    patch = await run(['diff', 'HEAD', ...how], cwd)
  } catch (err) {
    const part = overflowed(err)
    if (part !== null) {
      // Bigger than the buffer: what came first, marked cut (#140), not the unstaged-only diff.
      patch = part
      over = true
    } else {
      // No commits yet: there is no HEAD to compare against.
      try {
        patch = await run(['diff', ...how], cwd)
      } catch (err2) {
        const part2 = overflowed(err2)
        if (part2 === null) return { ok: false, error: firstLine(err2) }
        patch = part2
        over = true
      }
    }
  }
  const truncated = over || patch.length > DIFF_MAX_BYTES
  return {
    ok: true,
    patch: truncated ? patch.slice(0, DIFF_MAX_BYTES) : patch,
    truncated,
    changes
  }
}

/** `~/.wraithgrid/worktrees/<repo>/<branch>`, outside the repo so it never shows as untracked. */
export function worktreeDir(worktreesRoot: string, repoRoot: string, branch: string): string {
  return path.join(worktreesRoot, path.basename(repoRoot), branch.replace(/\//g, '-'))
}

/** Where git keeps a linked worktree's own files: what its `.git` file names. */
async function worktreeGitDir(dir: string): Promise<string | null> {
  try {
    const link = path.join(dir, '.git')
    if (!(await lstat(link)).isFile()) return null
    const m = /^gitdir:\s*(.+)$/m.exec(await readFile(link, 'utf8'))
    return m ? path.resolve(dir, m[1]!.trim()) : null
  } catch {
    return null
  }
}

/**
 * The file in a worktree's git dir that says Wraithgrid made it. It goes with the worktree, so
 * one made in a folder of the user's choice is still known when that choice changes, and the
 * user's own worktrees beside it are never taken for ours.
 */
const OWN_MARK = 'wraithgrid'

async function markOwnWorktree(dir: string): Promise<void> {
  const gitDir = await worktreeGitDir(dir)
  if (gitDir) await writeFile(path.join(gitDir, OWN_MARK), 'made by Wraithgrid\n').catch(() => {})
}

/** Wraithgrid made this worktree (its top folder). */
export async function isOwnWorktree(dir: string): Promise<boolean> {
  const gitDir = await worktreeGitDir(dir)
  return gitDir !== null && existsSync(path.join(gitDir, OWN_MARK))
}

const realOr = (p: string): Promise<string> => realpath(p).catch(() => p)

/** What a new worktree checks out: a new branch, or one the repo has (local or remote, #162). */
export type WorktreeFrom = 'new' | 'local' | 'remote'

/**
 * The repo's main checkout, so a worktree made from a worktree pane goes with the repo's others
 * (#162); a checkout whose git dir is elsewhere (a submodule) uses its own top folder.
 */
async function mainCheckout(run: GitRunner, cwd: string): Promise<string> {
  const top = (await run(['rev-parse', '--show-toplevel'], cwd)).trim()
  try {
    const common = (
      await run(['rev-parse', '--path-format=absolute', '--git-common-dir'], cwd)
    ).trim()
    if (path.basename(common) === '.git') return path.dirname(path.resolve(common))
  } catch {
    // An old git without --path-format: the top folder.
  }
  return top
}

/** git refusing a branch that another folder has checked out, said plainly (#162). */
export function explainWorktreeError(line: string, branch: string): string {
  const m = /^'[^']+' is already (?:checked out|used by worktree) at '([^']+)'/.exec(line)
  return m
    ? `${branch} is already checked out in ${m[1]}. A branch can be open in one folder at a time: open that folder, or pick another branch.`
    : line
}

/** How a new worktree is made (Settings → Git and worktrees), as `WorktreeOptions` in git.rs. */
export interface WorktreeOptions {
  /** A new branch from `origin/<default branch>`, fetched first, instead of HEAD. */
  fromRemote?: boolean
  submodules?: 'none' | 'top' | 'recursive'
}

const BRANCH_LIKE = /^[A-Za-z0-9._/-]{1,100}$/

/**
 * Where a new branch from the remote starts: `origin/<its default branch>`, fetched first.
 * `{ note }`: why it starts from HEAD instead (same lines as `remote_start` in git.rs).
 */
async function remoteStart(
  run: GitRunner,
  root: string
): Promise<{ start: string } | { note: string }> {
  const fromHead = (why: string): { note: string } => ({
    note: `${why}, so the new branch starts from this folder's commit.`
  })
  const remotes = await run(['remote'], root).catch(() => '')
  if (!remotes.split('\n').some((r) => r.trim() === 'origin'))
    return fromHead('This repo has no origin remote')
  const head = async (): Promise<string | null> => {
    const r = await run(['symbolic-ref', '--quiet', 'refs/remotes/origin/HEAD'], root).catch(
      () => ''
    )
    const b = r.trim().startsWith('refs/remotes/origin/')
      ? r.trim().slice('refs/remotes/origin/'.length)
      : ''
    return BRANCH_LIKE.test(b) && !b.startsWith('-') ? b : null
  }
  const known = await head()
  try {
    await run(
      [
        'fetch',
        '--quiet',
        '--no-tags',
        '--no-recurse-submodules',
        'origin',
        ...(known ? [known] : [])
      ],
      root,
      { slow: true }
    )
  } catch (err) {
    return fromHead(`Couldn\u2019t fetch origin (${firstLine(err)})`)
  }
  for (const b of [known ?? (await head()), 'main', 'master']) {
    if (!b) continue
    const there = await run(['rev-parse', '--verify', '--quiet', `refs/remotes/origin/${b}`], root)
      .then(() => true)
      .catch(() => false)
    if (there) return { start: `origin/${b}` }
  }
  return fromHead('origin has no default branch here')
}

export async function addWorktree(
  run: GitRunner,
  cwd: string,
  branch: string,
  worktreesRoot: string,
  /** Use the folder if it is there, or check out the branch if only it exists (team, #79). */
  reuse = false,
  /** `local`/`remote`: open that branch (a remote one as a new local branch tracking it). */
  from: WorktreeFrom = 'new',
  /** A new branch starts at this commit instead of HEAD: every runner of a race (#168). */
  base: string | null = null,
  opts: WorktreeOptions = {}
): Promise<GitWorktreeResult> {
  if (!BRANCH_PATTERN.test(branch)) return { ok: false, error: 'Not a valid branch name.' }
  if (base !== null && (!COMMIT_ID.test(base) || from !== 'new'))
    return { ok: false, error: 'Not a commit to start from.' }
  let root: string
  try {
    root = await mainCheckout(run, cwd)
    await run(['check-ref-format', '--branch', branch], cwd)
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
  // An existing branch must be one git lists, so nothing from the renderer reaches git as an
  // option; a remote one gets the local name without its remote (`origin/feat/x` → `feat/x`).
  let local = branch
  if (from !== 'new') {
    const list = await listBranches(run, root)
    if (!list.ok) return list
    const known = from === 'local' ? list.local.map((b) => b.name) : list.remote.map((b) => b.name)
    if (!known.includes(branch)) return { ok: false, error: `No branch ${branch} here any more.` }
    if (from === 'remote') local = branch.slice(branch.indexOf('/') + 1)
    if (!BRANCH_PATTERN.test(local)) return { ok: false, error: 'Not a valid branch name.' }
  }
  const dir = worktreeDir(worktreesRoot, root, local)
  // A chosen folder that holds the project itself: the worktree would land in the checkout.
  if ((await realOr(path.dirname(dir))) === (await realOr(root)))
    return {
      ok: false,
      error: 'The worktree folder in Settings holds this project. Pick another folder.'
    }
  if (reuse && existsSync(path.join(dir, '.git'))) return { ok: true, dir }
  // Its folder is there on that branch already: git would only say the folder exists.
  if (from !== 'new' && existsSync(path.join(dir, '.git'))) {
    const there = await currentBranch(run, dir).catch(() => null)
    if (there === local)
      return {
        ok: false,
        error: explainWorktreeError(`'${local}' is already checked out at '${dir}'`, local)
      }
  }
  const notes: string[] = []
  // A new branch from the remote's default branch, never tracking it: a push then goes to a
  // branch of its own name, not to main.
  let start: string | null = null
  if (from === 'new' && base === null && opts.fromRemote) {
    const r = await remoteStart(run, root)
    if ('start' in r) start = r.start
    else notes.push(r.note)
  }
  const args =
    from === 'local'
      ? ['worktree', 'add', dir, branch]
      : from === 'remote'
        ? ['worktree', 'add', '--track', '-b', local, dir, branch]
        : start
          ? ['worktree', 'add', '--no-track', '-b', branch, dir, start]
          : ['worktree', 'add', '-b', branch, dir, ...(base ? [base] : [])]
  try {
    // Slow: a big checkout and post-checkout hooks take longer than the status poll's timeout.
    await run(args, root, { slow: true })
  } catch (err) {
    if (!reuse || from !== 'new')
      return { ok: false, error: explainWorktreeError(firstLine(err), local) }
    try {
      await run(['worktree', 'add', dir, branch], root, { slow: true })
    } catch {
      return { ok: false, error: firstLine(err) }
    }
  }
  await markOwnWorktree(dir)
  const subs = opts.submodules ?? 'none'
  if (subs !== 'none' && existsSync(path.join(dir, '.gitmodules'))) {
    try {
      await run(
        ['submodule', 'update', '--init', ...(subs === 'recursive' ? ['--recursive'] : [])],
        dir,
        { slow: true }
      )
    } catch (err) {
      notes.push(`Submodules weren\u2019t checked out: ${firstLine(err)}`)
    }
  }
  return notes.length ? { ok: true, dir, note: notes.join(' ') } : { ok: true, dir }
}

/** A commit message git takes, or why it is refused. */
function messageProblem(msg: string): string | null {
  if (!msg) return 'Write a commit message first.'
  return msg.length > COMMIT_MESSAGE_MAX ? 'The message is too long.' : null
}

/** Stages everything in the pane's folder and commits it with the user's message. */
export async function commitAll(
  run: GitRunner,
  cwd: string,
  message: string
): Promise<GitActionResult> {
  const msg = message.trim()
  const problem = messageProblem(msg)
  if (problem) return { ok: false, error: problem }
  try {
    await run(['add', '-A'], cwd)
    await run(['commit', '-m', msg], cwd, { slow: true })
    const hash = (await run(['rev-parse', '--short', 'HEAD'], cwd)).trim()
    return { ok: true, detail: `Committed ${hash}` }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/** Exactly this path from the repo's top: no globs. Not --literal-pathspecs, which hooks inherit. */
const literal = (p: string): string => `:(top,literal)${p.replace(/\/$/, '')}`

/** Paths go as arguments: Windows takes 32K characters of them. */
const PATHS_MAX = process.platform === 'win32' ? 24_000 : 200_000

/**
 * Commits only the chosen files, as they are on disk; every other file keeps its staged and
 * unstaged state. A path must be one git lists as changed, so nothing outside the repo and no
 * option reaches git.
 */
export async function commitFiles(
  run: GitRunner,
  cwd: string,
  message: string,
  files: string[]
): Promise<GitActionResult> {
  const msg = message.trim()
  const problem = messageProblem(msg)
  if (problem) return { ok: false, error: problem }
  if (!files.length) return { ok: false, error: 'Choose a file to commit first.' }
  let added: string[] = []
  try {
    const { changes } = await listChanges(run, cwd)
    const known = new Set(changes.map((c) => c.path))
    const gone = files.find((f) => !known.has(f))
    if (gone !== undefined) return { ok: false, error: `${gone} has no changes any more.` }
    const picked = new Set(files)
    const chosen = changes.filter((c) => picked.has(c.path))
    const paths = chosen
      .flatMap((c) => (c.from === null ? [c.path] : [c.from, c.path]))
      .map(literal)
    if (paths.reduce((n, p) => n + p.length + 3, 0) > PATHS_MAX)
      return { ok: false, error: 'Too many files to choose at once. Commit all, or in two parts.' }
    // commit --only takes files git knows: new ones are only named to it, not staged.
    added = chosen.filter((c) => c.status === '?').map((c) => literal(c.path))
    if (added.length) await run(['add', '--intent-to-add', '--', ...added], cwd)
    await run(['commit', '--only', '-m', msg, '--', ...paths], cwd, { slow: true })
    const hash = (await run(['rev-parse', '--short', 'HEAD'], cwd)).trim()
    return { ok: true, detail: `Committed ${hash}` }
  } catch (err) {
    // Refused (a hook, a merge): the new files go back to untracked.
    if (added.length) await run(['reset', '-q', '--', ...added], cwd).catch(() => undefined)
    return { ok: false, error: firstLine(err) }
  }
}

/** No symlink (or file) on the way to `rel` under `root`, and no way out of it. */
async function plainPath(root: string, rel: string): Promise<boolean> {
  const parts = rel.split('/')
  if (path.isAbsolute(rel) || parts.some((p) => /^(|\.|\.\.|\.git)$/i.test(p))) return false
  let dir = root
  for (const part of parts.slice(0, -1)) {
    dir = path.join(dir, part)
    const st = await lstat(dir).catch(() => null)
    if (!st) return true
    if (!st.isDirectory()) return false
  }
  return true
}

/**
 * Throws away one file's changes: a tracked file goes back to the last commit (a new or renamed
 * one leaves its new place), an untracked one is deleted. `stamp` is what the panel listed; a
 * file changed since, or one whose discard would overwrite something not shown, is left alone.
 */
export async function discardFile(
  run: GitRunner,
  cwd: string,
  file: string,
  stamp: string
): Promise<GitActionResult> {
  try {
    const { root, unborn, changes } = await listChanges(run, cwd)
    const c = changes.find((x) => x.path === file)
    if (!c) return { ok: false, error: `${file} has no changes any more.` }
    if (!(await plainPath(root, c.path)) || (c.from && !(await plainPath(root, c.from))))
      return { ok: false, error: `${file} is not a plain file of this repository.` }
    if (c.stamp === 'dir') return { ok: false, error: `${file} is a folder.` }
    if (c.stamp !== stamp)
      return { ok: false, error: `${file} changed just now. Look at it again first.` }
    if (c.status === '?') {
      await unlink(path.join(root, c.path))
      return { ok: true, detail: `Deleted ${file}` }
    }
    // A file in conflict is listed as modified too, by some gits.
    if (c.status === 'U' || (await run(['ls-files', '-u', '--', literal(c.path)], cwd)))
      return { ok: false, error: `${file} is in conflict: resolve it first.` }
    if (unborn && c.status === 'A')
      return { ok: false, error: 'There is no commit to go back to yet.' }
    // git would write over a file that is on disk where the old one goes back to.
    const back = c.status === 'D' ? c.path : c.from
    if (back !== null && (await fileStamp(path.join(root, back))) !== 'gone')
      return { ok: false, error: `${back} is on disk again: move it away first.` }
    const spec = [c.path, ...(c.from === null ? [] : [c.from])].map(literal)
    const from = unborn ? [] : ['--source=HEAD', '--staged']
    await run(['restore', ...from, '--worktree', '--', ...spec], cwd, { slow: true })
    return { ok: true, detail: `Discarded ${file}` }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

const BRANCH_REF_FORMAT = '%(refname)%00%(committerdate:relative)%00%(upstream:short)'

/** Parses `git for-each-ref` over refs/heads and refs/remotes (newest commit first). */
export function parseBranches(out: string, current: string | null): GitBranches {
  const local: GitBranches['local'] = []
  const remoteRefs: { name: string; when: string }[] = []
  for (const line of out.split('\n')) {
    const [ref, when = '', upstream = ''] = line.split('\0')
    if (!ref) continue
    if (ref.startsWith('refs/heads/')) {
      local.push({ name: ref.slice('refs/heads/'.length), when, upstream: upstream || null })
    } else if (ref.startsWith('refs/remotes/') && !ref.endsWith('/HEAD')) {
      remoteRefs.push({ name: ref.slice('refs/remotes/'.length), when })
    }
  }
  // A remote branch someone already has locally (as its upstream or by name) is not offered twice.
  const covered = new Set(local.flatMap((b) => [b.upstream, b.name]))
  const remote = remoteRefs.filter(
    (r) => !covered.has(r.name) && !covered.has(r.name.replace(/^[^/]+\//, ''))
  )
  return { current, local, remote }
}

export async function listBranches(
  run: GitRunner,
  cwd: string
): Promise<({ ok: true } & GitBranches) | { ok: false; error: string }> {
  try {
    const out = await run(
      [
        'for-each-ref',
        '--sort=-committerdate',
        `--format=${BRANCH_REF_FORMAT}`,
        'refs/heads',
        'refs/remotes'
      ],
      cwd
    )
    return { ok: true, ...parseBranches(out, await currentBranch(run, cwd)) }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/**
 * Checks out a local branch, a remote one (as a new local branch tracking it) or a new branch
 * from HEAD. A name must be one git listed (or, for a new one, a valid name), so nothing from
 * the renderer reaches git as an option. Uncommitted changes go along; git refuses when they
 * would be overwritten, and says which files.
 */
export async function switchBranch(
  run: GitRunner,
  cwd: string,
  to: { kind: 'local' | 'remote' | 'create'; name: string }
): Promise<GitActionResult> {
  if (to.kind === 'create') {
    if (!BRANCH_PATTERN.test(to.name)) return { ok: false, error: 'Not a valid branch name.' }
  } else {
    const list = await listBranches(run, cwd)
    if (!list.ok) return list
    const known =
      to.kind === 'local' ? list.local.map((b) => b.name) : list.remote.map((b) => b.name)
    if (!known.includes(to.name) || to.name.startsWith('-'))
      return { ok: false, error: `No branch ${to.name} here any more.` }
    if (to.kind === 'local' && to.name === list.current)
      return { ok: true, detail: `Already on ${to.name}` }
  }
  const args =
    to.kind === 'create'
      ? ['switch', '-c', to.name]
      : to.kind === 'remote'
        ? ['switch', '--track', to.name]
        : ['switch', to.name]
  try {
    if (to.kind === 'create') await run(['check-ref-format', '--branch', to.name], cwd)
    // Slow: post-checkout hooks and big trees take longer than the status poll's timeout.
    await run(args, cwd, { slow: true })
    return { ok: true, detail: `Switched to ${(await currentBranch(run, cwd)) ?? to.name}` }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/** The branch checked out in `cwd`, or null on a detached HEAD. */
export async function currentBranch(run: GitRunner, cwd: string): Promise<string | null> {
  const b = (await run(['rev-parse', '--abbrev-ref', 'HEAD'], cwd)).trim()
  return b && b !== 'HEAD' ? b : null
}

/** `origin` when there is one, else the first remote. */
export async function pickRemote(run: GitRunner, cwd: string): Promise<string | null> {
  const remotes = (await run(['remote'], cwd))
    .split('\n')
    .map((r) => r.trim())
    .filter(Boolean)
  return remotes.includes('origin') ? 'origin' : (remotes[0] ?? null)
}

/** Pushes the current branch, setting its upstream on the first push. */
export async function pushBranch(run: GitRunner, cwd: string): Promise<GitActionResult> {
  try {
    const branch = await currentBranch(run, cwd)
    if (!branch) return { ok: false, error: 'Not on a branch (detached HEAD).' }
    let hasUpstream = true
    try {
      await run(['rev-parse', '--abbrev-ref', '--symbolic-full-name', '@{u}'], cwd)
    } catch {
      hasUpstream = false
    }
    if (hasUpstream) {
      await run(['push'], cwd, { slow: true })
      return { ok: true, detail: `Pushed ${branch}` }
    }
    const remote = await pickRemote(run, cwd)
    if (!remote) return { ok: false, error: 'This repository has no remote to push to.' }
    await run(['push', '--set-upstream', remote, branch], cwd, { slow: true })
    return { ok: true, detail: `Pushed ${branch} to ${remote}` }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/** `behind ahead` of HEAD against its upstream, after `git rev-list --left-right --count`. */
async function aheadBehind(
  run: GitRunner,
  cwd: string
): Promise<{ ahead: number; behind: number }> {
  const [behind, ahead] = (await run(['rev-list', '--left-right', '--count', '@{u}...HEAD'], cwd))
    .trim()
    .split(/\s+/)
    .map(Number)
  return { ahead: ahead || 0, behind: behind || 0 }
}

const n = (k: number, one: string): string => `${k} ${one}${k === 1 ? '' : 's'}`

/**
 * Pulls the current branch from its upstream (git's own pull settings: merge or rebase),
 * never forced. Says what happened: up to date, how many commits came in, or git's error
 * (conflicts, local changes in the way, diverged branches).
 */
export async function pullBranch(run: GitRunner, cwd: string): Promise<GitActionResult> {
  try {
    const branch = await currentBranch(run, cwd)
    if (!branch) return { ok: false, error: 'Not on a branch (detached HEAD).' }
    try {
      await run(['rev-parse', '--abbrev-ref', '--symbolic-full-name', '@{u}'], cwd)
    } catch {
      return { ok: false, error: `${branch} has no upstream branch to pull from. Push it first.` }
    }
    await run(['fetch', '--quiet'], cwd, { slow: true })
    const before = await aheadBehind(run, cwd)
    if (before.behind === 0) {
      return {
        ok: true,
        detail: before.ahead ? `Up to date · ${n(before.ahead, 'commit')} to push` : 'Up to date'
      }
    }
    await run(['pull', '--no-edit'], cwd, { slow: true })
    const after = await aheadBehind(run, cwd)
    return {
      ok: true,
      detail: `Pulled ${n(before.behind, 'commit')}${after.ahead ? ` · ${n(after.ahead, 'commit')} to push` : ''}`
    }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

// ---- History ------------------------------------------------------------------------

/** Commits per page of the history graph. */
export const LOG_PAGE = 100
const SHA = /^[0-9a-f]{7,40}$/
const LOG_FORMAT = ['%H', '%P', '%an', '%ct', '%D', '%s'].join('%x1f') + '%x1e'

/** Parses `git log --format=LOG_FORMAT` output. */
export function parseLog(out: string): GitCommit[] {
  return out
    .split('\x1e')
    .map((r) => r.replace(/^\n/, ''))
    .filter(Boolean)
    .flatMap((r): GitCommit[] => {
      const [sha, parents, author, time, refs, subject] = r.split('\x1f')
      if (!sha || !SHA.test(sha)) return []
      return [
        {
          sha,
          parents: (parents ?? '').split(' ').filter((p) => SHA.test(p)),
          author: author ?? '',
          time: Number(time) * 1000 || 0,
          refs: (refs ?? '')
            .split(', ')
            .map((x) => x.trim())
            .filter((x) => x && x !== 'HEAD'),
          subject: (subject ?? '').slice(0, 300)
        }
      ]
    })
}

/** A page of history for every branch and tag, newest first (topological within a date). */
export async function gitLog(run: GitRunner, cwd: string, skip: number): Promise<GitLogResult> {
  try {
    const out = await run(
      [
        'log',
        '--branches',
        '--remotes',
        '--tags',
        'HEAD',
        '--date-order',
        `--max-count=${LOG_PAGE + 1}`,
        `--skip=${skip}`,
        `--format=${LOG_FORMAT}`,
        '--no-color'
      ],
      cwd
    )
    const commits = parseLog(out)
    return { ok: true, commits: commits.slice(0, LOG_PAGE), more: commits.length > LOG_PAGE }
  } catch (err) {
    const msg = firstLine(err)
    // A repository with no commits has no history, which is not an error.
    if (/does not have any commits|bad default revision|unknown revision/.test(msg))
      return { ok: true, commits: [], more: false }
    return { ok: false, error: msg }
  }
}

/** One commit's changes as a patch (cut like the working-tree diff). */
export async function gitShow(run: GitRunner, cwd: string, sha: string): Promise<GitShowResult> {
  if (!SHA.test(sha)) return { ok: false, error: 'Not a commit id.' }
  try {
    const patch = await run(
      ['show', '--format=', '--no-color', '--no-ext-diff', '--first-parent', '-m', sha, '--'],
      cwd
    )
    const truncated = patch.length > DIFF_MAX_BYTES
    return { ok: true, patch: truncated ? patch.slice(0, DIFF_MAX_BYTES) : patch, truncated }
  } catch (err) {
    const msg = firstLine(err)
    return { ok: false, error: /maxBuffer/.test(msg) ? 'This commit is too large to show.' : msg }
  }
}

/**
 * The web page that opens a pull request (GitHub) or merge request (GitLab) for `branch`,
 * from a remote URL in https or scp-like ssh form; null for other hosts.
 */
export function pullRequestUrl(remoteUrl: string, branch: string): string | null {
  const m =
    /^(?:https:\/\/(?:[^@/]+@)?|ssh:\/\/git@|git@)(github\.com|gitlab\.com)[:/]([\w.-]+(?:\/[\w.-]+)+)\/?$/.exec(
      remoteUrl.trim()
    )
  if (!m) return null
  const host = m[1]
  const repo = m[2]!.replace(/\.git$/, '')
  const b = encodeURIComponent(branch)
  return host === 'github.com'
    ? `https://github.com/${repo}/compare/${b}?expand=1`
    : `https://gitlab.com/${repo}/-/merge_requests/new?merge_request%5Bsource_branch%5D=${b}`
}

/** The pull-request page for the pane's branch on its remote. */
export async function pullRequestLink(
  run: GitRunner,
  cwd: string
): Promise<{ ok: true; url: string } | { ok: false; error: string }> {
  try {
    const branch = await currentBranch(run, cwd)
    if (!branch) return { ok: false, error: 'Not on a branch (detached HEAD).' }
    const remote = await pickRemote(run, cwd)
    if (!remote) return { ok: false, error: 'This repository has no remote.' }
    const url = pullRequestUrl(await run(['remote', 'get-url', remote], cwd), branch)
    if (!url) return { ok: false, error: 'Pull requests open for GitHub and GitLab remotes only.' }
    return { ok: true, url }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

// ---- Pull requests through gh (app-rs/crates/git/src/pr.rs) ---------------------------
// gh runs as an argv array through its own runner, never a shell; its output is only parsed for
// the link, never logged (`gh auth status` prints part of the token). github.com remotes only.

/** Commit subjects put in a new pull request's body, at most. */
export const PR_COMMITS_MAX = 50

/** The web host of a remote URL (`github.com`, `gitlab.com`), or null for any other. */
export function remoteHost(remoteUrl: string): string | null {
  return (
    /^(?:https:\/\/(?:[^@/]+@)?|ssh:\/\/git@|git@)(github\.com|gitlab\.com)[:/][\w.-]+(?:\/[\w.-]+)+\/?$/.exec(
      remoteUrl.trim()
    )?.[1] ?? null
  )
}

/** `for-each-ref --format=%(refname) refs/remotes/<remote>` → branch names, minus HEAD/current. */
export function parseRemoteBranches(out: string, remote: string, current: string): string[] {
  const prefix = `refs/remotes/${remote}/`
  return out
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l.startsWith(prefix))
    .map((l) => l.slice(prefix.length))
    .filter((b) => b && b !== 'HEAD' && b !== current)
}

/** The remote's HEAD (`symbolic-ref` output) when listed, else main, master, or the first. */
export function defaultBase(symbolic: string, remote: string, bases: string[]): string {
  const prefix = `refs/remotes/${remote}/`
  const s = symbolic.trim()
  const head = s.startsWith(prefix) ? s.slice(prefix.length) : ''
  return [head, 'main', 'master'].find((b) => b && bases.includes(b)) ?? bases[0] ?? 'main'
}

/** The form's body: the commit subjects since the base, oldest first, as a list. */
export function prBody(subjects: string): string {
  return subjects
    .split('\n')
    .map((s) => s.trim())
    .filter(Boolean)
    .slice(0, PR_COMMITS_MAX)
    .map((s) => `- ${s}`)
    .join('\n')
}

/** Why a title/body can't be sent, or null. */
export function prTextProblem(title: string, body: string): string | null {
  const t = title.trim()
  if (!t) return 'Give the pull request a title.'
  if ([...t].length > PR_TITLE_MAX || [...body].length > PR_BODY_MAX)
    return 'The title or description is too long.'
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f-\u009f]/.test(t) || body.includes('\0'))
    return 'The title can only be one line of text.'
  return null
}

/** `gh pr create`'s argv: each value in its own `--flag=value` word, so `-…` stays text. */
export function prCreateArgs(req: Omit<GitCreatePrArgs, 'paneId'>): string[] {
  return [
    'pr',
    'create',
    `--title=${req.title.trim()}`,
    `--body=${req.body}`,
    `--base=${req.base}`,
    ...(req.draft ? ['--draft'] : [])
  ]
}

/** The pull request link gh printed (the last `https://…/pull/N` word), or null. */
export function parsePrUrl(out: string): string | null {
  const words = out.split(/\s+/).map((w) => w.replace(/[.,]+$/, ''))
  return words.reverse().find((w) => /^https:\/\/\S+\/pull\/\d+$/.test(w)) ?? null
}

const spawnFailed = (err: unknown): boolean => (err as { code?: unknown })?.code === 'ENOENT'

/** gh's error as one line: its last line says what failed (earlier ones are warnings). */
function ghError(err: unknown): string {
  if (spawnFailed(err)) return 'gh is not installed.'
  const e = err as { stderr?: string; message?: string }
  const text = e.stderr?.trim() ? e.stderr : (e.message ?? '')
  const lines = text
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
  return (lines[lines.length - 1] ?? 'gh failed').slice(0, 300)
}

async function prTarget(
  run: GitRunner,
  cwd: string
): Promise<{ branch: string; remote: string; github: boolean } | { error: string }> {
  const branch = await currentBranch(run, cwd)
  if (!branch) return { error: 'Not on a branch (detached HEAD).' }
  const remote = await pickRemote(run, cwd)
  if (!remote) return { error: 'This repository has no remote.' }
  const url = await run(['remote', 'get-url', remote], cwd)
  return { branch, remote, github: remoteHost(url) === 'github.com' }
}

async function remoteBranches(
  run: GitRunner,
  cwd: string,
  remote: string,
  branch: string
): Promise<string[]> {
  const out = await run(['for-each-ref', '--format=%(refname)', `refs/remotes/${remote}`], cwd)
  return parseRemoteBranches(out, remote, branch)
}

/** Whether gh can make the pull request, and the form's starting values when it can. */
export async function prDraft(
  run: GitRunner,
  gh: GitRunner,
  cwd: string
): Promise<GitPrDraftResult> {
  try {
    const t = await prTarget(run, cwd)
    if ('error' in t) return { ok: false, error: t.error }
    const draft: PrDraft = {
      gh: 'not-github',
      branch: t.branch,
      base: '',
      bases: [],
      title: '',
      body: ''
    }
    if (!t.github) return { ok: true, draft }
    try {
      await gh(['auth', 'status', '--hostname', 'github.com'], cwd)
      draft.gh = 'ready'
    } catch (err) {
      draft.gh = spawnFailed(err) ? 'missing' : 'signed-out'
    }
    if (draft.gh !== 'ready') return { ok: true, draft }
    const quiet = (p: Promise<string>): Promise<string> => p.catch(() => '')
    draft.bases = await remoteBranches(run, cwd, t.remote, t.branch).catch(() => [])
    const head = await quiet(run(['symbolic-ref', '--quiet', `refs/remotes/${t.remote}/HEAD`], cwd))
    draft.base = defaultBase(head, t.remote, draft.bases)
    draft.title =
      [...(await quiet(run(['log', '-1', '--format=%s'], cwd))).trim()]
        .slice(0, PR_TITLE_MAX)
        .join('') || t.branch
    if (draft.bases.includes(draft.base)) {
      const range = `refs/remotes/${t.remote}/${draft.base}..HEAD`
      const args = [
        'log',
        '--format=%s',
        '--no-merges',
        '--reverse',
        `--max-count=${PR_COMMITS_MAX}`
      ]
      draft.body = prBody(await quiet(run([...args, range], cwd)))
    }
    return { ok: true, draft }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/**
 * Pushes the branch if the remote lacks some of it, then `gh pr create` in `cwd`. The base must
 * be one of the remote's branches as git lists them.
 */
export async function createPullRequest(
  run: GitRunner,
  gh: GitRunner,
  cwd: string,
  req: Omit<GitCreatePrArgs, 'paneId'>
): Promise<GitCreatePrResult> {
  const problem = prTextProblem(req.title, req.body)
  if (problem) return { ok: false, error: problem }
  try {
    const t = await prTarget(run, cwd)
    if ('error' in t) return { ok: false, error: t.error }
    if (!t.github)
      return { ok: false, error: 'Pull requests are made in the app for GitHub remotes only.' }
    if (!(await remoteBranches(run, cwd, t.remote, t.branch)).includes(req.base))
      return { ok: false, error: `${t.remote} has no branch ${req.base}.` }
    const unpushed = await run(['rev-parse', '--abbrev-ref', '--symbolic-full-name', '@{u}'], cwd)
      .then(async () => (await aheadBehind(run, cwd)).ahead > 0)
      .catch(() => true)
    if (unpushed) {
      const pushed = await pushBranch(run, cwd)
      if (!pushed.ok) return pushed
    }
    try {
      const url = parsePrUrl(await gh(prCreateArgs(req), cwd, { slow: true }))
      return url
        ? { ok: true, url, existed: false }
        : { ok: false, error: 'gh made no pull request link.' }
    } catch (err) {
      // A second Create, or one made elsewhere: gh names the open one.
      const stderr = String((err as { stderr?: unknown })?.stderr ?? '')
      const url = parsePrUrl(stderr)
      if (url && stderr.includes('already exists')) return { ok: true, url, existed: true }
      return { ok: false, error: ghError(err) }
    }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/**
 * Whether `dir` is a linked worktree (not a repo's main checkout), its branch and how many
 * files in it are uncommitted, so the user can decide before it is removed.
 */
export async function checkWorktree(run: GitRunner, dir: string): Promise<GitWorktreeCheck> {
  try {
    const [gitDir, commonDir] = (
      await run(['rev-parse', '--path-format=absolute', '--git-dir', '--git-common-dir'], dir)
    )
      .split('\n')
      .map((l) => l.trim())
    if (!gitDir || !commonDir || path.resolve(gitDir) === path.resolve(commonDir))
      return { ok: false, error: 'Not a linked worktree.' }
    const st = parseStatus(
      await run(['status', '--porcelain=1', '--branch', '--untracked-files=normal'], dir)
    )
    // git prints `C:/…` on Windows; resolve gives the platform's own separators.
    const mainRoot = path.dirname(path.resolve(commonDir))
    return { ok: true, branch: st.branch, changed: st.changed, mainRoot }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/**
 * Removes a linked worktree's folder; its branch and commits stay in the repo. Uncommitted
 * files are only thrown away with `force`. Runs from the main checkout: git won't remove
 * the worktree it is running in.
 */
export async function removeWorktree(
  run: GitRunner,
  dir: string,
  force: boolean
): Promise<GitActionResult> {
  const check = await checkWorktree(run, dir)
  if (!check.ok) return check
  if (check.changed && !force)
    return { ok: false, error: `${check.changed} uncommitted files; remove anyway to lose them.` }
  try {
    await run(['worktree', 'remove', ...(force ? ['--force'] : []), dir], check.mainRoot)
    return { ok: true, detail: check.branch ? `Kept branch ${check.branch}` : 'Removed' }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/** git's own error line (it may print progress lines first), without the "fatal: " prefix. */
/** Two remote URLs name the same repository (host case, a trailing `/` or `.git` aside). */
function sameRemote(a: string, b: string): boolean {
  const norm = (s: string): string =>
    s
      .trim()
      .replace(/\/+$/, '')
      .replace(/\.git$/, '')
      .toLowerCase()
  return norm(a) === norm(b)
}

/** git's error, said for someone who just pasted a URL (ssh's line comes before `fatal:`). */
function explainCloneError(err: unknown): string {
  const e = err as { stderr?: string; message?: string }
  const l = `${e.stderr ?? ''}\n${e.message ?? ''}`.toLowerCase()
  if (l.includes('could not read username') || l.includes('terminal prompts disabled'))
    return 'This repository needs a sign-in. Set up a git credential helper (or use its SSH URL) and try again.'
  if (l.includes('host key verification failed'))
    return 'SSH doesn’t know this host yet. Connect to it once with ssh in a terminal, then try again.'
  if (l.includes('permission denied (publickey'))
    return 'The SSH server refused your key. Check that it is added to your account there.'
  if (l.includes('repository') && l.includes('not found'))
    return 'Repository not found. Check the URL, or that you have access to it.'
  return firstLine(err)
}

/**
 * Clones `url` (remote https/ssh only, after `--`) into `parent/<repo name>` for a new
 * project (clone.rs in the Tauri app). A folder of that name holding a clone of the same
 * repository is reused; any other is refused, never overwritten.
 */
export async function cloneRepo(
  run: GitRunner,
  parent: string,
  url: string,
  branch: string | null
): Promise<GitCloneResult> {
  url = url.trim()
  if (!validCloneUrl(url))
    return { ok: false, error: 'Use an https:// or SSH address of a Git repository.' }
  if (branch !== null && !validBranch(branch))
    return { ok: false, error: 'Not a valid branch name.' }
  try {
    if (!(await stat(parent)).isDirectory()) throw new Error('not a folder')
  } catch {
    return { ok: false, error: `Folder not found: ${parent}` }
  }
  const name = repoDirName(url)
  const dir = path.join(parent, name)
  if (existsSync(dir)) {
    if (existsSync(path.join(dir, '.git'))) {
      // The URL as configured: `remote get-url` applies insteadOf rewrites (https → ssh).
      const origin = await run(['config', '--get', 'remote.origin.url'], dir).catch(() => null)
      if (origin !== null && sameRemote(origin, url)) return { ok: true, dir, existing: true }
    }
    return { ok: false, error: `${name} already exists in ${parent}. Pick another folder.` }
  }
  const args = ['clone', ...(branch ? ['--branch', branch] : []), '--', url, dir]
  try {
    await run(args, parent, { slow: true })
  } catch (err) {
    return { ok: false, error: explainCloneError(err) }
  }
  return { ok: true, dir, existing: false }
}

export function firstLine(err: unknown): string {
  const e = err as { stderr?: string; message?: string }
  const lines = (e.stderr || e.message || '')
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
  const line = lines.find((l) => /^(fatal|error): /.test(l)) ?? lines[0] ?? 'git failed'
  return line.replace(/^(fatal|error): /, '').slice(0, 300)
}

// ---- Races (#168): one prompt to several agents, each on its own `race/…` worktree --------
// A runner's work is read as a tree written from a throwaway index, so uncommitted and new
// files count and its own index is never touched (app-rs/crates/git/src/race.rs).

/** The folder's branch (null when detached) and its HEAD commit: where a race starts. */
export async function headCommit(run: GitRunner, cwd: string): Promise<GitHeadResult> {
  try {
    const sha = (await run(['rev-parse', 'HEAD'], cwd)).trim()
    if (!COMMIT_ID.test(sha))
      return { ok: false, error: 'This folder has no commit to start from yet.' }
    return { ok: true, branch: await currentBranch(run, cwd), sha }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/** The worktree's files as they are now as a tree id, via `indexFile` (a throwaway index). */
export async function snapshotTree(
  run: GitRunner,
  dir: string,
  indexFile: string,
  copyFile: (from: string, to: string) => Promise<void>
): Promise<{ ok: true; tree: string } | { ok: false; error: string }> {
  const env = { GIT_INDEX_FILE: indexFile }
  try {
    const real = (
      await run(['rev-parse', '--path-format=absolute', '--git-path', 'index'], dir)
    ).trim()
    // A copy keeps the stat info: only changed files are read again.
    const copied = await copyFile(real, indexFile).then(
      () => true,
      () => false
    )
    if (!copied) await run(['read-tree', 'HEAD'], dir, { env })
    await run(['add', '-A'], dir, { slow: true, env })
    const tree = (await run(['write-tree'], dir, { env })).trim()
    return COMMIT_ID.test(tree)
      ? { ok: true, tree }
      : { ok: false, error: 'Could not read the worktree.' }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/** `git diff --numstat` lines: `added<TAB>removed<TAB>path` (`-` counts: a binary file). */
export function parseNumstat(out: string): DiffStat[] {
  return out.split('\n').flatMap((l) => {
    const m = /^([^\t]*)\t([^\t]*)\t(.*)$/.exec(l)
    if (!m) return []
    const n = (x: string): number => (/^\d+$/.test(x) ? Number(x) : -1)
    return [{ path: m[3]!, added: n(m[1]!), removed: n(m[2]!) }]
  })
}

/** From one commit or tree to another, read in `cwd` (any checkout of the repo). */
export async function compareTrees(
  run: GitRunner,
  cwd: string,
  from: string,
  to: string,
  withPatch: boolean
): Promise<GitRaceCompareResult> {
  if (!COMMIT_ID.test(from) || !COMMIT_ID.test(to))
    return { ok: false, error: 'Not a commit to compare.' }
  try {
    const stat = await run(['diff', '--numstat', '--no-renames', '--no-ext-diff', from, to], cwd)
    const files = parseNumstat(stat)
    if (!withPatch) return { ok: true, files, patch: null, truncated: false }
    let patch: string
    let over = false
    try {
      patch = await run(['diff', '--no-color', '--no-ext-diff', '--no-renames', from, to], cwd)
    } catch (err) {
      const part = overflowed(err)
      if (part === null) throw err
      patch = part
      over = true
    }
    const truncated = over || patch.length > DIFF_MAX_BYTES
    return { ok: true, files, patch: truncated ? patch.slice(0, DIFF_MAX_BYTES) : patch, truncated }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

async function raceBranch(run: GitRunner, dir: string): Promise<string | null> {
  const b = await currentBranch(run, dir)
  return b?.startsWith('race/') ? b : null
}

/**
 * Keeps a runner's work: commits what it left uncommitted (as `message`), then merges its
 * branch (or cherry-picks its commits since `base`) into `target`, which must still be on
 * `branch`. A conflict is undone: nothing half-done is left behind.
 */
export async function keepRunner(
  run: GitRunner,
  winner: string,
  target: string,
  branch: string,
  base: string,
  how: 'merge' | 'cherry-pick',
  message: string
): Promise<GitActionResult> {
  if (!COMMIT_ID.test(base)) return { ok: false, error: 'Not a commit to start from.' }
  try {
    const race = await raceBranch(run, winner)
    if (!race) return { ok: false, error: 'Not a race branch.' }
    const check = await checkWorktree(run, winner)
    if (!check.ok) return check
    const there = await currentBranch(run, target)
    if (there !== branch)
      return {
        ok: false,
        error: there
          ? `${target} is on ${there} now: switch it back to ${branch} first.`
          : `${target} has no branch checked out.`
      }
    if (check.changed) {
      const c = await commitAll(run, winner, message)
      if (!c.ok) return c
    }
    const range = `${base}..${race}`
    const n = Number((await run(['rev-list', '--count', range], target)).trim()) || 0
    if (!n)
      return { ok: false, error: `${race} has nothing to keep: no changes since the race began.` }
    const commits = n === 1 ? '1 commit' : `${n} commits`
    if (how === 'merge') {
      try {
        await run(['merge', '--no-ff', '--no-edit', '-m', `Merge ${race}`, race], target, {
          slow: true
        })
      } catch (err) {
        await run(['merge', '--abort'], target).catch(() => '')
        return {
          ok: false,
          error: `Could not merge ${race} into ${branch} (${firstLine(err)}); nothing was changed.`
        }
      }
      return { ok: true, detail: `Merged ${race} into ${branch} (${commits})` }
    }
    try {
      await run(['cherry-pick', range], target, { slow: true })
    } catch (err) {
      await run(['cherry-pick', '--abort'], target).catch(() => '')
      return {
        ok: false,
        error: `Could not cherry-pick ${race} onto ${branch} (${firstLine(err)}); nothing was changed.`
      }
    }
    return { ok: true, detail: `Cherry-picked ${commits} of ${race} onto ${branch}` }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

/** Removes a runner's worktree and deletes its `race/…` branch; dirty ones only with `force`. */
export async function discardRunner(
  run: GitRunner,
  dir: string,
  force: boolean
): Promise<GitActionResult> {
  try {
    const race = await raceBranch(run, dir)
    if (!race) return { ok: false, error: 'Not a race branch.' }
    const check = await checkWorktree(run, dir)
    if (!check.ok) return check
    const r = await removeWorktree(run, dir, force)
    if (!r.ok) return r
    await run(['branch', '-D', race], check.mainRoot)
    return { ok: true, detail: `Deleted ${race}` }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

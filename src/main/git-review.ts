// What the Changes panel reviews besides the uncommitted diff, in the Electron app (twin of
// app-rs/crates/git/src/review.rs; keep the two alike): the whole branch against its merge-base
// with the remote's default branch, and through GitHub's own `gh` the branch's pull request and
// the repository's issues. gh runs as an argv array, never a shell, always with `--repo` from our
// remote's URL and only for github.com remotes. Text is capped; links are kept only when https
// (a pull request or issue page: github.com only). A turn's diff is in chat/checkpoints.ts.
import type {
  CheckState,
  GhComment,
  GhState,
  GitIssueResult,
  GitIssuesResult,
  GitPrViewResult,
  GitSourceDiffResult,
  IssueRow,
  IssueView,
  PrState,
  PrView
} from '@shared/ipc-contract'
import {
  DIFF_MAX_BYTES,
  currentBranch,
  defaultBase,
  firstLine,
  overflowed,
  parseRemoteBranches,
  pickRemote,
  type GitRunner
} from './git'

export const GH_TITLE_MAX = 300
export const GH_BODY_MAX = 65_536
export const GH_COMMENT_MAX = 20_000
const GH_NAME_MAX = 200
export const GH_ROWS_MAX = 100
export const ISSUES_LIMIT = 50
const URL_MAX = 2000

const PR_FIELDS =
  '--json=number,title,body,state,isDraft,url,headRefName,baseRefName,reviewDecision,statusCheckRollup,reviews,comments,mergeable'
const ISSUE_LIST_FIELDS = '--json=number,title,labels,author,updatedAt,url'
const ISSUE_FIELDS = '--json=number,title,body,author,labels,comments,url'

/** How the Changes panel's patches are made (as `gitDiff` in git.ts). */
export function diffHow(ignoreWhitespace: boolean): string[] {
  const how = ['--no-color', '--no-ext-diff', '-M', '--src-prefix=a/', '--dst-prefix=b/']
  if (ignoreWhitespace) how.push('-w')
  return how
}

/** A patch cut at DIFF_MAX_BYTES (or where the buffer ran out), with whether it was cut. */
export async function readPatch(
  run: (args: string[], cwd: string) => Promise<string>,
  args: string[],
  cwd: string
): Promise<{ patch: string; truncated: boolean }> {
  let patch: string
  let over = false
  try {
    patch = await run(args, cwd)
  } catch (err) {
    const part = overflowed(err)
    if (part === null) throw err
    patch = part
    over = true
  }
  const truncated = over || patch.length > DIFF_MAX_BYTES
  return { patch: truncated ? patch.slice(0, DIFF_MAX_BYTES) : patch, truncated }
}

/** The branch's work (committed and uncommitted) since it left the remote's default branch. */
export async function branchDiff(
  run: GitRunner,
  cwd: string,
  ignoreWhitespace = false
): Promise<GitSourceDiffResult> {
  try {
    const remote = await pickRemote(run, cwd)
    if (!remote) return { ok: false, error: 'This repository has no remote to compare with.' }
    const listed = await run(['for-each-ref', '--format=%(refname)', `refs/remotes/${remote}`], cwd)
    const branches = parseRemoteBranches(listed, remote, '')
    const symbolic = await run(
      ['symbolic-ref', '--quiet', `refs/remotes/${remote}/HEAD`],
      cwd
    ).catch(() => '')
    const base = defaultBase(symbolic, remote, branches)
    if (!branches.includes(base))
      return {
        ok: false,
        error: `${remote} has no default branch to compare with yet. Fetch it first.`
      }
    let fork: string
    try {
      fork = (await run(['merge-base', 'HEAD', `refs/remotes/${remote}/${base}`], cwd)).trim()
    } catch {
      return { ok: false, error: `This branch has no commit in common with ${remote}/${base}.` }
    }
    const { patch, truncated } = await readPatch(
      run,
      ['diff', ...diffHow(ignoreWhitespace), fork, '--'],
      cwd
    )
    return { ok: true, patch, truncated, base: `${remote}/${base}`, live: true, at: null }
  } catch (err) {
    return { ok: false, error: firstLine(err) }
  }
}

// ---- gh JSON, as pure functions -------------------------------------------------------

type Json = Record<string, unknown>
const obj = (v: unknown): Json => (v && typeof v === 'object' ? (v as Json) : {})
const str = (v: unknown, key: string): string => {
  const x = obj(v)[key]
  return typeof x === 'string' ? x : ''
}
const num = (v: unknown, key: string): number | null => {
  const x = obj(v)[key]
  return typeof x === 'number' && Number.isInteger(x) && x >= 0 ? x : null
}

/** At most `max` characters, control characters but newline and tab dropped. */
function clean(s: string, max: number): string {
  // eslint-disable-next-line no-control-regex
  return [...s.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, '')].slice(0, max).join('')
}
const line = (s: string, max: number): string => clean(s, max).replace(/\s/g, ' ').trim()

/** https only, no spaces or control characters; `github`: a page on github.com. */
export function safeUrl(s: string, github: boolean): string | null {
  const ok =
    s.length <= URL_MAX &&
    (github ? s.startsWith('https://github.com/') : /^https:\/\/./.test(s)) &&
    // eslint-disable-next-line no-control-regex
    !/[\s\u0000-\u001f\u007f-\u009f]/.test(s)
  return ok ? s : null
}

const login = (v: unknown): string => line(str(obj(v).author, 'login'), GH_NAME_MAX)
function time(v: unknown, key: string): string {
  const t = str(v, key)
  return t.length <= 40 && /^[A-Za-z0-9:.+-]*$/.test(t) ? t : ''
}
function kebab(s: string): string | null {
  return s && s.length <= 40 && /^[A-Za-z_]+$/.test(s) ? s.toLowerCase().replace(/_/g, '-') : null
}
/** The newest `max` rows (gh lists oldest first). */
const lastRows = (v: unknown, max: number): unknown[] => (Array.isArray(v) ? v.slice(-max) : [])
const labels = (v: unknown): string[] =>
  lastRows(obj(v).labels, GH_ROWS_MAX)
    .map((l) => line(str(l, 'name'), GH_NAME_MAX))
    .filter(Boolean)
const comments = (v: unknown): GhComment[] =>
  lastRows(obj(v).comments, GH_ROWS_MAX).map((c) => ({
    author: login(c),
    body: clean(str(c, 'body'), GH_COMMENT_MAX),
    at: time(c, 'createdAt')
  }))

/** One `statusCheckRollup` entry: a check run (Actions) or a commit status (other CI). */
export function parseCheck(v: unknown): PrView['checks'][number] {
  let name: string
  let state: CheckState
  let url: string
  if (str(v, '__typename') === 'StatusContext') {
    const s = str(v, 'state')
    state = s === 'SUCCESS' ? 'pass' : s === 'FAILURE' || s === 'ERROR' ? 'fail' : 'pending'
    name = str(v, 'context')
    url = str(v, 'targetUrl')
  } else {
    const c = str(v, 'conclusion')
    state =
      str(v, 'status') !== 'COMPLETED'
        ? 'pending'
        : c === 'SUCCESS'
          ? 'pass'
          : c === 'SKIPPED'
            ? 'skipped'
            : c === 'NEUTRAL' || c === 'STALE'
              ? 'neutral'
              : 'fail'
    name = str(v, 'name')
    url = str(v, 'detailsUrl')
  }
  return { name: line(name, GH_NAME_MAX), state, url: safeUrl(url, false) }
}

function parse(json: string): unknown {
  try {
    return JSON.parse(json) as unknown
  } catch {
    throw new Error('gh’s answer could not be read.')
  }
}

/** `gh pr view --json …` output. Throws on an answer without a number. */
export function parsePrView(json: string): PrView {
  const v = parse(json)
  const number = num(v, 'number')
  if (number === null) throw new Error('gh’s answer has no number.')
  const s = str(v, 'state')
  const state: PrState =
    s === 'MERGED'
      ? 'merged'
      : s === 'CLOSED'
        ? 'closed'
        : obj(v).isDraft === true
          ? 'draft'
          : 'open'
  const m = str(v, 'mergeable')
  return {
    number,
    title: line(str(v, 'title'), GH_TITLE_MAX),
    body: clean(str(v, 'body'), GH_BODY_MAX),
    state,
    url: safeUrl(str(v, 'url'), true) ?? '',
    head: line(str(v, 'headRefName'), GH_NAME_MAX),
    base: line(str(v, 'baseRefName'), GH_NAME_MAX),
    reviewDecision: kebab(str(v, 'reviewDecision')) as PrView['reviewDecision'],
    mergeable: m === 'MERGEABLE' ? 'mergeable' : m === 'CONFLICTING' ? 'conflicting' : null,
    checks: lastRows(obj(v).statusCheckRollup, GH_ROWS_MAX).map(parseCheck),
    reviews: lastRows(obj(v).reviews, GH_ROWS_MAX).map((r) => ({
      author: login(r),
      state: kebab(str(r, 'state')) ?? 'commented',
      body: clean(str(r, 'body'), GH_COMMENT_MAX),
      at: time(r, 'submittedAt')
    })),
    comments: comments(v)
  }
}

/** `gh issue list --json …` output; rows without a number are dropped. */
export function parseIssueList(json: string): IssueRow[] {
  const v = parse(json)
  if (!Array.isArray(v)) throw new Error('gh’s answer is not a list.')
  return v.slice(0, ISSUES_LIMIT).flatMap((r) => {
    const number = num(r, 'number')
    if (number === null) return []
    return [
      {
        number,
        title: line(str(r, 'title'), GH_TITLE_MAX),
        labels: labels(r),
        author: login(r),
        updatedAt: time(r, 'updatedAt'),
        url: safeUrl(str(r, 'url'), true) ?? ''
      }
    ]
  })
}

/** `gh issue view N --json …` output. */
export function parseIssueView(json: string): IssueView {
  const v = parse(json)
  const number = num(v, 'number')
  if (number === null) throw new Error('gh’s answer has no number.')
  return {
    number,
    title: line(str(v, 'title'), GH_TITLE_MAX),
    body: clean(str(v, 'body'), GH_BODY_MAX),
    author: login(v),
    labels: labels(v),
    comments: comments(v),
    url: safeUrl(str(v, 'url'), true) ?? ''
  }
}

/** `owner/repo` of a github.com remote URL, or null for any other host. */
export function githubRepo(remoteUrl: string): string | null {
  const m =
    /^(?:https:\/\/(?:[^@/]+@)?|ssh:\/\/git@|git@)(github\.com|gitlab\.com)[:/]([\w.-]+(?:\/[\w.-]+)+)\/?$/.exec(
      remoteUrl.trim()
    )
  return m && m[1] === 'github.com' ? m[2]!.replace(/\.git$/, '') : null
}

// ---- gh runs ---------------------------------------------------------------------------

const spawnFailed = (err: unknown): boolean => (err as { code?: unknown })?.code === 'ENOENT'
const stderrOf = (err: unknown): string => String((err as { stderr?: unknown })?.stderr ?? '')
const message = (err: unknown): string => (err instanceof Error ? err.message : String(err))

/** gh's error as one line: its last line says what failed. */
function ghError(err: unknown): string {
  if (spawnFailed(err)) return 'gh is not installed.'
  const text = stderrOf(err).trim() ? stderrOf(err) : message(err)
  const lines = text
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
  return (lines[lines.length - 1] ?? 'gh failed').slice(0, 300)
}

/** `--repo=owner/repo` for gh, or the state that says why gh can't be asked. */
async function ghRepo(
  run: GitRunner,
  gh: GitRunner,
  cwd: string
): Promise<{ repo: string } | { gh: GhState }> {
  const remote = await pickRemote(run, cwd)
  if (!remote) throw new Error('This repository has no remote.')
  const repo = githubRepo(await run(['remote', 'get-url', remote], cwd))
  if (!repo) return { gh: 'not-github' }
  try {
    await gh(['auth', 'status', '--hostname', 'github.com'], cwd)
    return { repo: `--repo=${repo}` }
  } catch (err) {
    return { gh: spawnFailed(err) ? 'missing' : 'signed-out' }
  }
}

/** The current branch's pull request (`pr` null when it has none). */
export async function prView(run: GitRunner, gh: GitRunner, cwd: string): Promise<GitPrViewResult> {
  try {
    const branch = await currentBranch(run, cwd)
    if (!branch) return { ok: false, error: 'Not on a branch (detached HEAD).' }
    const r = await ghRepo(run, gh, cwd)
    if ('gh' in r) return { ok: true, gh: r.gh, pr: null }
    let out: string
    try {
      out = await gh(['pr', 'view', r.repo, PR_FIELDS, '--', branch], cwd, { slow: true })
    } catch (err) {
      if (stderrOf(err).includes('no pull requests found'))
        return { ok: true, gh: 'ready', pr: null }
      return { ok: false, error: ghError(err) }
    }
    return { ok: true, gh: 'ready', pr: parsePrView(out) }
  } catch (err) {
    return { ok: false, error: message(err).startsWith('gh’s') ? message(err) : firstLine(err) }
  }
}

/** The repository's open or closed issues, newest activity first, at most ISSUES_LIMIT. */
export async function issueList(
  run: GitRunner,
  gh: GitRunner,
  cwd: string,
  state: 'open' | 'closed'
): Promise<GitIssuesResult> {
  try {
    const r = await ghRepo(run, gh, cwd)
    if ('gh' in r) return { ok: true, gh: r.gh, issues: [] }
    const args = [
      'issue',
      'list',
      r.repo,
      `--state=${state}`,
      `--limit=${ISSUES_LIMIT}`,
      ISSUE_LIST_FIELDS
    ]
    let out: string
    try {
      out = await gh(args, cwd, { slow: true })
    } catch (err) {
      return { ok: false, error: ghError(err) }
    }
    return { ok: true, gh: 'ready', issues: parseIssueList(out) }
  } catch (err) {
    return { ok: false, error: message(err).startsWith('gh’s') ? message(err) : firstLine(err) }
  }
}

/** One issue with its comments. */
export async function issueView(
  run: GitRunner,
  gh: GitRunner,
  cwd: string,
  number: number
): Promise<GitIssueResult> {
  if (!Number.isInteger(number) || number < 1) return { ok: false, error: 'Not an issue number.' }
  try {
    const r = await ghRepo(run, gh, cwd)
    if ('gh' in r)
      return {
        ok: false,
        error:
          r.gh === 'missing'
            ? 'gh is not installed.'
            : r.gh === 'signed-out'
              ? 'gh is not signed in.'
              : 'Issues are read from GitHub remotes only.'
      }
    let out: string
    try {
      out = await gh(['issue', 'view', String(number), r.repo, ISSUE_FIELDS], cwd, { slow: true })
    } catch (err) {
      return { ok: false, error: ghError(err) }
    }
    return { ok: true, issue: parseIssueView(out) }
  } catch (err) {
    return { ok: false, error: message(err).startsWith('gh’s') ? message(err) : firstLine(err) }
  }
}

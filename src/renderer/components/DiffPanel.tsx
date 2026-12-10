// The git diff of the focused pane's folder, beside the grid: what the agent changed since
// the last commit, file by file; it refreshes when the change count moves. A file can be left
// out of the commit, or its changes thrown away (after a confirm). The Changes tab also shows,
// read-only, the chat's last turn (its checkpoints), the whole branch against the remote's
// default branch, or a commit picked in History; unified or split. History shows the commits as
// a graph (a page at a time) and opens any commit's diff. Pull request and Issues read GitHub
// through gh (GitReview.tsx). Its footer commits, pulls, pushes and makes a pull request
// (through gh, in a small form; else it opens the compare page), each only on a click; push /
// pull request (they leave this machine) and a pull over uncommitted changes after a confirm.
import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { DIFF_WIDTH_DEFAULT, DIFF_WIDTH_MAX, DIFF_WIDTH_MIN } from '@shared/types'
import {
  PR_TITLE_MAX,
  type DiffSourceKind,
  type GhState,
  type GitChange,
  type GitCommit,
  type GitDiffResult,
  type GitShowResult,
  type GitSourceDiffResult,
  type PrDraft
} from '@shared/ipc-contract'
import { useActions, useApp, useServices, usePref } from '../app/services'
import { findPane, type GitAsk } from '../app/store'
import { SHORTCUT_HINT } from '../app/shortcuts'
import {
  fileStartsOpen,
  lineNumbers,
  parsePatch,
  sameDiff,
  splitRows,
  type DiffFile
} from '../lib/diff'
import { activityInterval } from '@shared/background-activity'
import { layoutGraph, refLabels, type GraphRow } from '../lib/commit-graph'
import { ago, clockOpts } from '../lib/time'
import { useAnswer } from '../lib/use-answer'
import { EdgeResizer } from './EdgeResizer'
import { IssuesTab, PullRequestTab } from './GitReview'
import { Select } from './Select'
import { IconBranch, IconChevron, IconClose, IconRestart, IconRewind, IconTrash } from './icons'

/** A line number: drawn by CSS, so selecting the code never copies it. */
function LineNo({ n }: { n: number | null }) {
  return <span className="dl-no" data-n={n ?? ''} aria-hidden="true" />
}

/** Old on the left, new on the right; a run of changes lines up row by row (lib/diff.ts). */
function SplitBody({ lines, style }: { lines: DiffFile['lines']; style: CSSProperties }) {
  const rows = useMemo(() => splitRows(lines), [lines])
  return (
    <div className="df-body df-split" style={style}>
      {rows.map((r, i) =>
        r.kind !== 'pair' ? (
          <div key={i} className={`dl dl-${r.kind}`}>
            {r.text}
          </div>
        ) : (
          <div key={i} className="df-pair">
            <div className={r.left?.changed ? 'dl dl-del' : r.left ? 'dl' : 'dl dl-gap'}>
              <LineNo n={r.left?.n ?? null} />
              {r.left?.text}
            </div>
            <div className={r.right?.changed ? 'dl dl-add' : r.right ? 'dl' : 'dl dl-gap'}>
              <LineNo n={r.right?.n ?? null} />
              {r.right?.text}
            </div>
          </div>
        )
      )}
    </div>
  )
}

function UnifiedBody({ lines, style }: { lines: DiffFile['lines']; style: CSSProperties }) {
  const nos = lineNumbers(lines)
  return (
    <pre className="df-body" style={style}>
      {lines.map((l, i) =>
        l.kind === 'hunk' || l.kind === 'meta' ? (
          <div key={i} className={`dl dl-${l.kind}`}>
            {l.text}
          </div>
        ) : (
          <div key={i} className={`dl dl-${l.kind}`}>
            <LineNo n={nos[i]!.old} />
            <LineNo n={nos[i]!.new} />
            {`${l.kind === 'add' ? '+' : l.kind === 'del' ? '-' : ' '}${l.text}`}
          </div>
        )
      )}
    </pre>
  )
}

export function FileDiff({
  file,
  initiallyOpen = true,
  before,
  after,
  below
}: {
  file: DiffFile
  initiallyOpen?: boolean
  /** Around the name: the include checkbox, the discard button and its confirm (Changes only). */
  before?: ReactNode
  after?: ReactNode
  below?: ReactNode
}) {
  const [open, setOpen] = useState(initiallyOpen)
  const split = usePref('diffLayout') === 'split'
  const name = file.path.split('/').pop() ?? file.path
  const dir = file.path.slice(0, file.path.length - name.length)
  // Wide enough for the file's last line number, the same on every line.
  const style = useMemo(() => {
    const last = lineNumbers(file.lines).reduce((n, l) => Math.max(n, l.old ?? 0, l.new ?? 0), 0)
    return { '--dl-ch': `${String(last).length}ch` } as CSSProperties
  }, [file.lines])
  const Body = split ? SplitBody : UnifiedBody
  return (
    <div className="df">
      <div className="df-top">
        {before}
        <button className="df-hd" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
          <IconChevron small className={`df-chev${open ? ' open' : ''}`} />
          <span
            className="df-name"
            title={file.oldPath ? `${file.oldPath} → ${file.path}` : file.path}
          >
            {dir ? <span className="df-dir">{dir}</span> : null}
            {name}
          </span>
          {file.status !== 'modified' ? <span className="df-tag">{file.status}</span> : null}
          <span className="df-n">
            <span className="add">+{file.added}</span> <span className="del">−{file.removed}</span>
          </span>
        </button>
        {after}
      </div>
      {below}
      {open ? (
        file.binary ? (
          <div className="df-note">Binary file</div>
        ) : (
          <Body lines={file.lines} style={style} />
        )
      ) : null}
    </div>
  )
}

/** Whether the next commit takes the file. */
function Include({
  path,
  on,
  onChange
}: {
  path: string
  on: boolean
  onChange: (on: boolean) => void
}) {
  return (
    <input
      type="checkbox"
      className="df-inc"
      checked={on}
      aria-label={`Include ${path} in the commit`}
      title={on ? 'In the next commit' : 'Left out of the next commit'}
      onChange={(e) => onChange(e.target.checked)}
    />
  )
}

/** A discard deletes the file when the last commit does not have it. */
const isNew = (c: GitChange): boolean => c.status === '?' || c.status === 'A'
/** Folders (a nested repository, a submodule) and conflicts are not one click's work. */
const canDiscard = (c: GitChange): boolean => c.stamp !== 'dir' && c.status !== 'U'

/** Names the file before its changes go; a refusal stays here to be read. */
function DiscardAsk({
  paneId,
  change,
  onClose,
  onDone
}: {
  paneId: string
  change: GitChange
  onClose: () => void
  onDone: () => void
}) {
  const { api } = useServices()
  const hidden = usePref('diffIgnoreWhitespace')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const discard = async (): Promise<void> => {
    setBusy(true)
    const r = await api.git.discard(paneId, change.path, change.stamp)
    setBusy(false)
    if (r.ok) onDone()
    else setError(r.error)
  }
  return (
    <div
      className="dp-ask df-ask"
      role="alert"
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.stopPropagation()
          onClose()
        }
      }}
    >
      <span className={error ? 'err' : undefined}>
        {error ??
          (isNew(change)
            ? `Delete ${change.path}? It is in no commit, so it cannot be brought back.`
            : `Discard the changes in ${change.path}${hidden ? ', hidden whitespace changes too' : ''}? This cannot be undone.`)}
      </span>
      {/* Answers that say what happens: keep or lose the changes, not Cancel/OK. */}
      <button className="btn gh sm" autoFocus onClick={onClose}>
        {error ? 'Close' : isNew(change) ? 'Keep file' : 'Keep changes'}
      </button>
      {error ? null : (
        <button className="btn dng sm" disabled={busy} onClick={() => void discard()}>
          {isNew(change) ? 'Delete file' : 'Discard changes'}
        </button>
      )}
    </div>
  )
}

type GitAction = 'commit' | 'push' | 'pull' | 'pr'
type Asked = Exclude<GitAction, 'commit'>

const CONFIRM: Record<Asked, (branch: string, changed: number) => string> = {
  push: (b) => `Push ${b} to its remote?`,
  pull: (b, n) =>
    n
      ? `${n} uncommitted ${n === 1 ? 'change' : 'changes'} in this folder. Pull ${b} anyway? git stops if they are in the way.`
      : `Pull ${b} from its remote?`,
  pr: (b) => `Open a pull request page for ${b} in your browser?`
}
const CONFIRM_BUTTON: Record<Asked, string> = { push: 'Push', pull: 'Pull', pr: 'Open' }

/** Why the compare page opens instead of the form (GitLab and others: no note, as before). */
const GH_NOTE: Partial<Record<GhState, string>> = {
  missing: 'gh isn’t installed, so this opens the compare page instead.',
  'signed-out':
    'gh isn’t signed in (gh auth status failed), so this opens the compare page instead.'
}

/** Pull requests made in the app this session, by folder and branch: the button then views it. */
const prUrls = new Map<string, string>()
const prKey = (cwd: string, branch: string): string => `${cwd}\n${branch}`

interface PrForm {
  title: string
  body: string
  base: string
  draft: boolean
}

/** Commit / pull / push / pull request for the focused pane's repository. */
function GitActions({
  paneId,
  branch,
  changed,
  files,
  ahead,
  behind
}: {
  paneId: string
  branch: string | null
  changed: number
  /** The files to commit; null: everything. */
  files: string[] | null
  ahead: number
  behind: number
}) {
  const { api, store } = useServices()
  const actions = useActions()
  const [message, setMessage] = useState('')
  const [asking, setAsking] = useState<Asked | null>(null)
  const confirmPush = usePref('confirmPush')
  const [busy, setBusy] = useState<GitAction | null>(null)
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null)
  const msgRef = useRef<HTMLTextAreaElement>(null)
  // Pull request through gh: the form's draft, the fallback's note, the link once made.
  const cwd = useApp((s) => findPane(s.config, paneId)?.pane.cwd ?? null)
  const [pr, setPr] = useState<{ draft: PrDraft; form: PrForm } | null>(null)
  const [note, setNote] = useState<string | null>(null)
  const [made, setMade] = useState<{ url: string; existed: boolean } | null>(null)
  const [copied, setCopied] = useState(false)
  const madeUrl = cwd && branch ? prUrls.get(prKey(cwd, branch)) : undefined
  const form = pr && pr.draft.branch === branch ? pr.form : null
  const setForm = (patch: Partial<PrForm>): void =>
    setPr((p) => (p ? { ...p, form: { ...p.form, ...patch } } : p))
  const canCommit = !!changed && files?.length !== 0
  // Commit / pull / push from the top bar's Git menu (#162): the same as these buttons, once per
  // ask; a pull or push waits for its confirm here, so the menu never sends anything by itself.
  const ask = useApp((s) => (s.gitAsk?.paneId === paneId ? s.gitAsk : null))
  const [taken, setTaken] = useState<GitAsk | null>(null)
  if (ask && ask.id !== taken?.id) {
    setTaken(ask)
    if (ask.what !== 'commit') setAsking(ask.what)
  }

  const run = async (what: GitAction): Promise<void> => {
    setAsking(null)
    setBusy(what)
    setResult(null)
    const r =
      what === 'commit'
        ? await api.git.commit(paneId, message, files)
        : what === 'push'
          ? await api.git.push(paneId)
          : what === 'pull'
            ? await api.git.pull(paneId)
            : await api.git.openPullRequest(paneId)
    setBusy(null)
    setNote(null)
    setResult(r.ok ? { ok: true, text: r.detail } : { ok: false, text: r.error })
    if (r.ok && what === 'commit') setMessage('')
    void actions.refreshGit()
  }

  /** The form when gh can make the pull request; else today's compare page, saying why. */
  const startPr = async (): Promise<void> => {
    setResult(null)
    setMade(null)
    setBusy('pr')
    const r = await api.git.prDraft(paneId)
    setBusy(null)
    if (!r.ok) return setResult({ ok: false, text: r.error })
    const { draft } = r
    if (draft.gh === 'ready') {
      const form = { title: draft.title, body: draft.body, base: draft.base, draft: false }
      return setPr({ draft, form })
    }
    setNote(GH_NOTE[draft.gh] ?? null)
    setAsking('pr')
  }
  const createPr = async (f: PrForm): Promise<void> => {
    setBusy('pr')
    setResult(null)
    const r = await api.git.createPullRequest({ paneId, ...f })
    setBusy(null)
    if (!r.ok) return setResult({ ok: false, text: r.error })
    if (cwd && branch) prUrls.set(prKey(cwd, branch), r.url)
    setPr(null)
    setCopied(false)
    setMade({ url: r.url, existed: r.existed })
    void actions.refreshGit()
  }
  const copy = (url: string): void => {
    void navigator.clipboard.writeText(url).then(
      () => setCopied(true),
      () => undefined
    )
  }
  useEffect(() => {
    if (!taken) return
    store.getState().takeGitAsk(taken.id)
    if (taken.what === 'commit') msgRef.current?.focus()
  }, [store, taken])

  return (
    <div className="dp-ft">
      <textarea
        ref={msgRef}
        className="inpt dp-msg"
        placeholder={changed ? 'Commit message' : 'Nothing to commit'}
        aria-label="Commit message"
        value={message}
        disabled={!changed || !!busy}
        rows={2}
        onChange={(e) => setMessage(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && canCommit && message.trim()) {
            e.preventDefault()
            void run('commit')
          }
        }}
      />
      {form && pr ? (
        <form
          className="dp-pr"
          aria-label="New pull request"
          onSubmit={(e) => {
            e.preventDefault()
            void createPr(form)
          }}
          onKeyDown={(e) => {
            if (e.key === 'Escape' && !e.defaultPrevented) setPr(null)
          }}
        >
          <input
            className="inpt"
            aria-label="Pull request title"
            placeholder="Title"
            value={form.title}
            maxLength={PR_TITLE_MAX}
            disabled={!!busy}
            autoFocus
            onChange={(e) => setForm({ title: e.target.value })}
          />
          <textarea
            className="inpt dp-msg"
            aria-label="Pull request description"
            placeholder="Description"
            rows={4}
            value={form.body}
            disabled={!!busy}
            onChange={(e) => setForm({ body: e.target.value })}
          />
          <div className="dp-acts">
            {pr.draft.bases.length ? (
              <Select
                label="Base branch"
                value={form.base}
                options={pr.draft.bases.map((b) => ({ value: b, label: `into ${b}` }))}
                onChange={(base) => setForm({ base })}
                disabled={!!busy}
              />
            ) : (
              <span className="hint">The remote has no branch to merge into.</span>
            )}
            <label className="dp-pr-draft">
              <input
                type="checkbox"
                checked={form.draft}
                disabled={!!busy}
                onChange={(e) => setForm({ draft: e.target.checked })}
              />
              Draft
            </label>
            <span className="dp-sp" />
            <button type="button" className="btn gh sm" onClick={() => setPr(null)}>
              Cancel
            </button>
            <button
              type="submit"
              className="btn pri sm"
              disabled={!form.title.trim() || !pr.draft.bases.includes(form.base) || !!busy}
              title="Pushes the branch if needed, then runs gh pr create"
            >
              {busy === 'pr' ? 'Creating…' : 'Create'}
            </button>
          </div>
        </form>
      ) : asking && branch ? (
        <div className="dp-ask" role="alert">
          <span>
            {asking === 'pr' && note ? (
              <>
                {note}
                <br />
              </>
            ) : null}
            {CONFIRM[asking](branch, changed)}
          </span>
          <button
            className="btn gh sm"
            onClick={() => {
              setAsking(null)
              setNote(null)
            }}
          >
            Cancel
          </button>
          <button className="btn pri sm" onClick={() => void run(asking)}>
            {CONFIRM_BUTTON[asking]}
          </button>
        </div>
      ) : (
        <div className="dp-acts">
          <button
            className="btn pri sm"
            disabled={!canCommit || !message.trim() || !!busy}
            onClick={() => void run('commit')}
            title={
              files
                ? 'Commit only the checked files (Ctrl+Enter)'
                : 'Stage every change and commit (Ctrl+Enter)'
            }
          >
            {busy === 'commit'
              ? 'Committing…'
              : files
                ? `Commit ${files.length} ${files.length === 1 ? 'file' : 'files'}`
                : `Commit all${changed ? ` (${changed})` : ''}`}
          </button>
          <button
            className="btn sm"
            disabled={!branch || !!busy}
            onClick={() => (changed ? setAsking('pull') : void run('pull'))}
            title={behind ? `${behind} commits to pull (as of the last fetch)` : 'Fetch and pull'}
          >
            {busy === 'pull' ? 'Pulling…' : `Pull${behind ? ` (${behind})` : ''}`}
          </button>
          <button
            className="btn sm"
            disabled={!branch || !!busy}
            onClick={() => (confirmPush ? setAsking('push') : void run('push'))}
            title={ahead ? `${ahead} commits not pushed` : 'Push the branch'}
          >
            {busy === 'push' ? 'Pushing…' : `Push${ahead ? ` (${ahead})` : ''}`}
          </button>
          <button
            className="btn sm"
            disabled={!branch || !!busy}
            onClick={() => (madeUrl ? void api.shell.openExternal(madeUrl) : void startPr())}
            title={madeUrl ? `Open ${madeUrl}` : undefined}
          >
            {madeUrl ? 'View pull request' : busy === 'pr' ? 'Checking…' : 'Pull request'}
          </button>
        </div>
      )}
      {made && !form && madeUrl === made.url ? (
        <div className="dp-pr-ok" role="status">
          <span className="hint">
            {made.existed ? 'Already open: ' : 'Pull request: '}
            <a
              href={made.url}
              onClick={(e) => {
                e.preventDefault()
                void api.shell.openExternal(made.url)
              }}
            >
              {made.url.replace(/^https:\/\/(?:www\.)?github\.com\//, '')}
            </a>
          </span>
          <button className="btn sm" onClick={() => void api.shell.openExternal(made.url)}>
            Open
          </button>
          <button className="btn gh sm" onClick={() => copy(made.url)}>
            {copied ? 'Copied' : 'Copy link'}
          </button>
        </div>
      ) : null}
      {result ? (
        <div className={`hint${result.ok ? '' : ' err'}`} role="status">
          {result.text}
        </div>
      ) : null}
    </div>
  )
}

const LANE = 14
const ROW = 46
const MID = ROW / 2
const LANE_COLORS = [
  'var(--acc)',
  'var(--ok)',
  'var(--warn)',
  'var(--acct)',
  'var(--mu)',
  'var(--fa)'
]
const laneX = (i: number): number => i * LANE + LANE / 2
const laneColor = (i: number): string => LANE_COLORS[i % LANE_COLORS.length]!

/** One line of the graph inside a row half: straight down, or a curve to another lane. */
function edgePath(from: number, to: number, y1: number, y2: number): string {
  const x1 = laneX(from)
  const x2 = laneX(to)
  if (x1 === x2) return `M${x1} ${y1}V${y2}`
  const ym = (y1 + y2) / 2
  return `M${x1} ${y1}C${x1} ${ym} ${x2} ${ym} ${x2} ${y2}`
}

function GraphCell({ row, width, merge }: { row: GraphRow; width: number; merge: boolean }) {
  return (
    <svg className="gh-g" width={width * LANE} height={ROW} aria-hidden="true">
      {row.top.map((e, i) => (
        <path key={`t${i}`} d={edgePath(e.from, e.to, 0, MID)} stroke={laneColor(e.color)} />
      ))}
      {row.bottom.map((e, i) => (
        <path key={`b${i}`} d={edgePath(e.from, e.to, MID, ROW)} stroke={laneColor(e.color)} />
      ))}
      <circle
        cx={laneX(row.col)}
        cy={MID}
        r={merge ? 3.5 : 4.5}
        fill={merge ? 'var(--bg)' : laneColor(row.color)}
        stroke={laneColor(row.color)}
        strokeWidth={2}
      />
    </svg>
  )
}

/** Straight lanes beside an opened commit's files, so the graph reads through it. */
function GraphThrough({ row, width }: { row: GraphRow; width: number }) {
  const lanes = [...new Set(row.bottom.map((e) => e.to))]
  return (
    <svg
      className="gh-through"
      width={width * LANE}
      viewBox={`0 0 ${width * LANE} 1`}
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      {lanes.map((l) => {
        const e = row.bottom.find((x) => x.to === l)!
        return (
          <path
            key={l}
            d={`M${laneX(l)} 0V1`}
            stroke={laneColor(e.color)}
            vectorEffect="non-scaling-stroke"
          />
        )
      })}
    </svg>
  )
}

function CommitFiles({ paneId, sha }: { paneId: string; sha: string }) {
  const { api } = useServices()
  const collapsed = usePref('diffCollapsed')
  const [r, setR] = useState<GitShowResult | null>(null)
  useEffect(() => {
    let live = true
    void api.git.show(paneId, sha).then((x) => live && setR(x))
    return () => {
      live = false
    }
  }, [api, paneId, sha])
  const files = useMemo(() => (r?.ok ? parsePatch(r.patch) : []), [r])
  if (!r) return <div className="dp-empty">Loading…</div>
  if (!r.ok) return <div className="dp-empty">{r.error}</div>
  if (!files.length) return <div className="dp-empty">No file changes in this commit.</div>
  return (
    <div className="gh-files">
      {files.map((f) => (
        <FileDiff
          key={f.path}
          file={f}
          initiallyOpen={fileStartsOpen('commit', files.length, collapsed)}
        />
      ))}
      {r.truncated ? (
        <div className="dp-empty">Too large; only the first part is shown.</div>
      ) : null}
    </div>
  )
}

/** What the Changes tab shows: today's uncommitted files, or one of the read-only sources. */
type SourceKind = 'uncommitted' | DiffSourceKind | 'commit'
const SOURCES: SourceKind[] = ['uncommitted', 'turn', 'branch', 'commit']
const SOURCE_LABEL: Record<SourceKind, string> = {
  uncommitted: 'Uncommitted',
  turn: 'Last turn',
  branch: 'Branch',
  commit: 'Commit'
}
const SOURCE_TITLE: Record<SourceKind, string> = {
  uncommitted: 'Changes since the last commit; choose files and commit them',
  turn: 'What the chat’s last turn changed (from its checkpoints)',
  branch: 'Everything on this branch since it left the remote’s default branch',
  commit: 'A commit picked in History (View changes)'
}

interface Picked {
  sha: string
  subject: string
}

/**
 * Last turn / Branch / a commit, read-only. `stamp` changes when the folder's changes or the
 * chat's state move (or on Refresh), and the diff is asked again.
 */
function SourceView({
  paneId,
  kind,
  commit,
  stamp
}: {
  paneId: string
  kind: Exclude<SourceKind, 'uncommitted'>
  commit: Picked | null
  stamp: string
}) {
  const { api } = useServices()
  const collapsed = usePref('diffCollapsed')
  const key = kind === 'commit' ? `${paneId}:${commit?.sha}:${stamp}` : `${paneId}:${kind}:${stamp}`
  const got = useAnswer<GitSourceDiffResult | GitShowResult | null>(key, () =>
    kind === 'commit'
      ? commit
        ? api.git.show(paneId, commit.sha)
        : Promise.resolve(null)
      : api.git.sourceDiff(paneId, kind)
  )
  const r = got?.r
  const files = useMemo(() => (r?.ok ? parsePatch(r.patch) : []), [r])
  if (kind === 'commit' && !commit)
    return <div className="dp-empty">Open a commit in History and choose View changes.</div>
  if (!r) return <div className="dp-empty">Loading…</div>
  if (!r.ok) return <div className="dp-empty">{r.error}</div>
  const added = files.reduce((n, f) => n + f.added, 0)
  const removed = files.reduce((n, f) => n + f.removed, 0)
  let what: string
  if (kind === 'commit') what = `${commit!.sha.slice(0, 7)} · ${commit!.subject}`
  else if (kind === 'branch' && 'base' in r) what = `Since ${r.base}, committed and uncommitted`
  else if ('base' in r)
    what = `Turn of ${r.at ? new Date(r.at * 1000).toLocaleTimeString(undefined, clockOpts()) : 'this chat'}${r.live ? ' · still running, against the files now' : ''}`
  else what = ''
  const none =
    kind === 'turn'
      ? 'This turn changed no files.'
      : kind === 'branch'
        ? 'No changes on this branch.'
        : 'No file changes in this commit.'
  return (
    <>
      <div className="dp-what">
        <span className="dp-what-t" title={what}>
          {what}
        </span>
        {files.length ? (
          <span className="df-n">
            <span className="add">+{added}</span> <span className="del">−{removed}</span>
          </span>
        ) : null}
      </div>
      {files.length ? (
        files.map((f) => (
          <FileDiff
            key={f.path}
            file={f}
            initiallyOpen={fileStartsOpen('source', files.length, collapsed)}
          />
        ))
      ) : (
        <div className="dp-empty">{none}</div>
      )}
      {kind === 'branch' && files.length ? (
        <div className="hint dp-foot-note">
          New files git doesn’t track yet are under Uncommitted.
        </div>
      ) : null}
      {r.truncated ? (
        <div className="dp-empty">The diff is too large; only the first part is shown.</div>
      ) : null}
    </>
  )
}

/** The commit graph: every branch and tag, newest first, a page at a time. */
function History({
  paneId,
  reload,
  onView
}: {
  paneId: string
  reload: string
  /** View changes: the commit's diff in the Changes tab. */
  onView: (c: Picked) => void
}) {
  const { api } = useServices()
  const [commits, setCommits] = useState<GitCommit[] | null>(null)
  const [more, setMore] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [loadingMore, setLoadingMore] = useState(false)
  const [open, setOpen] = useState<string | null>(null)
  // "3h ago" is relative to when the page loaded.
  const [now, setNow] = useState(0)

  useEffect(() => {
    let live = true
    void api.git.log(paneId, 0).then((r) => {
      if (!live) return
      if (r.ok) {
        setCommits(r.commits)
        setMore(r.more)
        setError(null)
        setNow(Date.now())
      } else setError(r.error)
    })
    return () => {
      live = false
    }
  }, [api, paneId, reload])

  const rows = useMemo(() => layoutGraph(commits ?? []), [commits])
  const width = rows.reduce((w, r) => Math.max(w, r.width), 1)

  const loadMore = async (): Promise<void> => {
    if (!commits) return
    setLoadingMore(true)
    const r = await api.git.log(paneId, commits.length)
    setLoadingMore(false)
    if (r.ok) {
      setCommits([...commits, ...r.commits])
      setMore(r.more)
    } else setError(r.error)
  }

  if (error) return <div className="dp-empty">{error}</div>
  if (!commits) return <div className="dp-empty">Loading…</div>
  if (!commits.length) return <div className="dp-empty">No commits yet.</div>
  return (
    <ol className="gh" aria-label="Commit history">
      {commits.map((c, i) => {
        const row = rows[i]!
        const on = open === c.sha
        return (
          <li key={c.sha} className={`gh-row${on ? ' on' : ''}`}>
            <div className="gh-line">
              <GraphCell row={row} width={width} merge={c.parents.length > 1} />
              <button
                className="gh-main"
                aria-expanded={on}
                title={`${c.sha.slice(0, 10)} · ${new Date(c.time).toLocaleString(undefined, clockOpts())}`}
                onClick={() => setOpen(on ? null : c.sha)}
              >
                <span className="gh-subj">
                  {refLabels(c.refs).map((r) => (
                    <span key={r.text} className={`gh-ref ${r.kind}`}>
                      {r.text}
                    </span>
                  ))}
                  <span className="gh-text">{c.subject}</span>
                </span>
                <span className="gh-meta">
                  <span className="mono">{c.sha.slice(0, 7)}</span> · {c.author} ·{' '}
                  {ago(c.time, now)}
                </span>
              </button>
              {on ? (
                <button
                  className="btn gh sm gh-view"
                  title="Show this commit in the Changes tab"
                  onClick={() => onView({ sha: c.sha, subject: c.subject })}
                >
                  View changes
                </button>
              ) : null}
            </div>
            {on ? (
              <div className="gh-open">
                <GraphThrough row={row} width={width} />
                <CommitFiles paneId={paneId} sha={c.sha} />
              </div>
            ) : null}
          </li>
        )
      })}
      {more ? (
        <li className="gh-more">
          <button className="btn sm" disabled={loadingMore} onClick={() => void loadMore()}>
            {loadingMore ? 'Loading…' : 'Load more'}
          </button>
        </li>
      ) : null}
    </ol>
  )
}

/** How often an open Changes panel looks for new edits; the same pace as the git poll
 * (scaled by Settings → Background activity). */
const DIFF_POLL_MS = 5000

type Tab = 'changes' | 'history' | 'pr' | 'issues'
const TABS: { id: Tab; label: string; title?: string }[] = [
  { id: 'changes', label: 'Changes' },
  { id: 'history', label: 'History' },
  { id: 'pr', label: 'PR', title: 'Pull request (through gh)' },
  { id: 'issues', label: 'Issues', title: 'Issues (through gh)' }
]

export function DiffPanel() {
  const { api, store } = useServices()
  const actions = useActions()
  const paneId = useApp((s) => s.focusedPaneId)
  const pane = useApp((s) => (s.focusedPaneId ? findPane(s.config, s.focusedPaneId)?.pane : null))
  const git = useApp((s) => (s.focusedPaneId ? s.git[s.focusedPaneId] : undefined))
  // A turn starting or ending moves Last turn even when the changed-file count stays.
  const status = useApp((s) => (s.focusedPaneId ? s.runtime[s.focusedPaneId]?.status : undefined))
  const width = useApp((s) => s.config.settings.diffWidth)
  const split = usePref('diffLayout') === 'split'
  const collapsed = usePref('diffCollapsed')
  const activity = usePref('activity')
  const panelRef = useRef<HTMLElement>(null)
  const [nonce, setNonce] = useState(0)
  const [tab, setTab] = useState<Tab>('changes')
  // The Changes tab's source and the commit History picked, both for one pane only.
  const [source, setSource] = useState<{
    paneId: string
    kind: SourceKind
    commit: Picked | null
  } | null>(null)
  const mine = source && source.paneId === paneId ? source : null
  const kind: SourceKind = mine?.kind ?? 'uncommitted'
  const commitPick = mine?.commit ?? null
  const pick = (k: SourceKind, commit = commitPick): void => {
    if (paneId) setSource({ paneId, kind: k, commit })
  }
  // A chat's "View diff" (turn files) asks for its last turn, once per ask.
  const sourceAsk = useApp((s) => s.diffSourceAsk)
  const [takenSource, setTakenSource] = useState<number | null>(null)
  if (sourceAsk && sourceAsk.id !== takenSource) {
    setTakenSource(sourceAsk.id)
    setSource({
      paneId: sourceAsk.paneId,
      kind: sourceAsk.source,
      commit: sourceAsk.paneId === paneId ? commitPick : null
    })
    setTab('changes')
  }
  useEffect(() => {
    if (takenSource !== null) store.getState().takeDiffSourceAsk(takenSource)
  }, [store, takenSource])
  // Each fetch is stamped with what it was for; a stale stamp means a newer one is loading.
  const stamp = `${paneId}:${nonce}:${git?.changed}:${git?.branch}`
  const [loaded, setLoaded] = useState<{
    paneId: string
    stamp: string
    result: GitDiffResult
  } | null>(null)
  const loading = loaded?.stamp !== stamp

  // Refetch when the pane changes, git reports a different set of changes, or on Refresh.
  useEffect(() => {
    if (!paneId) return
    let live = true
    void api.git.diff(paneId).then((result) => {
      if (live) setLoaded({ paneId, stamp, result })
    })
    return () => {
      live = false
    }
  }, [api, paneId, stamp])
  // More edits to a file already changed leave git's status as it was (#139): while the panel
  // is open the diff is fetched again each poll, and replaces the shown one only if it differs.
  useEffect(() => {
    if (!paneId) return
    let busy = false
    const t = setInterval(
      () => {
        if (busy || document.hidden) return
        busy = true
        void api.git.diff(paneId).then((result) => {
          busy = false
          setLoaded((cur) =>
            cur?.stamp === stamp && !sameDiff(cur.result, result) ? { ...cur, result } : cur
          )
        })
      },
      activityInterval(activity, DIFF_POLL_MS)
    )
    return () => clearInterval(t)
  }, [api, paneId, stamp, activity])
  // Never another pane's files: they are committed and discarded by path.
  const result = loaded && loaded.paneId === paneId ? loaded.result : null

  const files = useMemo(() => (result?.ok ? parsePatch(result.patch) : []), [result])
  const added = files.reduce((n, f) => n + f.added, 0)
  const removed = files.reduce((n, f) => n + f.removed, 0)
  // Files left out of the commit, and the one asked about, are this pane's.
  const [out, setOut] = useState<{ paneId: string; paths: ReadonlySet<string> } | null>(null)
  const left = out && out.paneId === paneId ? out.paths : null
  const [asking, setAsking] = useState<{ paneId: string; change: GitChange } | null>(null)
  const remote = useApp((s) =>
    s.focusedPaneId ? !!findPane(s.config, s.focusedPaneId)?.ws.machineId : false
  )
  const changes = result?.ok ? result.changes : []
  const byPath = new Map(changes.map((c) => [c.path, c]))
  const shown = new Set(files.map((f) => f.path))
  const picked = changes.filter((c) => !left?.has(c.path))
  // No list while something is left out: nothing to commit, rather than everything.
  const commit =
    !left?.size || (changes.length > 0 && picked.length === changes.length)
      ? null
      : picked.map((c) => c.path)
  const include = (path: string, on: boolean): void => {
    if (!paneId) return
    const paths = new Set(left)
    if (on) paths.delete(path)
    else paths.add(path)
    setOut({ paneId, paths })
  }
  const checkbox = (c: GitChange): ReactNode =>
    remote ? null : (
      <Include path={c.path} on={!left?.has(c.path)} onChange={(on) => include(c.path, on)} />
    )
  const discardButton = (c: GitChange): ReactNode =>
    paneId && !remote && canDiscard(c) ? (
      <button
        className="icon-btn sm df-x"
        aria-label={`Discard changes in ${c.path}`}
        title={isNew(c) ? 'Delete file' : 'Discard changes'}
        onClick={() => setAsking({ paneId, change: c })}
      >
        {isNew(c) ? <IconTrash small /> : <IconRewind small />}
      </button>
    ) : null
  const ask = (c: GitChange): ReactNode =>
    asking && asking.paneId === paneId && asking.change.path === c.path ? (
      <DiscardAsk
        paneId={asking.paneId}
        change={asking.change}
        onClose={() => setAsking(null)}
        onDone={() => {
          setAsking(null)
          setNonce((n) => n + 1)
          void actions.refreshGit()
        }}
      />
    ) : null
  /** Changed files with no diff to show: untracked, or past the cut of a huge diff. */
  const plain = (title: string, list: GitChange[]): ReactNode =>
    list.length ? (
      <div className="df">
        <div className="df-hd static">
          <span className="df-name">{title}</span>
          <span className="df-n">{list.length}</span>
        </div>
        <ul className="df-list">
          {list.map((c) => (
            <li key={c.path}>
              <div className="df-top">
                {checkbox(c)}
                <span className="df-path" title={c.path}>
                  {c.path}
                </span>
                {discardButton(c)}
              </div>
              {ask(c)}
            </li>
          ))}
        </ul>
      </div>
    ) : null
  const untracked = changes.filter((c) => c.status === '?')
  // The pane whose repository the tabs read; null shows `body` (no pane, not a repository).
  const repo = pane && paneId && git?.repo !== false ? paneId : null

  let body: ReactNode
  if (!pane) body = <div className="dp-empty">Focus a pane to see its changes.</div>
  else if (git && !git.repo)
    body = <div className="dp-empty">{pane.title} is not in a git repository.</div>
  else if (!result) body = <div className="dp-empty">Loading…</div>
  else if (!result.ok) body = <div className="dp-empty">{result.error}</div>
  else if (files.length === 0 && changes.length === 0)
    body = <div className="dp-empty">No changes since the last commit.</div>
  else
    body = (
      <>
        {files.map((f) => {
          const c = byPath.get(f.path)
          return (
            <FileDiff
              key={f.path}
              file={f}
              initiallyOpen={fileStartsOpen('uncommitted', files.length, collapsed)}
              before={c ? checkbox(c) : null}
              after={c ? discardButton(c) : null}
              below={c ? ask(c) : null}
            />
          )
        })}
        {plain(
          'Not shown',
          changes.filter((c) => c.status !== '?' && !shown.has(c.path))
        )}
        {plain('Untracked', untracked)}
        {result.truncated ? (
          <div className="dp-empty">The diff is too large; only the first part is shown.</div>
        ) : null}
      </>
    )

  return (
    <aside
      className="dp"
      aria-label="Changes"
      ref={panelRef}
      style={{ '--dp-width': `${width}px` } as CSSProperties}
    >
      <EdgeResizer
        target={panelRef}
        cssVar="--dp-w"
        edge="left"
        min={DIFF_WIDTH_MIN}
        max={DIFF_WIDTH_MAX}
        label="Resize changes panel"
        className="dp-resize"
        onCommit={(w) => actions.updateSettings({ diffWidth: w })}
        onReset={() => actions.updateSettings({ diffWidth: DIFF_WIDTH_DEFAULT })}
      />
      <div className="dp-hd">
        <div className="seg dp-tabs" role="tablist" aria-label="Changes panel">
          {TABS.map((t) => (
            <button
              key={t.id}
              role="tab"
              aria-selected={tab === t.id}
              aria-label={t.title?.replace(/ \(.*\)$/, '')}
              title={t.title}
              className={`seg-btn${tab === t.id ? ' on' : ''}`}
              onClick={() => setTab(t.id)}
            >
              {t.label}
            </button>
          ))}
        </div>
        {git?.branch ? (
          <button
            className="dp-branch"
            title={`${git.branch}: switch branch`}
            aria-label={`Branch ${git.branch}. Switch branch`}
            disabled={!paneId}
            onClick={(e) => {
              if (!paneId) return
              const r = e.currentTarget.getBoundingClientRect()
              actions.openModal({ kind: 'branches', paneId, at: { x: r.left, y: r.bottom + 4 } })
            }}
          >
            <IconBranch small />
            <span className="dp-branch-t">{git.branch}</span>
          </button>
        ) : null}
        {files.length && tab === 'changes' && kind === 'uncommitted' ? (
          <span className="df-n">
            <span className="add">+{added}</span> <span className="del">−{removed}</span>
          </span>
        ) : null}
        <span className="top-sp" />
        <button
          className="icon-btn sm"
          aria-label="Refresh"
          title="Refresh"
          disabled={!pane || (loading && tab === 'changes' && kind === 'uncommitted')}
          onClick={() => setNonce((n) => n + 1)}
        >
          <IconRestart small />
        </button>
        <button
          className="icon-btn sm"
          aria-label={`Close changes (${SHORTCUT_HINT.diff})`}
          title={`Close (${SHORTCUT_HINT.diff})`}
          onClick={() => actions.toggleDiff(false)}
        >
          <IconClose small />
        </button>
      </div>
      {pane ? <div className="dp-sub mono">{pane.cwd}</div> : null}
      {tab === 'changes' && repo ? (
        <div className="dp-src">
          <div className="seg" role="group" aria-label="Diff source">
            {SOURCES.map((k) => (
              <button
                key={k}
                className={`seg-btn${kind === k ? ' on' : ''}`}
                aria-pressed={kind === k}
                title={SOURCE_TITLE[k]}
                onClick={() => pick(k)}
              >
                {SOURCE_LABEL[k]}
              </button>
            ))}
          </div>
          <span className="dp-sp" />
          <div className="seg" role="group" aria-label="Diff layout">
            {(['unified', 'split'] as const).map((l) => (
              <button
                key={l}
                className={`seg-btn${(l === 'split') === split ? ' on' : ''}`}
                aria-pressed={(l === 'split') === split}
                title={l === 'split' ? 'Old on the left, new on the right' : 'One column'}
                onClick={() => actions.setPref('diffLayout', l)}
              >
                {l === 'split' ? 'Split' : 'Unified'}
              </button>
            ))}
          </div>
        </div>
      ) : null}
      <div className="dp-bd" role="tabpanel">
        {!repo ? (
          body
        ) : tab === 'history' ? (
          // Keyed by pane: a list loading for one pane never lands in another's (#140).
          <History
            key={repo}
            paneId={repo}
            reload={`${nonce}:${git?.branch}:${git?.ahead}:${git?.behind}`}
            onView={(c) => {
              pick('commit', c)
              setTab('changes')
            }}
          />
        ) : tab === 'pr' ? (
          <PullRequestTab
            key={repo}
            paneId={repo}
            branch={git?.branch ?? null}
            reload={`${nonce}:${git?.branch}`}
          />
        ) : tab === 'issues' ? (
          <IssuesTab key={repo} paneId={repo} reload={String(nonce)} />
        ) : kind === 'uncommitted' ? (
          body
        ) : (
          <SourceView
            paneId={repo}
            kind={kind}
            commit={commitPick}
            stamp={`${nonce}:${git?.changed}:${git?.branch}:${git?.ahead}:${kind === 'turn' ? status : ''}`}
          />
        )}
      </div>
      {pane && paneId && git?.repo ? (
        // Keyed by pane: a commit message or a pending push confirm is for its own repo (#140).
        <GitActions
          key={paneId}
          paneId={paneId}
          branch={git.branch}
          changed={git.changed}
          files={commit}
          ahead={git.ahead}
          behind={git.behind}
        />
      ) : null}
    </aside>
  )
}

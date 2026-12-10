// The Changes panel's GitHub tabs, read through the user's own `gh`: the branch's pull request
// (state, base ← head, description, checks, reviews, comments) and the repository's issues (a
// local search, Open/Closed, one issue with its comments, Start a chat with it in the box). Each
// asks gh only when its tab is open, and again on Refresh; without gh (or signed out, or not a
// GitHub remote) a one-line note says why. Links open in the browser, never in the app.
import { useMemo, useState, type ReactNode } from 'react'
import type {
  GhComment,
  GitIssueResult,
  GitIssuesResult,
  IssueView,
  PrView
} from '@shared/ipc-contract'
import { useActions, useServices } from '../app/services'
import {
  CHECK_LABEL,
  PR_STATE_LABEL,
  checkSummary,
  filterIssues,
  ghNote,
  ghTime,
  issuePrompt,
  stateWords
} from '../lib/gh-review'
import { ago, clockOpts } from '../lib/time'
import { useAnswer } from '../lib/use-answer'
import { Markdown } from './chat/Markdown'
import { IconChevron, IconRestart } from './icons'

function Open({ url, label = 'Open on GitHub' }: { url: string; label?: string }) {
  const { api } = useServices()
  if (!url) return null
  return (
    <button className="btn sm" onClick={() => void api.shell.openExternal(url)} title={url}>
      {label}
    </button>
  )
}

/** "ann · 3h" over the comment's markdown. */
function Comments({ list, now }: { list: GhComment[]; now: number }) {
  if (!list.length) return null
  return (
    <ul className="gr-cmts">
      {list.map((c, i) => {
        const at = ghTime(c.at)
        return (
          <li key={i} className="gr-cmt">
            <div className="gr-meta">
              <b>{c.author || 'someone'}</b>
              {at !== null ? (
                <span title={new Date(at).toLocaleString(undefined, clockOpts())}>
                  {' '}
                  · {ago(at, now)}
                </span>
              ) : null}
            </div>
            {c.body.trim() ? <Markdown text={c.body} /> : null}
          </li>
        )
      })}
    </ul>
  )
}

function Section({ title, n, children }: { title: string; n?: number; children: ReactNode }) {
  return (
    <section className="gr-sec">
      <h4 className="gr-h">
        {title}
        {n ? <span className="gr-n">{n}</span> : null}
      </h4>
      {children}
    </section>
  )
}

function PullRequest({ pr, now, onRefresh }: { pr: PrView; now: number; onRefresh: () => void }) {
  const { api } = useServices()
  return (
    <div className="gr">
      <div className="gr-top">
        <span className={`gr-st ${pr.state}`}>{PR_STATE_LABEL[pr.state]}</span>
        <h3 className="gr-title">
          {pr.title} <span className="gr-num">#{pr.number}</span>
        </h3>
      </div>
      <div className="gr-refs mono" title={`${pr.head} into ${pr.base}`}>
        {pr.base} ← {pr.head}
        {pr.mergeable === 'conflicting' ? <span className="gr-warn"> · has conflicts</span> : null}
      </div>
      <div className="gr-acts">
        <Open url={pr.url} />
        <button className="icon-btn sm" aria-label="Refresh" title="Refresh" onClick={onRefresh}>
          <IconRestart small />
        </button>
      </div>
      <Section title="Description">
        {pr.body.trim() ? <Markdown text={pr.body} /> : <p className="hint">No description.</p>}
      </Section>
      {pr.checks.length ? (
        <Section title="Checks" n={pr.checks.length}>
          <p className="hint">{checkSummary(pr.checks)}</p>
          <ul className="gr-checks">
            {pr.checks.map((c, i) => (
              <li key={`${c.name}-${i}`} className="gr-check">
                <span className={`gr-dot ${c.state}`} aria-hidden="true" />
                <span className="gr-cname" title={c.name}>
                  {c.name}
                </span>
                <span className={`gr-cst ${c.state}`}>{CHECK_LABEL[c.state]}</span>
                {c.url ? (
                  <button
                    className="btn gh sm"
                    title={c.url}
                    onClick={() => void api.shell.openExternal(c.url!)}
                  >
                    Details
                  </button>
                ) : null}
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
      <Section title="Reviews" n={pr.reviews.length}>
        <p className={`gr-dec ${pr.reviewDecision ?? 'none'}`}>
          {pr.reviewDecision ? stateWords(pr.reviewDecision) : 'No review decision'}
        </p>
        <ul className="gr-cmts">
          {pr.reviews.map((r, i) => {
            const at = ghTime(r.at)
            return (
              <li key={i} className="gr-cmt">
                <div className="gr-meta">
                  <b>{r.author || 'someone'}</b> ·{' '}
                  <span className={`gr-rst ${r.state}`}>{stateWords(r.state)}</span>
                  {at !== null ? <span> · {ago(at, now)}</span> : null}
                </div>
                {r.body.trim() ? <Markdown text={r.body} /> : null}
              </li>
            )
          })}
        </ul>
      </Section>
      <Section title="Comments" n={pr.comments.length}>
        {pr.comments.length ? (
          <Comments list={pr.comments} now={now} />
        ) : (
          <p className="hint">No comments.</p>
        )}
      </Section>
    </div>
  )
}

/** The branch's pull request; `reload` changes on Refresh and when the branch moves. */
export function PullRequestTab({
  paneId,
  branch,
  reload
}: {
  paneId: string
  branch: string | null
  reload: string
}) {
  const { api } = useServices()
  const [nonce, setNonce] = useState(0)
  // Each answer is stamped with what it was for: another stamp means a newer one is loading.
  const key = `${paneId}:${reload}:${nonce}`
  const got = useAnswer(key, () => api.git.prView(paneId))
  const r = got?.r
  const now = got?.now ?? 0
  if (!r) return <div className="dp-empty">Asking GitHub…</div>
  if (!r.ok) return <div className="dp-empty">{r.error}</div>
  const note = ghNote(r.gh, 'pull request')
  if (note) return <div className="dp-empty">{note}</div>
  if (!r.pr)
    return (
      <div className="dp-empty">
        No pull request for {branch ?? 'this branch'} yet. Pull request below makes one.
      </div>
    )
  return <PullRequest pr={r.pr} now={now} onRefresh={() => setNonce((n) => n + 1)} />
}

function Issue({ paneId, number, onBack }: { paneId: string; number: number; onBack: () => void }) {
  const { api } = useServices()
  const actions = useActions()
  const got = useAnswer<GitIssueResult>(`${paneId}:${number}`, () => api.git.issue(paneId, number))
  const r = got?.r
  const now = got?.now ?? 0
  const [error, setError] = useState<string | null>(null)
  const start = (issue: IssueView): void => {
    setError(actions.startChatWith(paneId, issuePrompt(issue)))
  }
  const back = (
    <button className="gr-back" onClick={onBack}>
      <IconChevron small className="gr-back-chev" />
      Issues
    </button>
  )
  if (!r)
    return (
      <div className="gr">
        {back}
        <div className="dp-empty">Loading #{number}…</div>
      </div>
    )
  if (!r.ok)
    return (
      <div className="gr">
        {back}
        <div className="dp-empty">{r.error}</div>
      </div>
    )
  const { issue } = r
  return (
    <div className="gr">
      {back}
      <div className="gr-top">
        <h3 className="gr-title">
          {issue.title} <span className="gr-num">#{issue.number}</span>
        </h3>
      </div>
      <div className="gr-meta">
        {issue.author ? <b>{issue.author}</b> : null}
        {issue.labels.map((l) => (
          <span key={l} className="gr-label">
            {l}
          </span>
        ))}
      </div>
      <div className="gr-acts">
        <button
          className="btn pri sm"
          onClick={() => start(issue)}
          title="A new chat in this project with the issue in its box, not sent"
        >
          Start a chat
        </button>
        <Open url={issue.url} />
      </div>
      {error ? <div className="hint err">{error}</div> : null}
      <Section title="Description">
        {issue.body.trim() ? (
          <Markdown text={issue.body} />
        ) : (
          <p className="hint">No description.</p>
        )}
      </Section>
      <Section title="Comments" n={issue.comments.length}>
        {issue.comments.length ? (
          <Comments list={issue.comments} now={now} />
        ) : (
          <p className="hint">No comments.</p>
        )}
      </Section>
    </div>
  )
}

/** The repository's issues: search, Open/Closed, and one issue at a time. */
export function IssuesTab({ paneId, reload }: { paneId: string; reload: string }) {
  const { api } = useServices()
  const [state, setState] = useState<'open' | 'closed'>('open')
  const [query, setQuery] = useState('')
  const [open, setOpen] = useState<number | null>(null)
  const got = useAnswer<GitIssuesResult>(`${paneId}:${state}:${reload}`, () =>
    api.git.issues(paneId, state)
  )
  const r = got?.r ?? null
  const now = got?.now ?? 0
  const shown = useMemo(() => (r?.ok ? filterIssues(r.issues, query) : []), [r, query])

  if (open !== null) return <Issue paneId={paneId} number={open} onBack={() => setOpen(null)} />
  const note = r?.ok ? ghNote(r.gh, 'issues') : null
  return (
    <div className="gr">
      <div className="gr-bar">
        <input
          className="inpt gr-q"
          type="search"
          placeholder="Search issues"
          aria-label="Search issues"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <div className="seg" role="group" aria-label="Issue state">
          {(['open', 'closed'] as const).map((s) => (
            <button
              key={s}
              className={`seg-btn${state === s ? ' on' : ''}`}
              aria-pressed={state === s}
              onClick={() => setState(s)}
            >
              {s === 'open' ? 'Open' : 'Closed'}
            </button>
          ))}
        </div>
      </div>
      {!r ? (
        <div className="dp-empty">Asking GitHub…</div>
      ) : !r.ok ? (
        <div className="dp-empty">{r.error}</div>
      ) : note ? (
        <div className="dp-empty">{note}</div>
      ) : !shown.length ? (
        <div className="dp-empty">{query.trim() ? 'No issue matches.' : `No ${state} issues.`}</div>
      ) : (
        <ul className="gr-issues" aria-label="Issues">
          {shown.map((i) => {
            const at = ghTime(i.updatedAt)
            return (
              <li key={i.number}>
                <button className="gr-issue" onClick={() => setOpen(i.number)}>
                  <span className="gr-ititle">
                    <span className="gr-num">#{i.number}</span> {i.title}
                  </span>
                  <span className="gr-meta">
                    {i.labels.map((l) => (
                      <span key={l} className="gr-label">
                        {l}
                      </span>
                    ))}
                    <span>
                      {i.author}
                      {at !== null ? ` · ${ago(at, now)}` : ''}
                    </span>
                  </span>
                </button>
              </li>
            )
          })}
        </ul>
      )}
    </div>
  )
}

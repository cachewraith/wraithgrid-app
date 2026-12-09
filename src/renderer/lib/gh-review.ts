// The Changes panel's Pull request and Issues tabs, the parts that are words and counting: the
// local issue search, the prompt an issue's Start a chat puts in a new chat's box, and the
// labels for gh's states. Pure, so it is tested without a window.
import type { CheckState, GhState, IssueRow, PrView } from '@shared/ipc-contract'

/** Issues whose number, title, labels or author hold every word of `query`. */
export function filterIssues(issues: readonly IssueRow[], query: string): IssueRow[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (!words.length) return [...issues]
  return issues.filter((i) => {
    const hay = [`#${i.number}`, i.title, i.author, ...i.labels].join('\n').toLowerCase()
    return words.every((w) => hay.includes(w))
  })
}

/** What Start a chat types into the new chat's box (never sent by itself). */
export function issuePrompt(issue: {
  number: number
  title: string
  body: string
  url: string
}): string {
  return [`Work on issue #${issue.number}: ${issue.title}`, issue.body.trim(), issue.url]
    .filter(Boolean)
    .join('\n\n')
}

/** Why the tab has nothing from gh, in one line; null when gh was asked. */
export function ghNote(gh: GhState, what: 'pull request' | 'issues'): string | null {
  switch (gh) {
    case 'missing':
      return `gh isn’t installed, so ${what === 'issues' ? 'issues' : 'the pull request'} can’t be read here.`
    case 'signed-out':
      return 'gh isn’t signed in (gh auth status failed). Run gh auth login in a terminal.'
    case 'not-github':
      return `This repository’s remote isn’t on GitHub, so there are no ${what === 'issues' ? 'issues' : 'pull requests'} to read.`
    default:
      return null
  }
}

export const PR_STATE_LABEL: Record<PrView['state'], string> = {
  open: 'Open',
  draft: 'Draft',
  merged: 'Merged',
  closed: 'Closed'
}

export const CHECK_LABEL: Record<CheckState, string> = {
  pass: 'Passed',
  fail: 'Failed',
  pending: 'Running',
  skipped: 'Skipped',
  neutral: 'Neutral'
}

/** `approved` → `Approved`; `changes-requested` → `Changes requested`. */
export function stateWords(s: string): string {
  const t = s.replace(/-/g, ' ')
  return t.charAt(0).toUpperCase() + t.slice(1)
}

/** "2 failed · 1 running · 5 passed": failures first, then what still runs. */
export function checkSummary(checks: readonly { state: CheckState }[]): string {
  const n = (s: CheckState): number => checks.filter((c) => c.state === s).length
  const order: [CheckState, string][] = [
    ['fail', 'failed'],
    ['pending', 'running'],
    ['pass', 'passed'],
    ['skipped', 'skipped'],
    ['neutral', 'neutral']
  ]
  return order
    .map(([s, w]) => (n(s) ? `${n(s)} ${w}` : ''))
    .filter(Boolean)
    .join(' · ')
}

/** An ISO time from gh as milliseconds, or null when it is empty or unreadable. */
export function ghTime(iso: string): number | null {
  const t = iso ? Date.parse(iso) : NaN
  return Number.isNaN(t) ? null : t
}

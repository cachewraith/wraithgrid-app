// Settings → Appearance → Sidebar (`sidebarStyle`): what a chat row says in each style. List
// keeps today's row; Cards spreads a chat over two or three lines (where it is, its title, then
// its state, branch and pull request); Compact is one short line with a dot and a word only
// when the chat is doing something. Pure, so the rules are tested apart from the sidebar.
import type { Prefs } from '@shared/prefs'
import type { PaneStatus } from '@shared/types'

export type SidebarStyle = Prefs['sidebarStyle']

/** How a state looks: its color class. Always shown with its word (never color alone). */
export type RowTone = 'working' | 'warn' | 'done' | 'bad'

export interface RowState {
  /** The word shown, capitalized. */
  word: string
  tone: RowTone
  /** The icon beside the word; working has its sweep instead. */
  icon: 'approve' | 'login' | 'done' | 'failed' | null
}

/**
 * A chat's state as a word, or null when there is nothing to say (idle, seen). `exitCode`:
 * how an exited one ended (a clean exit is "Stopped", anything else "Failed").
 */
export function rowState(
  status: PaneStatus | null,
  exitCode: number | null = null
): RowState | null {
  switch (status) {
    case 'running':
    case 'starting':
      return { word: 'Working', tone: 'working', icon: null }
    case 'background':
      return { word: 'Background', tone: 'working', icon: null }
    case 'approval':
      return { word: 'Needs you', tone: 'warn', icon: 'approve' }
    case 'login':
      return { word: 'Sign in', tone: 'warn', icon: 'login' }
    case 'done':
      return { word: 'Done', tone: 'done', icon: 'done' }
    case 'exited':
      return exitCode === 0
        ? { word: 'Stopped', tone: 'done', icon: null }
        : { word: 'Failed', tone: 'bad', icon: 'failed' }
    default:
      return null
  }
}

export interface CardFacts {
  status: PaneStatus | null
  exitCode?: number | null
  /** The branch its folder is on; null outside git or on a detached HEAD. */
  branch: string | null
  /** Changed, staged and untracked files there. */
  changed: number
  /** A pull request made for that branch, when known. */
  pr: number | null
}

/** A card's third line: its parts, or null when there is nothing to say (the card is 2 lines). */
export interface CardDetail {
  state: RowState | null
  branch: string | null
  /** "3 changed", when there are changes on that branch. */
  changes: string | null
  /** "#42". */
  pr: string | null
}

/** Branches that say nothing on their own: shown only with changes or a pull request. */
const QUIET_BRANCHES = new Set(['main', 'master'])

export function cardDetail(f: CardFacts): CardDetail | null {
  const state = rowState(f.status, f.exitCode ?? null)
  const named = f.branch?.trim() || null
  const changes = named && f.changed > 0 ? `${f.changed} changed` : null
  const pr = named && f.pr !== null && f.pr > 0 ? `#${f.pr}` : null
  // "main" on every card is noise; a clean main with no pull request says nothing.
  const branch = named && (changes || pr || !QUIET_BRANCHES.has(named)) ? named : null
  if (!state && !branch) return null
  return { state, branch, changes: branch ? changes : null, pr: branch ? pr : null }
}

/**
 * Cards: the project line, only where the project isn't obvious (Pinned, Working). Inside a
 * project it would repeat on every card, so there is none.
 */
export function cardMeta(project: string | null | undefined): string | null {
  return project?.trim() || null
}

/** Compact: the dot and word, only while the chat is not idle. */
export function compactState(
  status: PaneStatus | null,
  exitCode: number | null = null
): RowState | null {
  return rowState(status, exitCode)
}

/**
 * How many hover buttons a row shows: all of them when the title keeps at least `keep` (~60%)
 * of the row beside them, else one (the rest stay in the row's menu). `rowPx`: the row's width,
 * `fixedPx`: everything that isn't the title or the buttons (indent, padding, dot).
 */
export function hoverButtons(rowPx: number, fixedPx: number, all: number, keep = 0.6): number {
  const BUTTON = 23
  const room = (n: number): number => rowPx - fixedPx - n * BUTTON - 9
  for (let n = all; n > 1; n--) if (room(n) >= rowPx * keep) return n
  return Math.min(all, 1)
}

// A chat's tool steps as they are read (#181): what a row says, which steps are one run, and
// what of a run folds into one line. Pure, so the rules are tested without a window.
import type { ToolKind } from '@shared/chat'
import type { ChatItem } from './chat-thread'
import { isPlanTool } from './chat-plan'

export type ToolItem = Extract<ChatItem, { kind: 'tool' }>
export type StepState = 'waiting' | 'denied' | 'running' | 'stopped' | 'error' | 'done'

/** Steps of a run that is still going which stay in view. */
const LIVE_STEPS = 3
/** One step never folds. */
const MIN_FOLD = 2
/** A step or a run shorter than this says no time. */
export const SHOW_TIME_MS = 2000

export function formatDuration(ms: number): string {
  const s = Math.round(ms / 1000)
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`
}

/** `live`: the turn this step belongs to still runs. */
export function stepState(it: ToolItem, live: boolean): StepState {
  if (it.approval && it.approval.decided === null && live) return 'waiting'
  if (it.approval?.decided === 'deny') return 'denied'
  if (it.output === null) return live ? 'running' : 'stopped'
  return it.isError ? 'error' : 'done'
}

// ---- What a row says -------------------------------------------------------------------

const LEADING_CD =
  /^\s*cd(?:[ \t]+\/d)?[ \t]+(?:--[ \t]+)?("[^"`$]+"|'[^']+'|(?:\\.|[^\s;&|<>()`$'"\\])+)[ \t]*(?:&&|;|\r?\n)\s*/i

const isWindows = (p: string): boolean => /^[A-Za-z]:[\\/]/.test(p) || p.startsWith('\\\\')

/** A leading `cd <folder> &&` (or `;`, or a new line) and the rest; null when there is none. */
export function splitCd(command: string): { folder: string; rest: string } | null {
  const m = LEADING_CD.exec(command)
  if (!m) return null
  const rest = command.slice(m[0].length)
  const word = m[1]!
  const quoted = word[0] === '"' || word[0] === "'"
  const folder = quoted ? word.slice(1, -1) : isWindows(word) ? word : word.replace(/\\(.)/gs, '$1')
  // `cd -` goes to a folder the text doesn't name; a `cd` alone is the step itself.
  return folder.startsWith('-') || !rest.trim() ? null : { folder, rest }
}

/** `/`-separated without a trailing slash, `.` or `..` steps; Windows paths in lower case. */
function normal(p: string, home: string, windows: boolean): string {
  let s = p === '~' || /^~[\\/]/.test(p) ? home + p.slice(1) : p
  if (windows) {
    s = s.replace(/\\/g, '/').replace(/^\/([A-Za-z])(?=\/|$)/, '$1:')
    s = s.toLowerCase()
  }
  const out: string[] = []
  const abs = s.startsWith('/')
  for (const part of s.split('/')) {
    if (!part || part === '.') continue
    if (part === '..' && out.length && out[out.length - 1] !== '..') out.pop()
    else if (part !== '..' || !abs) out.push(part)
  }
  return (abs ? '/' : '') + out.join('/')
}

/** How a step's folder is shown: '' for the pane's own, relative inside it, else its end. */
export function folderLabel(folder: string, cwd: string, home: string): string {
  const windows = isWindows(cwd) || isWindows(folder)
  const at = normal(folder, home, windows)
  const base = normal(cwd, home, windows)
  if (!at || at === base) return ''
  const shown = (windows ? folder.replace(/\\/g, '/') : folder)
    .replace(/\/+$/, '')
    .replace(/^(?:\.\/)+/, '')
  const parts = shown.split('/').filter(Boolean)
  if (base && at.startsWith(`${base}/`)) {
    const inside = at.slice(base.length + 1).split('/').length
    // In the spelling it was given, unless `..` steps in it say nothing.
    return parts.includes('..') ? at.slice(base.length + 1) : parts.slice(-inside).join('/')
  }
  return parts.length > 2 ? parts.slice(-2).join('/') : shown || '/'
}

const firstLine = (s: string): string => s.trimStart().split(/\r?\n/, 1)[0] ?? ''

export interface StepText {
  text: string
  /** Where it ran, when that isn't the pane's folder. */
  dir: string
  /** All of it, for the title. */
  full: string
}

/** The row's words. A leading `cd` is where, not what; only what is shown changes. */
export function stepText(it: ToolItem, cwd: string, home: string): StepText {
  if (it.toolKind !== 'shell') {
    const inside = cwd
      ? it.subtitle
          .replaceAll(`${cwd}/`, '')
          .replaceAll(`${cwd}\\`, '')
          .replace(/ {2}in {2}(.*)$/, (all, p: string) => (p === cwd ? '' : all))
      : it.subtitle
    const text = it.toolKind === 'other' ? [it.name, inside].filter(Boolean).join(' ') : inside
    return { text: firstLine(text), dir: '', full: it.subtitle || it.name }
  }
  const command = it.preview?.type === 'code' ? it.preview.text : it.subtitle
  // claude's own description of the command reads better than the command.
  const described = !!it.subtitle && !command.startsWith(it.subtitle.slice(0, 200))
  const cd = splitCd(command)
  return {
    text: described ? it.subtitle : firstLine(cd?.rest ?? command),
    dir: cd ? folderLabel(cd.folder, cwd, home) : '',
    full: command || it.subtitle
  }
}

const CLIPPED = /\n… \(\d+ more characters\)$/
/** Cells of the comparison table; past it the changed middle counts whole. */
const MAX_CELLS = 250_000

/** Lines added and removed by an edit; null when its preview can't say. */
export function editCounts(it: ToolItem): { add: number; del: number } | null {
  const p = it.preview
  if (it.toolKind !== 'edit' || !p) return null
  if (p.type === 'code') {
    // codex: the files' unified diffs.
    if (CLIPPED.test(p.text) || !/^@@ /m.test(p.text)) return null
    let add = 0
    let del = 0
    for (const l of p.text.split('\n')) {
      if (l.startsWith('+') && !l.startsWith('+++')) add++
      else if (l.startsWith('-') && !l.startsWith('---')) del++
    }
    return { add, del }
  }
  if (p.type !== 'diff' || CLIPPED.test(p.before) || CLIPPED.test(p.after)) return null
  const lines = (s: string): string[] => (s ? s.replace(/\n$/, '').split('\n') : [])
  const a = lines(p.before)
  const b = lines(p.after)
  while (a.length && b.length && a[0] === b[0]) {
    a.shift()
    b.shift()
  }
  while (a.length && b.length && a[a.length - 1] === b[b.length - 1]) {
    a.pop()
    b.pop()
  }
  if (!a.length || !b.length || a.length * b.length > MAX_CELLS)
    return { add: b.length, del: a.length }
  let row = new Array<number>(b.length + 1).fill(0)
  for (const x of a) {
    const next = [0]
    for (let j = 0; j < b.length; j++)
      next.push(x === b[j] ? row[j]! + 1 : Math.max(row[j + 1]!, next[j]!))
    row = next
  }
  const same = row[b.length]!
  return { add: b.length - same, del: a.length - same }
}

/** A failed step: its exit code, and the line of its output that says why. */
export function failure(it: ToolItem): { label: string; why: string } {
  const out = (it.output ?? '').replace(/<\/?tool_use_error>/g, '')
  const code = /^\s*(?:Error:\s*)?exit code:?\s*(\d+)/i.exec(out)
  const lines = (code ? out.slice(code[0].length) : out)
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => /[\p{L}\p{N}]/u.test(l))
  const telling =
    /\b(?:error|failed|failure|fatal|panic(?:ked)?|exception|denied|not found|no such|cannot|can't)\b/i
  return {
    label: code ? `exit ${code[1]}` : 'failed',
    why: (lines.find((l) => telling.test(l)) ?? lines[0] ?? '').slice(0, 300)
  }
}

// ---- Runs ------------------------------------------------------------------------------

const plural = (n: number, one: string, many = `${one}s`): string => `${n} ${n === 1 ? one : many}`

const SUMMARY: [ToolKind, (n: number) => string][] = [
  ['shell', (n) => `ran ${plural(n, 'command')}`],
  ['read', (n) => `read ${plural(n, 'file')}`],
  ['search', (n) => (n === 1 ? 'searched once' : `searched ${n} times`)],
  ['web', (n) => `fetched ${plural(n, 'page')}`],
  ['edit', (n) => `edited ${plural(n, 'file')}`],
  ['agent', (n) => `ran ${plural(n, 'agent')}`],
  ['todo', (n) => (n === 1 ? 'updated the tasks' : `updated the tasks ${n} times`)],
  ['other', (n) => `used ${plural(n, 'tool')}`]
]

/** `Ran 7 commands, read 1 file`, and what didn't end well apart from it. */
export function runSummary(steps: readonly ToolItem[]): { label: string; failed: string } {
  const label = SUMMARY.flatMap(([kind, words]) => {
    const n = steps.filter((s) => s.toolKind === kind).length
    return n ? [words(n)] : []
  }).join(', ')
  const count = (state: StepState): number =>
    steps.filter((s) => stepState(s, false) === state).length
  const failed = (
    [
      ['error', 'failed'],
      ['denied', 'denied'],
      ['stopped', 'stopped']
    ] as const
  )
    .flatMap(([state, word]) => (count(state) ? [`${count(state)} ${word}`] : []))
    .join(', ')
  return { label: label.charAt(0).toUpperCase() + label.slice(1), failed }
}

export interface RowPlan {
  /** Not drawn at all: thinking with nothing to show. */
  skip: boolean
  /** Its turn is still running. */
  current: boolean
  /** The run it belongs to, '' outside one. */
  run: string
  /** The first drawn row of its run. */
  lead: boolean
  /** Follows another row of its run. */
  cont: boolean
  /** Its run has a line above it. */
  under: boolean
  folded: boolean
  /** The last row of its run in view: the timeline stops at its dot (#191). */
  end: boolean
  /** Its folder, when the row before it ran elsewhere. */
  dir: string
}

export interface RunHead {
  label: string
  failed: string
  /** All its folded steps together; 0 says no time. */
  ms: number
  open: boolean
  /** Rows of its run are in view under it: the timeline goes on down (#191). */
  down: boolean
}

export interface StepPlan {
  rows: RowPlan[]
  heads: Map<string, RunHead>
  /** Every item that folds, whether or not its run was opened by hand. */
  folds: ReadonlySet<string>
}

export interface PlanOptions {
  busy: boolean
  turnStartedAt: number | null
  thinking: 'collapsed' | 'hidden' | 'open'
  /** Settings → Tool calls: Collapsed. */
  fold: boolean
  /** Settings → Tool calls shown (`chatToolCalls`); 'all' when unset. */
  toolCalls?: ToolCalls
  /** Runs opened by hand. */
  open: ReadonlySet<string>
  /** Set while the reader is up in the chat: only these may be folded, so nothing moves. */
  held: ReadonlySet<string> | null
  cwd: string
  home: string
}

const texts = new WeakMap<ToolItem, { cwd: string; home: string; text: StepText }>()
/** `stepText`, once per item (items are never changed in place). */
export function stepTextOf(it: ToolItem, cwd: string, home: string): StepText {
  const had = texts.get(it)
  if (had && had.cwd === cwd && had.home === home) return had.text
  const text = stepText(it, cwd, home)
  texts.set(it, { cwd, home, text })
  return text
}

export const stepMs = (it: ToolItem): number =>
  it.at !== undefined && it.endAt !== undefined ? Math.max(0, it.endAt - it.at) : 0

/** Never out of sight: it is asked, running, or is itself something to read. */
function stays(it: ToolItem, state: StepState): boolean {
  return (
    state === 'waiting' ||
    state === 'running' ||
    it.toolKind === 'todo' ||
    !!it.result ||
    !!it.approval?.questions?.length ||
    isPlanTool(it.name)
  )
}

export type ToolCalls = 'all' | 'hideSuccessful' | 'zen' | 'hideAll'

/**
 * Left out of the chat by Settings → Tool calls shown. Hide successful: steps that finished
 * well; zen and hide all: every step but one asking (an approval, a question), one that failed,
 * and a proposed plan. A plan and questions are things to read, so neither ever goes. Zen drops
 * them; hide all folds them under their run's summary line (`planSteps`).
 */
export function toolHidden(it: ToolItem, state: StepState, mode: ToolCalls): boolean {
  if (mode === 'all' || isPlanTool(it.name) || it.approval?.questions?.length) return false
  if (mode === 'hideSuccessful') return state === 'done'
  return state !== 'waiting' && state !== 'error'
}

export function planSteps(items: readonly ChatItem[], o: PlanOptions): StepPlan {
  let lastTurn = -1
  for (let i = items.length - 1; i >= 0 && lastTurn < 0; i--)
    if (items[i]!.kind === 'turn') lastTurn = i
  const current = (it: ChatItem, i: number): boolean =>
    o.busy &&
    i > lastTurn &&
    !(
      it.kind === 'tool' &&
      it.at !== undefined &&
      o.turnStartedAt !== null &&
      it.at < o.turnStartedAt
    )
  const shows = o.toolCalls ?? 'all'
  const hideAll = shows === 'hideAll'
  const rows: RowPlan[] = items.map((it, i) => ({
    skip:
      it.kind === 'thinking'
        ? o.thinking === 'hidden' || !it.text.trim()
        : it.kind === 'tool' &&
          shows !== 'all' &&
          !hideAll &&
          toolHidden(it, stepState(it, current(it, i)), shows),
    current: current(it, i),
    run: '',
    lead: false,
    cont: false,
    under: false,
    folded: false,
    end: false,
    dir: ''
  }))
  const heads = new Map<string, RunHead>()
  const folds = new Set<string>()
  // From the end: a run is finished once text or another message follows it, or the turn ended.
  let closed = !o.busy
  for (let end = items.length - 1; end >= 0; end--) {
    const it = items[end]!
    if (it.kind !== 'tool' && it.kind !== 'thinking') {
      if (it.kind === 'assistant' ? !!it.text.trim() : it.kind !== 'notice') closed = true
      continue
    }
    let start = end
    while (start > 0 && ['tool', 'thinking'].includes(items[start - 1]!.kind)) start--
    planRun(start, end, closed)
    end = start
  }
  return { rows, heads, folds }

  function planRun(start: number, end: number, finished: boolean): void {
    const steps: number[] = []
    // A step left out by Tool calls shown is not one of the run's.
    for (let i = start; i <= end; i++)
      if (items[i]!.kind === 'tool' && !rows[i]!.skip) steps.push(i)
    const tool = (i: number): ToolItem => items[i] as ToolItem
    const id = items[start]!.id
    const cut = finished ? end + 1 : (steps[steps.length - LIVE_STEPS] ?? start)
    const may = (i: number): boolean => i < cut && (!o.held || o.held.has(items[i]!.id))
    // Hide all: every step it leaves out folds, running or not, however few, whatever the
    // Tool calls setting; the run keeps its summary line.
    const gone = hideAll
      ? steps.filter((i) => toolHidden(tool(i), stepState(tool(i), rows[i]!.current), shows))
      : o.fold
        ? steps.filter(
            (i) =>
              may(i) &&
              !stays(tool(i), stepState(tool(i), rows[i]!.current)) &&
              // Edited files come back when the run is done, unless someone reads further up.
              !(finished && tool(i).toolKind === 'edit' && !o.held?.has(items[i]!.id))
          )
        : []
    const folding = gone.length >= (hideAll ? 1 : MIN_FOLD)
    const open = o.open.has(id)
    if (folding) {
      const hidden = gone.map(tool)
      const sum =
        finished || hideAll
          ? runSummary(hidden)
          : { label: plural(hidden.length, 'earlier step'), failed: '' }
      const ms = finished ? hidden.reduce((n, s) => n + stepMs(s), 0) : 0
      heads.set(id, { ...sum, ms: ms >= SHOW_TIME_MS ? ms : 0, open, down: false })
    }
    const goes = new Set(folding ? gone : [])
    let before = folding
    let led = false
    let dir = ''
    let shown = -1
    for (let i = start; i <= end; i++) {
      const row = rows[i]!
      const it = items[i]!
      row.run = id
      row.under = folding
      const fold =
        goes.has(i) ||
        (folding && it.kind === 'thinking' && o.thinking !== 'open' && !row.skip && may(i))
      if (fold) folds.add(it.id)
      row.folded = fold && !open
      if (row.skip) continue
      if (!row.folded) shown = i
      row.lead = !led
      led = true
      row.cont = before
      before = true
      if (it.kind !== 'tool') continue
      const at = stepTextOf(it, o.cwd, o.home).dir
      row.dir = at === dir ? '' : at
      dir = at
    }
    if (shown >= 0) rows[shown]!.end = true
    const head = heads.get(id)
    if (head) head.down = shown >= 0
  }
}

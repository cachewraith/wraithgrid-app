// What a finished turn changed on disk, as one quiet row under its reply: the files its edit
// steps touched and lines added/removed, estimated from the steps' own previews (claude's
// Edit/MultiEdit/Write/NotebookEdit, codex's file changes). Pure, so it is tested without a window.
import type { ChatItem } from './chat-thread'
import { editCounts, type ToolItem } from './chat-steps'

export interface TurnFile {
  /** Relative to the pane's folder when inside it. */
  path: string
  add: number
  del: number
  /** The counts cover every edit to it (false: a step's preview couldn't say). */
  counted: boolean
}

export interface TurnEdits {
  files: TurnFile[]
  add: number
  del: number
}

const CLIPPED = /\n… \(\d+ more characters\)$/
const lines = (s: string): number =>
  s ? s.replace(CLIPPED, '').replace(/\n$/, '').split('\n').length : 0

const counts = new WeakMap<ToolItem, { add: number; del: number } | null>()
/** Lines added and removed by one edit step, once per item (items never change in place). */
function countsOf(it: ToolItem): { add: number; del: number } | null {
  if (counts.has(it)) return counts.get(it)!
  let c = editCounts(it)
  const p = it.preview
  if (!c && p?.type === 'diff') c = { add: lines(p.after), del: lines(p.before) }
  else if (!c && p?.type === 'code') {
    // A codex patch without hunk headers: its +/− lines.
    let add = 0
    let del = 0
    for (const l of p.text.replace(CLIPPED, '').split('\n')) {
      if (l.startsWith('+') && !l.startsWith('+++')) add++
      else if (l.startsWith('-') && !l.startsWith('---')) del++
    }
    c = add || del ? { add, del } : null
  }
  counts.set(it, c)
  return c
}

/** The files a step changed: claude's one path, codex's comma-separated list. */
function pathsOf(it: ToolItem): string[] {
  const one = it.preview?.type === 'diff' ? it.preview.path : ''
  if (one) return [one]
  return it.subtitle
    .split(/, (?=\S)/)
    .map((p) => p.trim())
    .filter(Boolean)
}

/** Changed nothing: refused, failed, or never came back. */
const missed = (it: ToolItem): boolean =>
  it.isError || it.output === null || it.approval?.decided === 'deny'

function shown(path: string, cwd: string): string {
  const base = cwd.replace(/[\\/]+$/, '')
  if (base && (path.startsWith(`${base}/`) || path.startsWith(`${base}\\`)))
    return path.slice(base.length + 1)
  return path
}

/** Inside `dir` (a folder path, no trailing slash needed). */
function inside(path: string, dir: string): boolean {
  const base = dir.replace(/[\\/]+$/, '')
  return !!base && (path.startsWith(`${base}/`) || path.startsWith(`${base}\\`))
}

/**
 * The files the edit steps among `items` changed, with their lines; null when none did.
 * `agentDir`: the account's own config folder. claude writes its plan there (`plans/*.md`) before
 * ExitPlanMode, which is not a change to the project.
 */
export function summarizeTurnEdits(
  items: readonly ChatItem[],
  cwd = '',
  agentDir = ''
): TurnEdits | null {
  const files = new Map<string, TurnFile>()
  let add = 0
  let del = 0
  for (const it of items) {
    if (it.kind !== 'tool' || it.toolKind !== 'edit' || missed(it)) continue
    const paths = pathsOf(it)
      .filter((p) => !inside(p, agentDir))
      .map((p) => shown(p, cwd))
    if (!paths.length) continue
    const c = countsOf(it)
    add += c?.add ?? 0
    del += c?.del ?? 0
    // Several files in one step (codex): the step's lines can't be split between them.
    const each = paths.length === 1 ? c : null
    for (const path of paths) {
      const f = files.get(path) ?? { path, add: 0, del: 0, counted: true }
      files.set(path, {
        path,
        add: f.add + (each?.add ?? 0),
        del: f.del + (each?.del ?? 0),
        counted: f.counted && !!each
      })
    }
  }
  return files.size ? { files: [...files.values()], add, del } : null
}

const byTurn = new WeakMap<
  ChatItem,
  { cwd: string; agentDir: string; steps: ToolItem[]; edits: TurnEdits | null }
>()
const same = (a: readonly ToolItem[], b: readonly ToolItem[]): boolean =>
  a.length === b.length && a.every((x, i) => x === b[i])

/**
 * Each finished turn's edits by its turn item's id (turns that changed nothing are left out).
 * The same object comes back while its steps are the same, so a memoized row doesn't re-render
 * on every streamed token.
 */
export function turnEdits(
  items: readonly ChatItem[],
  cwd = '',
  agentDir = ''
): Map<string, TurnEdits> {
  const out = new Map<string, TurnEdits>()
  let steps: ToolItem[] = []
  for (const it of items) {
    if (it.kind === 'tool') {
      if (it.toolKind === 'edit') steps.push(it)
      continue
    }
    if (it.kind !== 'turn') continue
    const had = byTurn.get(it)
    let edits: TurnEdits | null
    if (had && had.cwd === cwd && had.agentDir === agentDir && same(had.steps, steps))
      edits = had.edits
    else {
      edits = summarizeTurnEdits(steps, cwd, agentDir)
      byTurn.set(it, { cwd, agentDir, steps, edits })
    }
    if (edits) out.set(it.id, edits)
    steps = []
  }
  return out
}

/**
 * The edits of the turn that just ended: the steps after the turn before it (the ended turn's
 * own marker, if it is in already, is skipped). Null when it changed no file.
 */
export function lastTurnEdits(
  items: readonly ChatItem[],
  cwd = '',
  agentDir = ''
): TurnEdits | null {
  let end = items.length
  if (end && items[end - 1]!.kind === 'turn') end--
  let start = end
  while (start > 0 && items[start - 1]!.kind !== 'turn') start--
  return summarizeTurnEdits(items.slice(start, end), cwd, agentDir)
}

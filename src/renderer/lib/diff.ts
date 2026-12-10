// Splits `git diff` output into files and typed lines for the diff panel. Pure, so the
// panel only renders; a diff it can't make sense of still shows as plain context lines.
import type { GitDiffResult } from '@shared/ipc-contract'

export type DiffLineKind = 'add' | 'del' | 'ctx' | 'hunk' | 'meta'

export interface DiffLine {
  kind: DiffLineKind
  text: string
}

export interface DiffFile {
  path: string
  /** Set when the file was renamed. */
  oldPath: string | null
  status: 'modified' | 'added' | 'deleted' | 'renamed'
  binary: boolean
  added: number
  removed: number
  lines: DiffLine[]
}

const ESCAPES: Record<string, number> = { a: 7, b: 8, t: 9, n: 10, v: 11, f: 12, r: 13 }

/** A name git quoted (`"t\303\251.txt"`, its bytes in octal) as it is on disk. */
function unquote(name: string): string {
  const m = /^"(.*)"\t?$/.exec(name)
  if (!m) return name
  const bytes: number[] = []
  for (const [, octal, esc, plain] of m[1]!.matchAll(/\\([0-7]{3})|\\(.)|([^\\]+)/gu)) {
    if (octal) bytes.push(parseInt(octal, 8))
    else if (esc && ESCAPES[esc] !== undefined) bytes.push(ESCAPES[esc])
    else bytes.push(...new TextEncoder().encode(esc ?? plain))
  }
  return new TextDecoder().decode(new Uint8Array(bytes))
}

/** `a/src/x.ts` → `src/x.ts`; `/dev/null` → null. */
function stripPrefix(name: string): string | null {
  const n = name.startsWith('"') ? unquote(name) : name.replace(/\t.*$/, '')
  if (n === '/dev/null') return null
  return n.replace(/^[ab]\//, '')
}

/**
 * `a/my file.png b/my file.png`: unquoted paths with spaces can't be split on a space, but
 * both sides name the same file unless renamed (then `rename to` sets it), so cut in the middle.
 */
function bothSides(rest: string): string {
  const half = (rest.length - 1) / 2
  const b = rest.slice(half + 1)
  return Number.isInteger(half) && rest[half] === ' ' && rest.startsWith('a/') && b.startsWith('b/')
    ? b
    : rest
}

export function parsePatch(patch: string): DiffFile[] {
  const files: DiffFile[] = []
  let cur: DiffFile | null = null
  let inHunk = false

  for (const line of patch.split('\n')) {
    if (line.startsWith('diff --git ')) {
      const m = /^diff --git (\S+|"(?:[^"\\]|\\.)*") (\S+|"(?:[^"\\]|\\.)*")$/.exec(line)
      const path = stripPrefix(m?.[2] ?? bothSides(line.slice(11))) ?? ''
      cur = {
        path,
        oldPath: null,
        status: 'modified',
        binary: false,
        added: 0,
        removed: 0,
        lines: []
      }
      files.push(cur)
      inHunk = false
      continue
    }
    if (!cur) continue
    if (!inHunk) {
      if (line.startsWith('new file mode')) cur.status = 'added'
      else if (line.startsWith('deleted file mode')) cur.status = 'deleted'
      else if (line.startsWith('rename from ')) {
        cur.status = 'renamed'
        cur.oldPath = unquote(line.slice('rename from '.length))
      } else if (line.startsWith('rename to ')) cur.path = unquote(line.slice('rename to '.length))
      else if (line.startsWith('Binary files ')) cur.binary = true
      else if (line.startsWith('+++ ')) {
        const p = stripPrefix(line.slice(4))
        if (p) cur.path = p
      } else if (line.startsWith('@@')) {
        inHunk = true
        cur.lines.push({ kind: 'hunk', text: line })
      }
      continue
    }
    if (line.startsWith('@@')) cur.lines.push({ kind: 'hunk', text: line })
    else if (line.startsWith('+')) {
      cur.added++
      cur.lines.push({ kind: 'add', text: line.slice(1) })
    } else if (line.startsWith('-')) {
      cur.removed++
      cur.lines.push({ kind: 'del', text: line.slice(1) })
    } else if (line.startsWith('\\')) cur.lines.push({ kind: 'meta', text: line })
    else if (line !== '' || cur.lines.length) cur.lines.push({ kind: 'ctx', text: line.slice(1) })
  }
  // A trailing newline in the patch leaves one empty context line behind.
  for (const f of files) {
    const last = f.lines[f.lines.length - 1]
    if (last?.kind === 'ctx' && last.text === '') f.lines.pop()
  }
  return files
}

/** Where a line is in the file before and after; null on a side that does not have it. */
export interface LineNos {
  old: number | null
  new: number | null
}

/** Each line's numbers, counted from its hunk's header (`@@ -12,3 +12,4 @@`). */
export function lineNumbers(lines: DiffLine[]): LineNos[] {
  let before = 0
  let after = 0
  return lines.map((l) => {
    if (l.kind === 'hunk') {
      const m = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(l.text)
      before = Number(m?.[1] ?? 0)
      after = Number(m?.[2] ?? 0)
    }
    if (l.kind === 'hunk' || l.kind === 'meta') return { old: null, new: null }
    return { old: l.kind === 'add' ? null : before++, new: l.kind === 'del' ? null : after++ }
  })
}

/** One side of a split row: the line's text and its number in that version of the file. */
export interface SplitSide {
  text: string
  n: number | null
  /** Removed (left) or added (right); false for context, which both sides show. */
  changed: boolean
}

/** A row of the split view: old on the left, new on the right, or a full-width header. */
export type SplitRow =
  | { kind: 'pair'; left: SplitSide | null; right: SplitSide | null }
  | { kind: 'hunk' | 'meta'; text: string }

/**
 * The split view's rows: context lines on both sides with their own numbers; a run of removed
 * lines and the added lines after it line up row by row (the longer run leaves the other side
 * empty), so a changed line sits beside what replaced it.
 */
export function splitRows(lines: DiffLine[]): SplitRow[] {
  const rows: SplitRow[] = []
  const nos = lineNumbers(lines)
  let del: SplitSide[] = []
  let add: SplitSide[] = []
  const flush = (): void => {
    for (let i = 0; i < Math.max(del.length, add.length); i++)
      rows.push({ kind: 'pair', left: del[i] ?? null, right: add[i] ?? null })
    del = []
    add = []
  }
  lines.forEach((l, i) => {
    const no = nos[i]!
    if (l.kind === 'del') return void del.push({ text: l.text, n: no.old, changed: true })
    if (l.kind === 'add') return void add.push({ text: l.text, n: no.new, changed: true })
    flush()
    if (l.kind === 'hunk' || l.kind === 'meta') rows.push({ kind: l.kind, text: l.text })
    else
      rows.push({
        kind: 'pair',
        left: { text: l.text, n: no.old, changed: false },
        right: { text: l.text, n: no.new, changed: false }
      })
  })
  flush()
  return rows
}

/** Two fetches of a folder's changes say the same: the panel keeps what it shows (#139). */
export function sameDiff(a: GitDiffResult, b: GitDiffResult): boolean {
  if (!a.ok || !b.ok) return !a.ok && !b.ok && a.error === b.error
  return (
    a.patch === b.patch &&
    a.truncated === b.truncated &&
    a.changes.length === b.changes.length &&
    a.changes.every((f, i) => {
      const g = b.changes[i]!
      return f.path === g.path && f.status === g.status && f.stamp === g.stamp
    })
  )
}

/**
 * Whether a file in a Changes panel list starts open. Settings → Files start collapsed closes
 * them all; else as always: uncommitted ones all open, Last turn / branch up to 30 files, a
 * commit's only when it is the one file.
 */
export function fileStartsOpen(
  list: 'uncommitted' | 'source' | 'commit',
  count: number,
  collapsed: boolean
): boolean {
  if (collapsed) return false
  return list === 'uncommitted' ? true : list === 'source' ? count <= 30 : count === 1
}

// "From claude and codex" on the project page (twin of app-rs/crates/chat/src/cli_sessions.rs):
// the sessions claude (`<config dir>/projects/<folder with non-alphanumerics as '-'>/<id>.jsonl`)
// and codex (`<CODEX_HOME>/sessions/Y/M/D/rollout-*-<id>.jsonl`, folder in its first line) keep
// for a project's folders. A list reads only each file's head; opening one reads it into
// entries the view folds like live events. Only plain files strictly inside the account dir.
import type { Dirent } from 'node:fs'
import fs from 'node:fs/promises'
import path from 'node:path'
import { chatSessionIdSchema, type ChatEvent } from '@shared/chat'
import type { CliSession, CliTranscriptEntry } from '@shared/ipc-contract'
import { isStrictlyInside } from '../paths'
import { createClaudeAdapter } from './claude'

const HEAD_BYTES = 64 * 1024
const META_MAX = 512 * 1024
const PER_ACCOUNT_MAX = 200
const CODEX_EXAMINE_MAX = 2000
const TITLE_MAX = 80
const TRANSCRIPT_BYTES = 32 * 1024 * 1024
const TRANSCRIPT_ENTRIES_MAX = 1200
const NOT_FOUND = 'This conversation’s file was not found.'

export interface CliAccount {
  id: string
  cli: 'claude' | 'codex'
  dir: string
}
export interface ProjectFolder {
  configured: string
  path: string
}

type Json = Record<string, unknown>
const obj = (v: unknown): Json => (v && typeof v === 'object' ? (v as Json) : {})
const str = (v: unknown): string => (typeof v === 'string' ? v : '')

/** claude's folder name: every UTF-16 unit but an ASCII letter or digit becomes '-'. */
export function claudeDirName(cwd: string): string {
  return cwd.replace(/[^a-zA-Z0-9]/g, '-')
}

const plainDir = (p: string): Promise<boolean> =>
  fs.lstat(p).then(
    (s) => s.isDirectory(),
    () => false
  )

async function safeFile(p: string, root: string): Promise<number | null> {
  try {
    const st = await fs.lstat(p)
    if (!st.isFile()) return null
    return isStrictlyInside(await fs.realpath(p), root) ? st.mtimeMs : null
  } catch {
    return null
  }
}

async function readHead(p: string, max: number): Promise<{ text: string; whole: boolean }> {
  const f = await fs.open(p, 'r')
  try {
    const size = (await f.stat()).size
    const buf = Buffer.alloc(Math.min(max, size))
    const { bytesRead } = await f.read(buf, 0, buf.length, 0)
    let end = bytesRead
    const whole = bytesRead >= size
    if (!whole) end = buf.lastIndexOf(0x0a, bytesRead - 1) + 1
    return { text: buf.subarray(0, end).toString('utf8'), whole }
  } finally {
    await f.close()
  }
}

async function readTail(p: string, max: number): Promise<{ text: string; cut: boolean }> {
  const f = await fs.open(p, 'r')
  try {
    const size = (await f.stat()).size
    const from = Math.max(0, size - max)
    const buf = Buffer.alloc(size - from)
    await f.read(buf, 0, buf.length, from)
    const start = from > 0 ? buf.indexOf(0x0a) + 1 : 0
    return { text: buf.subarray(start).toString('utf8'), cut: from > 0 }
  } finally {
    await f.close()
  }
}

function lines(text: string): Json[] {
  const out: Json[] = []
  for (const l of text.split('\n')) {
    if (!l.trim()) continue
    try {
      const v: unknown = JSON.parse(l)
      if (v && typeof v === 'object' && !Array.isArray(v)) out.push(v as Json)
    } catch {
      // A line cut short or not JSON: nothing.
    }
  }
  return out
}

const isoMs = (t: unknown): number | null => {
  const ms = typeof t === 'string' && /^\d{4}-\d{2}-\d{2}T/.test(t) ? Date.parse(t) : NaN
  return Number.isFinite(ms) ? ms : null
}

function titleOf(text: string): string {
  const flat = text.split(/\s+/).filter(Boolean).join(' ')
  const chars = [...flat]
  return chars.length <= TITLE_MAX
    ? flat
    : `${chars
        .slice(0, TITLE_MAX - 1)
        .join('')
        .trimEnd()}…`
}

const sameFolder = (a: string, b: string): boolean =>
  !!a && path.isAbsolute(a) && path.resolve(a) === path.resolve(b)

const validId = (id: string): boolean => chatSessionIdSchema.safeParse(id).success

// ---- claude ------------------------------------------------------------------------------

const SKIP = [
  '<command-name>',
  '<command-message>',
  '<local-command-',
  '<system-reminder>',
  'Caveat: ',
  '[Request interrupted'
]

function claudePrompt(v: Json): string | null {
  if (v.type !== 'user' || v.isMeta || v.isSidechain) return null
  const content = obj(v.message).content
  let text: string
  if (typeof content === 'string') text = content
  else if (Array.isArray(content)) {
    if (content.some((b) => obj(b).type === 'tool_result')) return null
    text = content
      .filter((b) => obj(b).type === 'text')
      .map((b) => str(obj(b).text))
      .join('\n')
  } else return null
  text = text.trim()
  return text && !SKIP.some((p) => text.startsWith(p)) ? text : null
}

interface Head {
  title: string | null
  startedAt: number | null
  cwd: string | null
  messages: number | null
}

function claudeHead(text: string, whole: boolean): Head {
  const head: Head = { title: null, startedAt: null, cwd: null, messages: null }
  let prompts = 0
  const answers = new Set<string>()
  for (const v of lines(text)) {
    head.startedAt ??= isoMs(v.timestamp)
    if (head.cwd === null && str(v.cwd)) head.cwd = str(v.cwd)
    const p = claudePrompt(v)
    if (p !== null) {
      prompts++
      head.title ??= titleOf(p)
    } else if (v.type === 'assistant' && !v.isSidechain)
      answers.add(str(obj(v.message).id) || `line-${answers.size}`)
  }
  head.messages = whole ? prompts + answers.size : null
  return head
}

async function claudeDirs(root: string, folders: ProjectFolder[]): Promise<[string, number][]> {
  const projects = path.join(root, 'projects')
  if (!(await plainDir(projects))) return []
  const out: [string, number][] = []
  const seen = new Set<string>()
  for (const [i, f] of folders.entries()) {
    const dir = path.join(projects, claudeDirName(f.path))
    if (!seen.has(dir) && (await plainDir(dir))) {
      seen.add(dir)
      out.push([dir, i])
    }
  }
  return out
}

const claudeFolder = (cwd: string | null, dirFolder: number, folders: ProjectFolder[]): number => {
  if (cwd === null) return dirFolder
  return folders.findIndex((f) => sameFolder(cwd, f.path))
}

async function scanClaude(acc: CliAccount, root: string, folders: ProjectFolder[]) {
  const files: { at: number; file: string; id: string; folder: number }[] = []
  for (const [dir, folder] of await claudeDirs(root, folders)) {
    const names = await fs.readdir(dir).catch(() => [] as string[])
    for (const name of names) {
      const id = name.endsWith('.jsonl') ? name.slice(0, -6) : ''
      if (!validId(id)) continue
      const file = path.join(dir, name)
      const at = await safeFile(file, root)
      if (at !== null) files.push({ at, file, id, folder })
    }
  }
  files.sort((a, b) => b.at - a.at)
  const out: CliSession[] = []
  for (const f of files) {
    if (out.length >= PER_ACCOUNT_MAX) break
    const head = await readHead(f.file, HEAD_BYTES)
      .then((h) => claudeHead(h.text, h.whole))
      .catch(() => null)
    if (!head?.title) continue
    const folder = claudeFolder(head.cwd, f.folder, folders)
    if (folder < 0) continue
    out.push({
      cli: 'claude',
      accountId: acc.id,
      sessionId: f.id,
      title: head.title,
      startedAt: head.startedAt,
      modifiedAt: Math.floor(f.at),
      messages: head.messages,
      cwd: folders[folder]!.configured
    })
  }
  return out
}

function claudeEntries(text: string): CliTranscriptEntry[] {
  const adapter = createClaudeAdapter()
  const out: CliTranscriptEntry[] = []
  lines(text).forEach((v, n) => {
    if (v.isSidechain || v.isMeta || (v.type !== 'user' && v.type !== 'assistant')) return
    const at = isoMs(v.timestamp)
    const prompt = claudePrompt(v)
    if (prompt !== null) return void out.push({ at, user: prompt })
    adapter.decode(v).events.forEach((e, k) => {
      // Each saved line holds one block, so the adapter's per-message text ids repeat.
      out.push({ at, event: e.t === 'text' ? { ...e, id: `cli-${n}-${k}` } : e })
    })
  })
  return out
}

// ---- codex -------------------------------------------------------------------------------

async function datedDirs(dir: string): Promise<string[]> {
  const list: Dirent[] = await fs.readdir(dir, { withFileTypes: true }).catch(() => [])
  return list
    .filter((d) => d.isDirectory() && /^\d{1,4}$/.test(d.name))
    .map((d) => d.name)
    .sort()
    .reverse()
    .map((n) => path.join(dir, n))
}

async function walkRollouts(
  root: string,
  visit: (file: string, name: string) => Promise<boolean>
): Promise<void> {
  const sessions = path.join(root, 'sessions')
  if (!(await plainDir(sessions))) return
  for (const y of await datedDirs(sessions))
    for (const m of await datedDirs(y))
      for (const d of await datedDirs(m)) {
        const names = (await fs.readdir(d).catch(() => [] as string[]))
          .filter((n) => n.startsWith('rollout-') && n.endsWith('.jsonl'))
          .sort()
          .reverse()
        for (const name of names) if (!(await visit(path.join(d, name), name))) return
      }
}

function codexUserText(content: unknown): string | null {
  let text: string
  if (typeof content === 'string') text = content
  else if (Array.isArray(content))
    text = content
      .filter((b) => ['input_text', 'text'].includes(str(obj(b).type)))
      .map((b) => str(obj(b).text))
      .join('\n')
  else return null
  text = text.trim()
  return text && !text.startsWith('<') && !text.startsWith('# AGENTS.md') ? text : null
}

async function codexHead(
  file: string,
  folders: ProjectFolder[]
): Promise<{ id: string; folder: number; head: Head } | null> {
  let h = await readHead(file, HEAD_BYTES).catch(() => null)
  if (h && !h.text && !h.whole) h = await readHead(file, META_MAX).catch(() => null)
  if (!h) return null
  const [meta, ...rest] = lines(h.text)
  if (!meta || meta.type !== 'session_meta') return null
  const p = obj(meta.payload)
  const folder = folders.findIndex((f) => sameFolder(str(p.cwd), f.path))
  if (folder < 0) return null
  let eventsTitle: string | null = null
  let itemsTitle: string | null = null
  let count = 0
  for (const v of rest) {
    const q = obj(v.payload)
    if (v.type === 'event_msg' && q.type === 'user_message') {
      count++
      if (eventsTitle === null) {
        const t = codexUserText(q.message)
        eventsTitle = t === null ? null : titleOf(t)
      }
    } else if (v.type === 'event_msg' && q.type === 'agent_message') count++
    else if (v.type === 'response_item' && q.type === 'message' && q.role === 'user') {
      if (itemsTitle === null) {
        const t = codexUserText(q.content)
        itemsTitle = t === null ? null : titleOf(t)
      }
    }
  }
  return {
    id: str(p.id),
    folder,
    head: {
      title: eventsTitle ?? itemsTitle,
      startedAt: isoMs(p.timestamp) ?? isoMs(meta.timestamp),
      cwd: str(p.cwd),
      messages: h.whole ? count : null
    }
  }
}

const codexIdOk = (name: string, id: string): boolean =>
  validId(id) && name.endsWith(`-${id}.jsonl`)

async function scanCodex(acc: CliAccount, root: string, folders: ProjectFolder[]) {
  const out: CliSession[] = []
  let examined = 0
  await walkRollouts(root, async (file, name) => {
    examined++
    const at = await safeFile(file, root)
    const h = at === null ? null : await codexHead(file, folders)
    if (at !== null && h?.head.title && codexIdOk(name, h.id))
      out.push({
        cli: 'codex',
        accountId: acc.id,
        sessionId: h.id,
        title: h.head.title,
        startedAt: h.head.startedAt,
        modifiedAt: Math.floor(at),
        messages: h.head.messages,
        cwd: folders[h.folder]!.configured
      })
    return out.length < PER_ACCOUNT_MAX && examined < CODEX_EXAMINE_MAX
  })
  return out.sort((a, b) => b.modifiedAt - a.modifiedAt)
}

function codexCall(name: string, args: Json): { kind: 'shell' | 'edit' | 'other'; line: string } {
  const kind = ['shell', 'exec_command', 'local_shell', 'container.exec', 'shell_command'].includes(
    name
  )
    ? 'shell'
    : name === 'apply_patch'
      ? 'edit'
      : 'other'
  const cmd = args.command
  const parts = Array.isArray(cmd) ? cmd.map(str) : null
  // `["bash", "-lc", "<script>"]`: the script is the command.
  const line = parts
    ? parts.length === 3 && /^-.*c$/.test(parts[1]!)
      ? parts[2]!
      : parts.join(' ')
    : str(cmd) || str(args.cmd) || str(Object.values(args).find((v) => str(v)))
  return { kind, line: (line.split('\n')[0] ?? '').trim().slice(0, 200) }
}

function codexOutput(v: unknown): string {
  const raw = typeof v === 'string' ? v : str(obj(v).output)
  try {
    const inner = obj(JSON.parse(raw))
    return typeof inner.output === 'string' ? inner.output : raw
  } catch {
    return raw
  }
}

function codexEntries(text: string): CliTranscriptEntry[] {
  const all = lines(text)
  const hasEvents = all.some(
    (v) => v.type === 'event_msg' && obj(v.payload).type === 'user_message'
  )
  const out: CliTranscriptEntry[] = []
  all.forEach((v, n) => {
    const at = isoMs(v.timestamp)
    const p = obj(v.payload)
    const push = (event: ChatEvent): void => void out.push({ at, event })
    if (v.type === 'event_msg' && p.type === 'user_message') {
      const t = codexUserText(p.message)
      if (t !== null) out.push({ at, user: t })
    } else if (v.type === 'event_msg' && p.type === 'agent_message' && str(p.message)) {
      push({ t: 'text', id: `cli-${n}`, delta: str(p.message) })
    } else if (v.type === 'response_item' && p.type === 'message' && !hasEvents) {
      if (p.role === 'user') {
        const t = codexUserText(p.content)
        if (t !== null) out.push({ at, user: t })
      } else if (p.role === 'assistant') {
        const t = (Array.isArray(p.content) ? p.content : [])
          .filter((b) => ['output_text', 'text'].includes(str(obj(b).type)))
          .map((b) => str(obj(b).text))
          .join('\n')
        if (t.trim()) push({ t: 'text', id: `cli-${n}`, delta: t })
      }
    } else if (
      v.type === 'response_item' &&
      ['function_call', 'custom_tool_call', 'local_shell_call'].includes(str(p.type)) &&
      str(p.call_id)
    ) {
      const name = str(p.name) || 'shell'
      const parsed = ((): Json => {
        try {
          return typeof p.arguments === 'string' ? obj(JSON.parse(p.arguments)) : obj(p.arguments)
        } catch {
          return {}
        }
      })()
      const c = codexCall(name, Object.keys(parsed).length ? parsed : obj(p.action))
      push({ t: 'tool', id: str(p.call_id), name, kind: c.kind, subtitle: c.line, preview: null })
    } else if (
      v.type === 'response_item' &&
      ['function_call_output', 'custom_tool_call_output'].includes(str(p.type)) &&
      str(p.call_id)
    ) {
      push({
        t: 'toolResult',
        id: str(p.call_id),
        output: codexOutput(p.output).slice(0, 8000),
        isError: false
      })
    }
  })
  return out
}

// ---- the list and opening one ------------------------------------------------------------

const realRoot = (dir: string): Promise<string | null> =>
  fs.realpath(dir).then(
    (r) => r,
    () => null
  )

export async function scanAccount(
  acc: CliAccount,
  folders: ProjectFolder[]
): Promise<CliSession[]> {
  const root = await realRoot(acc.dir)
  if (!root) return []
  return acc.cli === 'claude' ? scanClaude(acc, root, folders) : scanCodex(acc, root, folders)
}

/** Every account's rows, newest first, each session once, none already a chat or in History. */
export function mergeSessions(perAccount: CliSession[][], known: Set<string>): CliSession[] {
  const seen = new Set<string>()
  return perAccount
    .flat()
    .filter((r) => !known.has(r.sessionId) && !seen.has(r.sessionId) && seen.add(r.sessionId))
    .sort((a, b) => b.modifiedAt - a.modifiedAt)
}

export async function readTranscript(
  acc: CliAccount,
  folders: ProjectFolder[],
  id: string
): Promise<
  { ok: true; entries: CliTranscriptEntry[]; cwd: string } | { ok: false; error: string }
> {
  const root = validId(id) ? await realRoot(acc.dir) : null
  if (!root) return { ok: false, error: NOT_FOUND }
  let found: { file: string; folder: number } | null = null
  if (acc.cli === 'claude') {
    for (const [dir, folder] of await claudeDirs(root, folders)) {
      const file = path.join(dir, `${id}.jsonl`)
      if ((await safeFile(file, root)) === null) continue
      const h = await readHead(file, HEAD_BYTES).catch(() => null)
      const at = h ? claudeFolder(claudeHead(h.text, h.whole).cwd, folder, folders) : -1
      if (at >= 0) {
        found = { file, folder: at }
        break
      }
    }
  } else {
    await walkRollouts(root, async (file, name) => {
      if (!name.endsWith(`-${id}.jsonl`) || (await safeFile(file, root)) === null) return true
      const h = await codexHead(file, folders)
      if (h?.id !== id) return true
      found = { file, folder: h.folder }
      return false
    })
  }
  const hit = found as { file: string; folder: number } | null
  if (!hit) return { ok: false, error: NOT_FOUND }
  try {
    const { text, cut } = await readTail(hit.file, TRANSCRIPT_BYTES)
    let entries = acc.cli === 'claude' ? claudeEntries(text) : codexEntries(text)
    if (cut || entries.length > TRANSCRIPT_ENTRIES_MAX) {
      entries = [
        {
          at: null,
          event: {
            t: 'notice',
            level: 'info',
            text: 'Older messages of this conversation are not shown here.'
          }
        },
        ...entries.slice(-TRANSCRIPT_ENTRIES_MAX)
      ]
    }
    return { ok: true, entries, cwd: folders[hit.folder]!.configured }
  } catch {
    return { ok: false, error: 'This conversation’s file could not be read.' }
  }
}

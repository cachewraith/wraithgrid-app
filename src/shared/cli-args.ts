// Extra arguments for chat CLIs (Settings → Agent CLIs): one line per CLI, split like a shell
// would (spaces; '…' literal; "…" with \" and \; a backslash outside quotes keeps the next
// character) but never run through one: the pieces go to the process as argv, after
// Wraithgrid's own arguments. Flags Wraithgrid sets itself (the pipe's formats, resume,
// session, model, mode…) are dropped with a note, so a chat keeps working. Same rules in
// app-rs/crates/chat/src/extra_args.rs (both run tests/fixtures/cli-args-cases.json).
import type { PrefKey } from './prefs'

export const ARGS_CLIS = ['claude', 'codex', 'agy'] as const
export type ArgsCli = (typeof ARGS_CLIS)[number]

export const CLI_ARGS_PREF: Record<ArgsCli, PrefKey> = {
  claude: 'cliArgsClaude',
  codex: 'cliArgsCodex',
  agy: 'cliArgsAgy'
}

export const EXTRA_ARGS_MAX = 32
export const EXTRA_ARG_MAX = 1000

/** A flag Wraithgrid sets; `value`: it takes the next item as its value. */
interface Denied {
  flag: string
  value: boolean
}
const d = (value: boolean, ...flags: string[]): Denied[] => flags.map((flag) => ({ flag, value }))

export const DENIED_FLAGS: Record<ArgsCli, readonly Denied[]> = {
  claude: [
    ...d(
      true,
      '--input-format',
      '--output-format',
      '--permission-prompt-tool',
      '--resume',
      '-r',
      '--session-id',
      '--model',
      '--effort',
      '--permission-mode'
    ),
    ...d(
      false,
      '-p',
      '--print',
      '-c',
      '--continue',
      '--replay-user-messages',
      '--fork-session',
      '--no-session-persistence',
      '--dangerously-skip-permissions'
    )
  ],
  codex: [
    ...d(true, '-m', '--model', '-s', '--sandbox', '-a', '--ask-for-approval', '-C', '--cd'),
    ...d(true, '--listen'),
    ...d(false, '--full-auto', '--dangerously-bypass-approvals-and-sandbox')
  ],
  agy: [
    ...d(true, '--input-format', '--output-format', '--conversation', '--model', '--effort'),
    ...d(false, '-p', '--print', '-c', '--continue')
  ]
}

/** What cmd.exe would read as its own (a `.cmd` CLI on Windows): such an item is dropped. */
const CMD_META = /[&|<>^%"]/

export type SplitResult = { ok: true; args: string[] } | { ok: false; error: string }

/** The line as argv items, shell-style quoting; an unclosed quote is an error. */
export function splitArgs(text: string): SplitResult {
  const args: string[] = []
  let cur = ''
  let has = false
  let quote: "'" | '"' | null = null
  const chars = [...text]
  for (let i = 0; i < chars.length; i++) {
    const c = chars[i]!
    if (quote === "'") {
      if (c === "'") quote = null
      else cur += c
    } else if (quote === '"') {
      if (c === '"') quote = null
      else if (c === '\\' && (chars[i + 1] === '"' || chars[i + 1] === '\\')) cur += chars[++i]
      else cur += c
    } else if (c === "'" || c === '"') {
      quote = c
      has = true
    } else if (c === '\\' && i + 1 < chars.length) {
      cur += chars[++i]
      has = true
    } else if (/\s/.test(c)) {
      if (has) args.push(cur)
      cur = ''
      has = false
    } else {
      cur += c
      has = true
    }
  }
  if (quote)
    return { ok: false, error: `A ${quote === '"' ? 'double' : 'single'} quote is not closed.` }
  if (has) args.push(cur)
  return { ok: true, args }
}

export interface ExtraArgs {
  /** What goes after Wraithgrid's own arguments. */
  args: string[]
  /** Items left out, as typed (a denied flag with its value). */
  dropped: string[]
  /** The line could not be read at all: nothing is added. */
  error: string | null
}

/** The extra argv for `cli` from its Settings line. `windows`: cmd.exe characters are dropped. */
export function extraArgs(cli: ArgsCli, text: string, windows = false): ExtraArgs {
  const split = splitArgs(text)
  if (!split.ok) return { args: [], dropped: [], error: split.error }
  const deny = DENIED_FLAGS[cli]
  const shorts = new Set(deny.filter((x) => /^-[A-Za-z]$/.test(x.flag)).map((x) => x.flag.slice(1)))
  const args: string[] = []
  const dropped: string[] = []
  const items = split.args
  for (let i = 0; i < items.length; i++) {
    const a = items[i]!
    if (a === '--') {
      // Ends the options: whatever follows would be read as a prompt.
      dropped.push(items.slice(i).join(' '))
      break
    }
    const name = a.startsWith('-') ? a.split('=')[0]! : null
    const hit = name ? deny.find((x) => x.flag === name) : undefined
    // `-pc`: short flags together.
    const cluster =
      !hit &&
      name !== null &&
      /^-[A-Za-z]{2,}$/.test(name) &&
      !a.includes('=') &&
      [...name.slice(1)].some((ch) => shorts.has(ch))
    if (hit || cluster) {
      const next = items[i + 1]
      if (hit?.value && !a.includes('=') && next !== undefined && !next.startsWith('-')) {
        dropped.push(`${a} ${next}`)
        i++
      } else dropped.push(a)
      continue
    }
    if (
      a.length > EXTRA_ARG_MAX ||
      /[\0\r\n]/.test(a) ||
      (windows && CMD_META.test(a)) ||
      args.length >= EXTRA_ARGS_MAX
    ) {
      dropped.push(a)
      continue
    }
    args.push(a)
  }
  return { args, dropped, error: null }
}

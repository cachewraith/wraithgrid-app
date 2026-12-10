// The `/` menu in the chat box: Wraithgrid's own commands, then the CLI's skills and
// commands (from its own list); the ones that only work in the CLI's screen are left out, as
// chats have no terminal view (#110). codex skills are named as `$name` instead, and also open from a `$` word (#96).
// An `@` word lists the project's files (#159). Pure.
import type { ChatCommand } from '@shared/chat'

export type SlashGroup = 'app' | 'skill' | 'builtin' | 'file'

export interface SlashItem {
  name: string
  description: string
  argumentHint: string
  aliases: string[]
  group: SlashGroup
  /** The plugin a skill comes from (`postman` of `postman:api-testing`). */
  source: string | null
  /** What goes before the name in the text: `$` for a codex skill, `@` for a file. */
  sigil: '/' | '$' | '@'
}

export const SLASH_GROUP_LABEL: Record<SlashGroup, string> = {
  app: 'Wraithgrid',
  skill: 'Skills and commands',
  builtin: 'Built in',
  file: 'Files'
}
const GROUP_ORDER: SlashGroup[] = ['app', 'skill', 'builtin', 'file']

/**
 * Handled by Wraithgrid itself; the CLI's commands of the same name are hidden. One with an
 * `argumentHint` is typed out with its text and sent (`/side <question>`); the others run
 * when picked.
 */
export const APP_COMMANDS: SlashItem[] = [
  {
    name: 'new',
    description: 'Start a new conversation in this chat',
    aliases: ['clear'],
    argumentHint: '',
    group: 'app',
    source: null,
    sigil: '/'
  },
  {
    name: 'model',
    description: 'Switch the model',
    aliases: [],
    argumentHint: '',
    group: 'app',
    source: null,
    sigil: '/'
  },
  {
    name: 'effort',
    description: 'How long it thinks: low to max',
    aliases: [],
    argumentHint: '',
    group: 'app',
    source: null,
    sigil: '/'
  },
  {
    name: 'mode',
    description: 'How much it may do without asking: plan, accept edits, auto…',
    aliases: ['permissions'],
    argumentHint: '',
    group: 'app',
    source: null,
    sigil: '/'
  },
  {
    name: 'usage',
    description: 'Open the usage panel: limits, cost and tokens',
    aliases: [],
    argumentHint: '',
    group: 'app',
    source: null,
    sigil: '/'
  },
  {
    name: 'side',
    description: 'Ask a side question in a separate chat beside this one',
    aliases: ['btw'],
    argumentHint: '<question>',
    group: 'app',
    source: null,
    sigil: '/'
  }
]

const TAKEN = new Set(APP_COMMANDS.flatMap((c) => [c.name, ...c.aliases]))

/** The menu's items for a chat: ours, then the CLI's, grouped. */
export function buildSlashItems(commands: ChatCommand[], terminalOnly: string[]): SlashItem[] {
  const term = new Set(terminalOnly)
  const theirs = commands
    .filter((c) => !TAKEN.has(c.name) && !term.has(c.name))
    .map((c): SlashItem => {
      const source = c.name.includes(':') ? c.name.slice(0, c.name.indexOf(':')) : null
      return {
        name: c.name,
        // claude starts a plugin's descriptions with "(plugin) "; the badge says that.
        description: source ? c.description.replace(/^\([^)]*\)\s*/, '') : c.description,
        argumentHint: c.argumentHint,
        aliases: c.aliases,
        group: c.builtin ? 'builtin' : 'skill',
        source,
        sigil: c.mention ? '$' : '/'
      }
    })
  return [...APP_COMMANDS, ...theirs].sort(
    (a, b) => GROUP_ORDER.indexOf(a.group) - GROUP_ORDER.indexOf(b.group)
  )
}

/**
 * What the `/` menu lists: everything, or without the skills and the CLI's own commands when
 * Settings → Skills in the / menu (`slashSkills`) is off. A `$` word still lists codex skills.
 */
export function slashMenuItems(items: SlashItem[], skills: boolean): SlashItem[] {
  return skills ? items : items.filter((i) => i.group !== 'skill')
}

/**
 * The text after `/` while the caret is still in the first word of a message that starts
 * with `/`; null when the menu should not show.
 */
export function slashQuery(text: string, caret: number): string | null {
  if (!text.startsWith('/')) return null
  const head = text.slice(0, caret)
  if (caret < 1 || /\s/.test(head)) return null
  return head.slice(1)
}

/**
 * The `$word` the caret ends (start of the text or after a space), for the skills menu:
 * where it starts and the text after `$`; null when the caret is not in one.
 */
export function mentionQuery(text: string, caret: number): { start: number; query: string } | null {
  const m = /(?:^|\s)\$([A-Za-z0-9_.:-]{0,100})$/.exec(text.slice(0, caret))
  if (!m) return null
  return { start: caret - m[1]!.length - 1, query: m[1]! }
}

/**
 * The `@path` the caret ends (start of the text or after a space), for the file menu: where
 * it starts and the text after `@`; null when the caret is not in one (an email's `@` isn't).
 */
export function fileQuery(text: string, caret: number): { start: number; query: string } | null {
  const m = /(?:^|\s)@([^\s@]{0,300})$/.exec(text.slice(0, caret))
  if (!m) return null
  return { start: caret - m[1]!.length - 1, query: m[1]! }
}

/** A path from main's file list as a menu item. */
export function fileItem(path: string): SlashItem {
  return {
    name: path,
    description: '',
    argumentHint: '',
    aliases: [],
    group: 'file',
    source: null,
    sigil: '@'
  }
}

/** A sent message's `@path` mentions (with a `/` or `.` in them, so `@someone` isn't one). */
export function splitMentions(text: string): { text: string; mention: boolean }[] {
  const out: { text: string; mention: boolean }[] = []
  const re = /(^|\s)(@[^\s@]*[./][^\s@]*)/g
  let at = 0
  for (let m = re.exec(text); m; m = re.exec(text)) {
    const start = m.index + m[1]!.length
    if (start > at) out.push({ text: text.slice(at, start), mention: false })
    out.push({ text: m[2]!, mention: true })
    at = start + m[2]!.length
  }
  if (at < text.length) out.push({ text: text.slice(at), mention: false })
  return out
}

function subsequence(q: string, s: string): boolean {
  let i = 0
  for (const ch of s) if (ch === q[i]) i++
  return i === q.length
}

function score(item: SlashItem, q: string): number {
  const name = item.name.toLowerCase()
  const short = name.includes(':') ? name.slice(name.indexOf(':') + 1) : name
  const aliases = item.aliases.map((a) => a.toLowerCase())
  if (name === q || short === q || aliases.includes(q)) return 100
  if (name.startsWith(q)) return 80
  if (short.startsWith(q)) return 75
  if (aliases.some((a) => a.startsWith(q))) return 70
  if (name.includes(q)) return 50
  if (subsequence(q, short)) return 30
  if (q.length >= 3 && item.description.toLowerCase().includes(q)) return 15
  return 0
}

/** Items matching what was typed, best first; everything (grouped) for a bare `/`. */
export function rankSlash(items: SlashItem[], query: string, limit = 80): SlashItem[] {
  const q = query.toLowerCase()
  if (!q) return items.slice(0, limit)
  return items
    .map((item) => ({ item, s: score(item, q) }))
    .filter((x) => x.s > 0)
    .sort(
      (a, b) =>
        b.s - a.s ||
        GROUP_ORDER.indexOf(a.item.group) - GROUP_ORDER.indexOf(b.item.group) ||
        a.item.name.localeCompare(b.item.name)
    )
    .slice(0, limit)
    .map((x) => x.item)
}

/** A sent message's leading `/command`, to draw it as a chip; null for plain text. */
export function leadingCommand(text: string): { name: string; rest: string } | null {
  const m = /^\/([A-Za-z0-9_.:-]{1,100})(\s[\s\S]*)?$/.exec(text)
  return m ? { name: m[1]!, rest: (m[2] ?? '').trimStart() } : null
}

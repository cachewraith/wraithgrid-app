/**
 * A chat's name from the AI's first reply (#183). Prompts open with filler, questions or pasted
 * links; the reply usually says what the task is. Plain text rules, so every CLI gets the same
 * name with no extra call to the provider.
 */

/** Words a title keeps; more ends in an ellipsis. */
const TITLE_WORDS = 8
const TITLE_CHARS = 64

/** Headings that name a section, not the chat. */
const GENERIC = new Set([
  'summary',
  'overview',
  'plan',
  'changes',
  'done',
  'result',
  'results',
  'answer',
  'tl;dr',
  'tldr',
  'notes',
  'next steps',
  'conclusion',
  'details',
  'context',
  'background'
])

/** Openers that carry no subject: "Sure!", "Great question.", "Okay, ". */
const FILLER =
  /^(?:(?:sure|okay|ok|alright|all right|great|got it|yes|yeah|no|absolutely|certainly|of course|perfect|right|understood|good (?:question|catch|idea)|great (?:question|catch|idea)|hi|hello|hey)(?:\s+there)?\s*[!,.:;—–-]+\s*)+/i
/** "I'll …", "Let me …": the rest is the task. */
const LEAD = /^(?:i'll|i will|i'm going to|i am going to|let me|let's|i can|i'd|here's|here is)\s+/i

/** Markdown and links out, inline code kept as its text, one line. */
function plain(text: string): string {
  return text
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/<\/?[a-z][^>]*>/gi, ' ')
    .replace(/\b(?:https?|file|ftp):\/\/\S+/gi, ' ')
    .replace(/\bwww\.\S+/gi, ' ')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/(\*\*|__|\*|_|~~)(?=\S)([^*_~]+?)\1/g, '$2')
    .replace(/[*_~`#>|]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
}

/** Openers and "I'll"/"Let me" off the front. */
function dropFiller(text: string): string {
  let t = text
  for (let i = 0; i < 3; i++) {
    const before = t
    t = t.replace(FILLER, '').replace(LEAD, '').trim()
    if (t === before) break
  }
  return t
}

function tidy(line: string): string {
  let t = dropFiller(plain(line))
  t = t.replace(/[\s,.;:!?—–-]+$/, '').replace(/^[\s,.;:!?—–-]+/, '')
  if (!t) return ''
  t = t[0]!.toUpperCase() + t.slice(1)
  const words = t.split(' ')
  let out = words.slice(0, TITLE_WORDS).join(' ')
  let cut = words.length > TITLE_WORDS
  if (out.length > TITLE_CHARS) {
    const space = out.lastIndexOf(' ', TITLE_CHARS)
    out = out.slice(0, space > 20 ? space : TITLE_CHARS)
    cut = true
  }
  return cut ? `${out.replace(/[\s,.;:!?—–-]+$/, '')}…` : out
}

/** Enough to name something: a few letters, not a section word. */
function usable(t: string): boolean {
  const bare = t.replace(/…$/, '').toLowerCase()
  return /\p{L}.*\p{L}.*\p{L}/u.test(bare) && !GENERIC.has(bare)
}

/** The first sentence of a paragraph: up to `. ! ?` before a space, or a colon. */
function firstSentence(para: string): string {
  const m = /^(.+?)(?:[.!?](?=\s|$)|:(?=\s|$))/.exec(para)
  return m ? m[1]! : para
}

/**
 * A short one-line name (≤ 8 words) from an assistant's reply text: its first heading that isn't a
 * section word, else the first sentence that says something. Null when nothing fits: the caller
 * keeps the prompt-based name.
 */
export function titleFromReply(text: string): string | null {
  const body = text.replace(/```[\s\S]*?(?:```|$)/g, '\n').replace(/~~~[\s\S]*?(?:~~~|$)/g, '\n')
  const lines = body.split('\n')
  for (const line of lines) {
    const h = /^\s{0,3}#{1,6}\s+(.+)$/.exec(line)
    if (!h) continue
    const t = tidy(h[1]!)
    if (usable(t)) return t
  }
  // Paragraphs: tables and rules say nothing; list items and quotes still might.
  const paras = body
    .split(/\n\s*\n/)
    .map((p) =>
      p
        .split('\n')
        .filter((l) => !/^\s*(?:\||[-*_=]{3,}\s*$|#)/.test(l))
        .map((l) => l.replace(/^\s*(?:[-*+]|\d+[.)])\s+/, ''))
        .join(' ')
    )
    .filter((p) => p.trim())
  for (const para of paras) {
    const t = tidy(firstSentence(dropFiller(plain(para))))
    if (usable(t)) return t
  }
  return null
}

/**
 * The assistant's text of the last turn in a thread's items: everything said after the last user
 * message. Empty when the turn said nothing.
 */
export function lastReplyText(items: readonly { kind: string; text?: string }[]): string {
  let i = items.length - 1
  while (i >= 0 && items[i]!.kind !== 'user') i--
  return items
    .slice(i + 1)
    .filter((it) => it.kind === 'assistant' && it.text)
    .map((it) => it.text!)
    .join('\n\n')
}

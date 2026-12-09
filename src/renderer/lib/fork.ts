// Fork a chat from a reply, and side chats: both start a new session that knows the
// conversation so far through the rewind seed (#170, `buildRewindSeed`), sent ahead of their
// first message. Which items go, the words they use, and `/side` parsing. Pure.
import type { AgentCli } from '@shared/agent-clis'
import { buildRewindSeed } from './chat-handoff'
import type { ChatItem } from './chat-thread'
import { splitQuotes } from './quotes'

export const FORK_SEED_HEADER =
  'Earlier in this conversation (this chat was copied from another one to carry on from here; files were not changed):\n\n'

export const SIDE_SEED_HEADER =
  'The main conversation so far (you are answering a side question about it in a separate chat; keep the answer short and change no files unless asked):\n\n'

/**
 * The items a fork carries: the conversation up to and including assistant reply `replyId`,
 * or all of it for null. Null when that reply is not in the chat (any more).
 */
export function forkItems(items: readonly ChatItem[], replyId: string | null): ChatItem[] | null {
  if (replyId === null) return items.length ? [...items] : null
  const at = items.findIndex((it) => it.id === replyId && it.kind === 'assistant')
  return at < 0 ? null : items.slice(0, at + 1)
}

/** A fork's seed: '' when nothing was said yet. */
export function forkSeed(items: ChatItem[], cli: AgentCli): string {
  return buildRewindSeed(items, cli, FORK_SEED_HEADER)
}

/** A side chat's seed: the parent conversation so far. */
export function sideSeed(items: ChatItem[], cli: AgentCli): string {
  return buildRewindSeed(items, cli, SIDE_SEED_HEADER)
}

const TITLE_MAX = 128
const FORK_MARK = ' (fork)'

/** "<title> (fork)": a fork of a fork is marked once. */
export function forkTitle(title: string): string {
  const base = title.trim().replace(/ \(fork\)$/, '') || 'Chat'
  return `${base.slice(0, TITLE_MAX - FORK_MARK.length)}${FORK_MARK}`
}

/** The line across a fork's view where its own conversation begins. */
export function forkDivider(title: string, at: Date): string {
  const time = at.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
  const name = title.length > 60 ? `${title.slice(0, 57)}…` : title
  return `Forked from “${name}” · new session · ${time}`
}

/**
 * A message that asks in a side chat: `/side <question>` or `/btw <question>`, after any
 * quotes it replies to. Null for any other message; the question may be '' (just open it).
 */
export function sideCommand(text: string): { question: string; quote: string | null } | null {
  const { quotes, rest } = splitQuotes(text)
  const m = /^\/(?:side|btw)(?:\s+([\s\S]*))?$/.exec(rest.trim())
  if (!m) return null
  return { question: (m[1] ?? '').trim(), quote: quotes.length ? quotes.join('\n\n') : null }
}

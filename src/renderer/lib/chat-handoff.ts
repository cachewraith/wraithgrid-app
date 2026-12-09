// Cross-CLI handoffs (#78) carry visible text only; newest messages survive the size cap.
import { AGENT_PROVIDER_LABEL, type AgentCli } from '@shared/agent-clis'
import type { ChatItem } from './chat-thread'

export interface ChatHandoff {
  text: string
  messages: number
  fromCli: AgentCli
}

export function buildHandoff(
  items: ChatItem[],
  cli: AgentCli,
  account: string,
  maxChars = 20_000,
  maxMessages = 60,
  header = `Continuing a conversation from ${AGENT_PROVIDER_LABEL[cli]} (${account}):\n\n`
): ChatHandoff {
  let remaining = Math.max(0, maxChars - header.length)
  const parts: string[] = []
  for (let i = items.length - 1; i >= 0 && parts.length < maxMessages; i--) {
    const item = items[i]!
    if ((item.kind !== 'user' && item.kind !== 'assistant') || !item.text.trim()) continue
    const prefix = `${item.kind}: `
    const gap = parts.length ? 2 : 0
    if (remaining <= prefix.length + gap) break
    const available = remaining - prefix.length - gap
    const text = item.text.length > available ? item.text.slice(-available) : item.text
    parts.unshift(prefix + text)
    remaining -= prefix.length + text.length + gap
    if (text.length !== item.text.length) break
  }
  return {
    text: (header + parts.join('\n\n')).slice(0, maxChars),
    messages: parts.length,
    fromCli: cli
  }
}

/** What a rewound conversation's seed says first. */
export const REWIND_SEED_HEADER =
  'Earlier in this conversation (it was rewound to this point, and files may have been restored to how they were then):\n\n'

/**
 * A rewound conversation (#170) goes on in a new session: the messages before the rewind
 * point as text, sent ahead of the next message. '' when there were none. A fork and a side
 * chat start their sessions the same way, under their own `header`.
 */
export function buildRewindSeed(
  items: ChatItem[],
  cli: AgentCli,
  header = REWIND_SEED_HEADER
): string {
  // A handoff from another CLI is history too: it goes as the message it was.
  const plain = items.map((it): ChatItem =>
    it.kind === 'handoff' ? { kind: 'user', id: it.id, text: it.text, images: 0 } : it
  )
  const h = buildHandoff(plain, cli, '', 20_000, 60, header)
  return h.messages ? h.text : ''
}

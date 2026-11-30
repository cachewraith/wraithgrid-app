// Messages sent while a chat works (settings, `whileWorking`): kept here until its turn ends, or
// given to the CLI at once, which takes them into the running turn. Pure; the store holds them.
import type { AgentCli } from '@shared/agent-clis'
import type { ChatImage } from '@shared/chat'
import type { Prefs } from '@shared/prefs'
import type { ChatThread } from './chat-thread'

export interface QueuedMessage {
  id: number
  text: string
  images: ChatImage[]
}

/** Per chat; more go to the CLI straight away. */
export const QUEUE_MAX = 20

/**
 * CLIs that take a message into a running turn: claude reads it before its next step, codex
 * steers the turn. agy would start another one after it, so its messages wait here.
 */
const STEERS: readonly AgentCli[] = ['claude', 'codex']

/** Whether a message sent now waits for the running turn to end. */
export function waitsItsTurn(
  mode: Prefs['whileWorking'],
  cli: AgentCli | null,
  busy: boolean,
  waiting: number
): boolean {
  if (!busy || waiting >= QUEUE_MAX) return false
  return mode === 'queue' || !cli || !STEERS.includes(cli)
}

/** A turn that failed (a limit, a crash) leaves the queue to the user: sending on would fail too. */
export function turnFailed(t: ChatThread): boolean {
  for (let i = t.items.length - 1; i >= 0; i--) {
    const it = t.items[i]!
    if (it.kind === 'turn') return it.error !== null
    if (it.kind === 'user') return false
  }
  return false
}

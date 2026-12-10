// What a screen reader hears from a chat (Settings → Read out, `announce`) and what the window
// title says about the focused chat (Settings → State in the window title, `titleStatus`). Pure,
// so the rules are tested without a window.
import type { ToolKind } from '@shared/chat'
import type { PaneStatus } from '@shared/types'
import type { ChatItem } from './chat-thread'
import { stepTextOf, type ToolItem } from './chat-steps'
import { speakableText } from './read-aloud'

export type Announce = 'status' | 'messages' | 'everything'

/** How much of a finished answer is read out. */
export const ANSWER_CHARS = 200

const STEP_VERB: Record<ToolKind, string> = {
  shell: 'Ran',
  edit: 'Edited',
  read: 'Read',
  search: 'Searched',
  web: 'Fetched',
  agent: 'Agent',
  todo: 'Tasks',
  other: 'Used'
}

export interface ChatState {
  busy: boolean
  /** A tool waits for an approval or a question for its answer. */
  asking: boolean
}

export interface Heard {
  /** What to read out, in order. */
  say: string[]
  /** Items before this index are done with: their text or step was said or let go. */
  from: number
}

/**
 * What changed between two looks at a chat, as words. status: Working, Done, Needs approval;
 * messages: also each answer once it is finished (its first 200 characters, as plain text);
 * everything: also each step as it starts ("Ran npm test"). `from` is the last look's.
 */
export function heard(
  before: ChatState,
  after: ChatState,
  items: readonly ChatItem[],
  from: number,
  mode: Announce,
  cwd: string,
  home: string
): Heard {
  const say: string[] = []
  if (after.asking && !before.asking) say.push('Needs approval')
  if (after.busy && !before.busy) say.push('Working')
  let next = Math.min(from, items.length)
  if (mode !== 'status') {
    for (let i = next; i < items.length; i++) {
      const it = items[i]!
      if (it.kind === 'assistant') {
        // Still being written: said once it is done.
        if (after.busy && i === items.length - 1) break
        const text = speakableText(it.text, ANSWER_CHARS * 2)
          .slice(0, ANSWER_CHARS)
          .trim()
        if (text) say.push(text)
      } else if (it.kind === 'tool' && mode === 'everything') {
        const what = stepTextOf(it as ToolItem, cwd, home).text
        say.push(`${STEP_VERB[it.toolKind]} ${what}`.trim())
      }
      next = i + 1
    }
  } else next = items.length
  if (before.busy && !after.busy) say.push('Done')
  return { say, from: next }
}

/** The focused chat's state at the start of the window title; null: nothing to say. */
export function titleState(status: PaneStatus | null | undefined): string | null {
  if (status === 'running' || status === 'background') return '● Working'
  if (status === 'approval') return 'Approval'
  if (status === 'login') return 'Sign in'
  return null
}

/** "● Working — Wraithgrid — project", or the title as it was. */
export function titleWithState(title: string, status: PaneStatus | null | undefined): string {
  const state = titleState(status)
  return state ? `${state} — ${title}` : title
}

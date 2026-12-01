// What each message is told (#178). Pure, so a test can say which ones a switch renders again.
import type { ChatItem } from './chat-thread'

/** Drawn at once when a chat opens; the rest follows in pieces, newest first. */
export const FIRST_ROWS = 40
export const MORE_ROWS = 40

/** Whether a turn going on changes how this item is drawn: only a tool that isn't done. */
const livesOn = (it: ChatItem): boolean =>
  it.kind === 'tool' &&
  (it.output === null || it.toolKind === 'todo' || (!!it.approval && it.approval.decided === null))

/** A settled message gets the same three values whatever its pane and turn do. */
export function rowState(
  it: ChatItem,
  streamingId: string | null,
  busy: boolean,
  visible: boolean
): { live: boolean; streaming: boolean; visible: boolean } {
  const streaming = it.id === streamingId
  return { live: busy && livesOn(it), streaming, visible: streaming && visible }
}

/** The first row to draw next: a piece more, all of a short rest. */
export function earlier(first: number): number {
  return first <= MORE_ROWS ? 0 : first - MORE_ROWS
}

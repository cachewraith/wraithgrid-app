// A side chat's answer can come as several text parts (between tool steps). Copy and Add to
// chat belong to the whole answer, once, under its last part. Pure, so it is tested alone.
import type { ChatItem } from './chat-thread'

/**
 * For each answer's last text part: the id → the whole answer's text (its parts joined by a blank
 * line). An answer ends at the next user message or turn end; the one still streaming
 * (`busy`) gets none yet.
 */
export function sideAnswers(items: readonly ChatItem[], busy: boolean): Map<string, string> {
  const out = new Map<string, string>()
  let parts: string[] = []
  let lastId: string | null = null
  const close = (): void => {
    if (lastId && parts.some((p) => p.trim())) out.set(lastId, parts.join('\n\n'))
    parts = []
    lastId = null
  }
  for (const it of items) {
    if (it.kind === 'assistant') {
      parts.push(it.text)
      lastId = it.id
    } else if (it.kind === 'user' || it.kind === 'turn') close()
  }
  if (!busy) close()
  return out
}

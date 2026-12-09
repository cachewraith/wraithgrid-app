// Read aloud: a reply's prose as plain text to speak. Code blocks are left out, links are read
// by their text (never the address), lists and headings become sentences. Pure, so it is
// tested without a speech engine; the player is `speech-player.ts`.
import { SPEAK_TEXT_MAX } from '@shared/ipc-contract'
import { parseMarkdown, type Block, type Inline } from './markdown'

/** The most text one read speaks (the OS speech fallback gets it as one message). */
export const SPEAK_MAX = SPEAK_TEXT_MAX

const inline = (parts: Inline[]): string =>
  parts
    .map((p) => (p.t === 'text' || p.t === 'code' ? p.v : inline(p.c)))
    .join('')
    // Bare addresses written as text are not read out either.
    .replace(/\bhttps?:\/\/\S+/g, '')

/** A line ends as a sentence, so a voice pauses between headings, items and paragraphs. */
const sentence = (s: string): string => {
  const t = s.replace(/\s+/g, ' ').trim()
  if (!t) return ''
  return /[.!?:;…]$/.test(t) ? t : `${t}.`
}

function blockText(b: Block): string[] {
  switch (b.type) {
    case 'code':
    case 'hr':
      return []
    case 'heading':
    case 'para':
      return [sentence(inline(b.c))]
    case 'list':
      return b.items.flatMap((it) => [sentence(inline(it.c)), ...(it.sub ? blockText(it.sub) : [])])
    case 'quote':
      return b.blocks.flatMap(blockText)
    case 'table':
      return [b.head, ...b.rows].map((row) => sentence(row.map(inline).join(', ')))
  }
}

/** What "Read aloud" says for a reply's markdown: '' when it is all code. */
export function speakableText(markdown: string, max = SPEAK_MAX): string {
  const text = parseMarkdown(markdown).flatMap(blockText).filter(Boolean).join('\n')
  if (text.length <= max) return text
  // Cut at the last sentence end that fits.
  const cut = text.slice(0, max)
  const end = Math.max(cut.lastIndexOf('. '), cut.lastIndexOf('\n'))
  return (end > max / 2 ? cut.slice(0, end + 1) : cut).trim()
}

/**
 * The text in pieces of at most `max` chars, split after sentences (then words): a browser
 * voice can stop by itself partway through one long utterance.
 */
export function speechChunks(text: string, max = 240): string[] {
  const out: string[] = []
  let cur = ''
  const push = (): void => {
    if (cur.trim()) out.push(cur.trim())
    cur = ''
  }
  // A sentence with its end mark and the space after it.
  const sentences = text.match(/[^.!?…\n]+[.!?…]*\s*/g) ?? []
  for (const s of sentences) {
    if (cur && cur.length + s.length > max) push()
    if (s.length <= max) {
      cur += s
      continue
    }
    // One sentence longer than a piece: by words.
    for (const w of s.split(/(?<=\s)/)) {
      if (cur && cur.length + w.length > max) push()
      cur += w.length > max ? w.slice(0, max) : w
    }
  }
  push()
  return out
}

// Preview annotations (#171): notes pinned to elements of the preview's page, sent to the chat
// as one screenshot with numbered markers plus a text block per note. Pure: the messages the
// in-page picker (src/renderer/lib/annotate-page.ts) and the app trade, their checks (the page
// is not ours: everything it says is capped), the marker placement and the attachment's text.
import { z } from 'zod'
import { problemLines } from './preview'

/** A box in the page's viewport, CSS px. */
export interface AnnotateRect {
  x: number
  y: number
  width: number
  height: number
}

/** What the picker read off a clicked element. */
export interface PickedElement {
  /** A CSS selector that matches this element alone (` >>> ` steps into a shadow root). */
  selector: string
  tag: string
  id: string
  classes: string[]
  /** Its text, whitespace collapsed and cut (a field's placeholder, never its value). */
  text: string
  rect: AnnotateRect
  /** Key computed styles (font, colour, margin, padding…). */
  styles: Record<string, string>
  /** Where it was written, when the dev build says (React/Vue); best effort. */
  source: string | null
}

/** A note pinned to an element; its number is its place in the list. */
export interface Annotation {
  key: string
  comment: string
  el: PickedElement
}

/** App → page. */
export type PickerCommand =
  | { type: 'start' }
  | { type: 'stop' }
  /** The notes the page should keep boxes for (found again by selector after a reload). */
  | { type: 'track'; items: { key: string; selector: string }[] }
  /** Report the boxes now, changed or not. */
  | { type: 'measure' }

/** How many notes one page keeps. */
export const ANNOTATE_MAX = 30
const SELECTOR_MAX = 600
const TEXT_MAX = 200
const COMMENT_MAX = 2000

const num = z.number().finite().min(-1e6).max(1e6)
const rect = z.object({ x: num, y: num, width: num.min(0), height: num.min(0) })
const viewport = z.object({ width: num.positive(), height: num.min(0) })
const short = (n: number) => z.string().transform((s) => s.slice(0, n))
const key = z.string().regex(/^[\w-]{1,40}$/)

const picked = z.object({
  selector: z.string().min(1).max(SELECTOR_MAX),
  tag: short(40),
  id: short(120),
  classes: z
    .array(z.string())
    .transform((c) => c.slice(0, 12).map((s) => s.slice(0, 80)))
    .catch([]),
  text: short(TEXT_MAX),
  rect,
  styles: z
    .record(z.string(), z.string())
    .transform((r) =>
      Object.fromEntries(
        Object.entries(r)
          .slice(0, 16)
          .map(([k, v]) => [k.slice(0, 40), v.slice(0, 160)])
      )
    )
    .catch({}),
  source: short(400).nullable().catch(null)
})

const failure = z.object({ method: short(12), url: short(2000), result: short(120) })

const message = z.discriminatedUnion('type', [
  /** A new document whose loader answers (Tauri). */
  z.object({ type: z.literal('hello') }),
  z.object({ type: z.literal('started') }),
  z.object({ type: z.literal('escape') }),
  z.object({ type: z.literal('pick'), key, el: picked, viewport }),
  z.object({
    type: z.literal('frame'),
    viewport,
    hover: z.object({ rect, label: short(120) }).nullable(),
    /** Sent because the pointer moved over the page (not because a box changed). */
    moved: z.literal(true).optional().catch(undefined),
    rects: z.record(key, rect.nullable())
  }),
  /** Console errors and failed requests since the page loaded (Tauri's loader keeps them). */
  z.object({
    type: z.literal('report'),
    errors: z.array(short(600)).max(50),
    failed: z.array(failure).max(50)
  })
])

/** Page → app. */
export type PickerMessage = z.infer<typeof message>

/** A message from the page, checked; null when it isn't one of ours. */
export function parsePickerMessage(raw: unknown): PickerMessage | null {
  const r = message.safeParse(raw)
  return r.success ? r.data : null
}

/** The prefix of the picker's messages in the page's console (Electron's <webview>). */
export const PICKER_CONSOLE_PREFIX = '⁣wg-annotate⁣'

/** A console line from the page: the picker's message, or null. */
export function pickerConsoleMessage(line: string): PickerMessage | null {
  if (!line.startsWith(PICKER_CONSOLE_PREFIX)) return null
  try {
    return parsePickerMessage(JSON.parse(line.slice(PICKER_CONSOLE_PREFIX.length)))
  } catch {
    return null
  }
}

/** A marker's badge: its number at the top-left corner of the box, kept inside the image. */
export interface MarkerSpot {
  n: number
  /** The element's box, scaled. */
  box: AnnotateRect
  /** The badge's centre. */
  cx: number
  cy: number
}

/** Where markers go on an image of `width`×`height` px showing the page at `scale` px per CSS px;
 *  notes whose element isn't on the page get none. */
export function markerSpots(
  marks: { n: number; rect: AnnotateRect | null }[],
  scale: number,
  size: { width: number; height: number },
  radius: number
): MarkerSpot[] {
  const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), Math.max(lo, hi))
  const out: MarkerSpot[] = []
  for (const m of marks) {
    if (!m.rect) continue
    const box = {
      x: m.rect.x * scale,
      y: m.rect.y * scale,
      width: m.rect.width * scale,
      height: m.rect.height * scale
    }
    // Off screen (scrolled away): no marker; the text still describes it.
    if (
      box.x > size.width ||
      box.y > size.height ||
      box.x + box.width < 0 ||
      box.y + box.height < 0
    )
      continue
    out.push({
      n: m.n,
      box,
      cx: clamp(box.x, radius + 1, size.width - radius - 1),
      cy: clamp(box.y, radius + 1, size.height - radius - 1)
    })
  }
  return out
}

/** One line, quoted: page text can't start lines of its own in the report. */
const quoted = (s: string, max: number) =>
  JSON.stringify(s.replace(/\s+/g, ' ').trim().slice(0, max))
const round = (v: number) => Math.round(v)

/** `<button id="save" class="btn primary">`. */
export function elementTag(el: Pick<PickedElement, 'tag' | 'id' | 'classes'>): string {
  const id = el.id ? ` id=${quoted(el.id, 120)}` : ''
  const cls = el.classes.length ? ` class=${quoted(el.classes.join(' '), 300)}` : ''
  return `<${el.tag.replace(/[^\w-]/g, '') || 'element'}${id}${cls}>`
}

/** What "Send to chat" says about the annotated page, and the chip's summary. */
export function annotationReport(p: {
  url: string
  viewport: { width: number; height: number } | null
  annotations: Annotation[]
  errors: string[]
  failed: { method: string; url: string; result: string }[]
  /** Whether the screenshot with the markers is attached. */
  shot: boolean
}): { label: string; text: string } {
  let path = p.url
  try {
    const u = new URL(p.url)
    path = u.pathname + u.search
  } catch {
    // Not a URL: shown as is.
  }
  const n = (k: number, one: string) => `${k} ${one}${k === 1 ? '' : 's'}`
  const vp = p.viewport ? ` (viewport ${round(p.viewport.width)}×${round(p.viewport.height)})` : ''
  const lines = [
    `Annotated preview of ${p.url}${vp}: ${n(p.annotations.length, 'note')}` +
      (p.shot ? ', numbered as in the screenshot.' : ' (no screenshot).')
  ]
  p.annotations.forEach((a, i) => {
    const el = a.el
    const comment = a.comment.trim().slice(0, COMMENT_MAX)
    lines.push('')
    const [first = '', ...more] = comment ? comment.split(/\r?\n/) : ['(no comment)']
    lines.push(`${i + 1}. ${first}`)
    for (const l of more) lines.push(`   ${l}`)
    lines.push(`   Element: ${elementTag(el)}`)
    lines.push(`   Selector: ${el.selector.replace(/\s+/g, ' ').slice(0, SELECTOR_MAX)}`)
    if (el.text) lines.push(`   Text: ${quoted(el.text, TEXT_MAX)}`)
    const r = el.rect
    lines.push(
      `   Box: x ${round(r.x)}, y ${round(r.y)}, ${round(r.width)}×${round(r.height)} (CSS px in the viewport)`
    )
    const styles = Object.entries(el.styles)
      .map(([k, v]) => `${k} ${v.replace(/\s+/g, ' ')}`)
      .join('; ')
    if (styles) lines.push(`   Styles: ${styles}`)
    if (el.source) lines.push(`   Source: ${el.source.replace(/\s+/g, ' ')}`)
  })
  lines.push('')
  lines.push(...problemLines(p.errors, p.failed))
  return {
    label:
      `Preview ${path} · ${n(p.annotations.length, 'note')} · ` +
      `${n(p.errors.length, 'console error')} · ${n(p.failed.length, 'failed request')}`,
    text: lines.join('\n')
  }
}

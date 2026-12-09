import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type RefObject
} from 'react'
import { findCount, findInTexts, stepFind } from '../../lib/chat-find'
import { IconArrowDown, IconArrowUp, IconClose } from '../icons'

/** The CSS Custom Highlight API, where the engine has it. */
interface Highlights {
  set: (name: string, h: unknown) => void
  delete: (name: string) => void
}
const highlights = (): Highlights | null => {
  const h = (globalThis as { CSS?: { highlights?: Highlights } }).CSS?.highlights
  return h && typeof (globalThis as { Highlight?: unknown }).Highlight === 'function' ? h : null
}
type HighlightCtor = new (...r: Range[]) => unknown
const HL = 'wg-find'
const HL_CUR = 'wg-find-cur'
/** The bar that drew the highlights last: only it clears them (they are one per window). */
let owner: object | null = null

/** Text nobody sees: a folded step, a closed tool body or details, the row's hover tools. */
const UNSEEN = '.folded, .ct:not(.open) .ct-body, .cmsg-tools, [aria-hidden="true"], .chat-find'

function textNodes(root: HTMLElement): Text[] {
  const out: Text[] = []
  const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode(n) {
      const el = n.parentElement
      if (!el || !n.nodeValue?.trim()) return NodeFilter.FILTER_REJECT
      if (el.closest(UNSEEN)) return NodeFilter.FILTER_REJECT
      const shut = el.closest('details:not([open])')
      if (shut && !el.closest('summary')) return NodeFilter.FILTER_REJECT
      return NodeFilter.FILTER_ACCEPT
    }
  })
  for (let n = walk.nextNode(); n; n = walk.nextNode()) out.push(n as Text)
  return out
}

/** How long the transcript must be still before the matches are looked for again. */
const RESEARCH_MS = 250

/**
 * Find in chat (Ctrl+F / ⌘F): a small bar at the chat's top right. Marks the matches in the
 * transcript with the CSS Custom Highlight API (counting and scrolling still work without it).
 */
export const FindBar = memo(function FindBar({
  scrollRef,
  signal,
  focused,
  onScrollAway,
  onClose
}: {
  scrollRef: RefObject<HTMLDivElement | null>
  /** Bumped by every Ctrl+F: the input takes focus again with its text selected. */
  signal: number
  focused: boolean
  /** Before scrolling to a match: the chat stops following its end. */
  onScrollAway: () => void
  onClose: () => void
}) {
  const input = useRef<HTMLInputElement>(null)
  const me = useRef({})
  const [query, setQuery] = useState('')
  // The matches, with the query they are for (a new query's are found an effect later).
  const [found, setFound] = useState<{ query: string; ranges: Range[] }>({ query: '', ranges: [] })
  const ranges = found.ranges
  const [cur, setCur] = useState(-1)
  // Bumped when the transcript changed under an open query.
  const [epoch, setEpoch] = useState(0)

  useLayoutEffect(() => {
    input.current?.focus()
    input.current?.select()
  }, [signal])

  // The matches, again whenever the query or the transcript changes.
  useEffect(() => {
    const root = scrollRef.current?.querySelector<HTMLElement>('.chat-col')
    if (!root || !query.trim()) {
      setFound({ query, ranges: [] })
      return
    }
    const nodes = textNodes(root)
    const hits = findInTexts(
      nodes.map((n) => n.nodeValue ?? ''),
      query
    )
    setFound({
      query,
      ranges: hits.map((h) => {
        const r = document.createRange()
        r.setStart(nodes[h.node]!, h.start)
        r.setEnd(nodes[h.node]!, h.end)
        return r
      })
    })
  }, [scrollRef, query, epoch])

  // A streamed answer or a step opened by hand: look again once it is still.
  useEffect(() => {
    const root = scrollRef.current?.querySelector('.chat-col')
    if (!root || !query.trim()) return
    let t = 0
    const seen = new MutationObserver(() => {
      window.clearTimeout(t)
      t = window.setTimeout(() => setEpoch((n) => n + 1), RESEARCH_MS)
    })
    seen.observe(root, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: ['class', 'open']
    })
    return () => {
      seen.disconnect()
      window.clearTimeout(t)
    }
  }, [scrollRef, query])

  const total = ranges.length
  const at = total ? Math.min(Math.max(cur, 0), total - 1) : -1

  // Highlights: all matches, and the current one on top. One set per window, so a bar draws
  // them only while its chat is focused.
  useEffect(() => {
    const h = highlights()
    if (!h || !focused) return
    const Ctor = (globalThis as unknown as { Highlight: HighlightCtor }).Highlight
    owner = me.current
    h.set(HL, new Ctor(...ranges.filter((_, i) => i !== at)))
    if (at >= 0) h.set(HL_CUR, new Ctor(ranges[at]!))
    else h.delete(HL_CUR)
  }, [ranges, at, focused])
  useEffect(
    () => () => {
      const h = highlights()
      if (h && owner === me.current) {
        h.delete(HL)
        h.delete(HL_CUR)
        owner = null
      }
    },
    []
  )

  // After typing or a step: the current match in view, near the middle, unless it is already.
  // Matches found again while an answer streams never move the chat.
  const aim = useRef(false)
  // Each step renders, even onto the same match (one match: Enter shows it again).
  const [nudge, setNudge] = useState(0)
  useEffect(() => {
    // Wait for this query's matches; with none, the aim is spent (a later stream doesn't jump).
    if (!aim.current || found.query !== query) return
    aim.current = false
    const r = at >= 0 ? ranges[at] : null
    const scroll = scrollRef.current
    if (!r || !scroll) return
    const box = r.getBoundingClientRect()
    const view = scroll.getBoundingClientRect()
    if (!box.height && !box.width) return
    const margin = 48
    if (box.top >= view.top + margin && box.bottom <= view.bottom - margin) return
    onScrollAway()
    scroll.scrollTop += box.top - view.top - view.height / 2 + box.height / 2
  }, [found, query, ranges, at, nudge, scrollRef, onScrollAway])

  const move = useCallback(
    (dir: 1 | -1): void => {
      aim.current = true
      setNudge((n) => n + 1)
      setCur((c) => stepFind(Math.min(c, total - 1), total, dir))
    },
    [total]
  )

  return (
    <div className="chat-find" role="search" aria-label="Find in chat">
      <input
        ref={input}
        className="chat-find-in"
        value={query}
        placeholder="Find in chat"
        aria-label="Find in chat"
        spellCheck={false}
        onChange={(e) => {
          setQuery(e.target.value)
          setCur(0)
          aim.current = true
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            e.preventDefault()
            move(e.shiftKey ? -1 : 1)
          } else if (e.key === 'Escape') {
            e.preventDefault()
            e.stopPropagation()
            onClose()
          }
        }}
      />
      <span className="chat-find-n" aria-live="polite">
        {query.trim() ? findCount(at, total) : ''}
      </span>
      <button
        className="md-copy"
        aria-label="Previous match"
        title="Previous (Shift+Enter)"
        disabled={!total}
        onClick={() => move(-1)}
      >
        <IconArrowUp small />
      </button>
      <button
        className="md-copy"
        aria-label="Next match"
        title="Next (Enter)"
        disabled={!total}
        onClick={() => move(1)}
      >
        <IconArrowDown small />
      </button>
      <button className="md-copy" aria-label="Close find" title="Close (Esc)" onClick={onClose}>
        <IconClose small />
      </button>
    </div>
  )
})

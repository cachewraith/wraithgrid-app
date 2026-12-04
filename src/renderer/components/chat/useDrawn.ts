import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
  type RefObject
} from 'react'
import type { ChatItem } from '../../lib/chat-thread'
import { FIRST_ROWS, earlier } from '../../lib/chat-rows'

/**
 * A pane out of sight this long gives up its older drawn messages. Hidden chats still cost
 * every other one: with 20 long ones opened earlier, a streaming chat drew at half the rate
 * (#178). Back on screen, its newest messages are there at once and the rest come while idle.
 */
export const AWAY_MS = 30_000

/** Leaves the frame to the window first: WebKit has no requestIdleCallback. */
function whenIdle(run: () => void): () => void {
  if (typeof window.requestIdleCallback === 'function') {
    const id = window.requestIdleCallback(run, { timeout: 400 })
    return () => window.cancelIdleCallback(id)
  }
  let timer = 0
  const raf = requestAnimationFrame(() => {
    timer = window.setTimeout(run, 8)
  })
  return () => {
    cancelAnimationFrame(raf)
    window.clearTimeout(timer)
  }
}

/**
 * The part of a conversation that is drawn (#178): its newest messages at once, the rest in
 * pieces while idle until all of it is there (find, selection and screen readers reach it all).
 * Counted by how many older items are left out, so new ones never change what is drawn.
 */
export function useDrawn(
  scrollRef: RefObject<HTMLDivElement | null>,
  items: readonly ChatItem[],
  visible: boolean,
  following: () => boolean
) {
  // The oldest drawn item, by id: the live view drops old items from its start. null = all.
  const start = (): string | null =>
    items.length > FIRST_ROWS * 2 ? items[items.length - FIRST_ROWS]!.id : null
  const [from, setFrom] = useState(start)
  // A saved view read from disk lands after the pane opened: that is its first drawing.
  const [seen, setSeen] = useState(items.length)
  if (seen === 0 && items.length > 0) {
    setSeen(items.length)
    setFrom(start())
  } else if (items.length === 0 && seen !== 0) setSeen(0)

  const first = useMemo(() => {
    if (from === null) return 0
    const at = items.findIndex((it) => it.id === from)
    return Math.max(0, at)
  }, [items, from])
  const drawn = useMemo(() => (first ? items.slice(first) : items), [items, first])

  const latest = useRef({ items, first })
  useEffect(() => {
    latest.current = { items, first }
  })

  useEffect(() => {
    if (!visible || first === 0) return
    return whenIdle(() => {
      const next = earlier(first)
      setFrom(next === 0 ? null : (latest.current.items[next]?.id ?? null))
    })
  }, [visible, first])

  // Read back up, or with a detail opened by hand, it keeps everything as it was left.
  useEffect(() => {
    if (visible) return
    const t = window.setTimeout(() => {
      const { items: all } = latest.current
      const scroll = scrollRef.current
      if (!following() || !scroll || all.length <= FIRST_ROWS * 2) return
      const rows = [...scroll.querySelectorAll('.chat-it')]
      if (rows.slice(0, -FIRST_ROWS).some((r) => r.hasAttribute('data-touched'))) return
      setFrom(all[all.length - FIRST_ROWS]!.id)
    }, AWAY_MS)
    return () => window.clearTimeout(t)
  }, [visible, following, scrollRef])

  const touched = useCallback((e: MouseEvent): void => {
    const at = (e.target as HTMLElement).closest(
      '.ct-h, .ct-res, .ct-run, summary, .cmsg-quote-more'
    )
    at?.closest('.chat-it')?.setAttribute('data-touched', '')
  }, [])

  return { first, drawn, touched }
}

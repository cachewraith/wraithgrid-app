import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type RefObject,
  type TouchEvent
} from 'react'
import type { ChatItem } from '../../lib/chat-thread'
import { END_SLACK, hasNewSince, jumpMark, showJump, type JumpMark } from '../../lib/chat-jump'

/** How long after a sideways wheel the chat's own upward scroll is taken as its noise. */
const SIDEWAYS_MS = 150
/** Input that could scroll up but hasn't by then (a key on a button) never was a scroll. */
const SETTLE_MS = 400
/** A wheel's own scroll can come this late on a busy machine. */
const LATE_MS = 1500
/** A finger must move this far down the screen before it reads as going back up the chat. */
const TOUCH_PX = 6

/** Keeps what is read in place as heights above it become known; WebKit may not do it itself. */
const ANCHORS = typeof CSS !== 'undefined' && CSS.supports('overflow-anchor', 'auto')

/** The first row that reaches into view (rows are in order: a binary search). */
function firstInView(col: HTMLElement, top: number): HTMLElement | null {
  const rows = col.children
  let lo = 0
  let hi = rows.length - 1
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    const r = rows[mid] as HTMLElement
    if (r.offsetTop + r.offsetHeight > top) hi = mid
    else lo = mid + 1
  }
  return (rows[lo] as HTMLElement | undefined) ?? null
}

/** True when an inner box (a code block, a tool's output) takes an upward scroll itself. */
export function innerScrollsUp(target: EventTarget | null, chat: HTMLElement | null): boolean {
  for (let n = target as HTMLElement | null; n && n !== chat; n = n.parentElement) {
    const y = getComputedStyle(n).overflowY
    if ((y === 'auto' || y === 'scroll') && n.scrollTop > 0) return true
  }
  return false
}

/**
 * Following the newest output, and leaving the reader alone once they go up. `away` is whether
 * the newest content is out of view (Jump to latest shows), `fresh` whether anything arrived
 * since. Layout is read in scroll and resize callbacks only, never per streamed word (#177).
 */
export function useFollow(
  scrollRef: RefObject<HTMLDivElement | null>,
  items: readonly ChatItem[],
  visible: boolean
) {
  const colRef = useRef<HTMLDivElement>(null)
  const stick = useRef(true)
  const lastTop = useRef(0)
  const mark = useRef<JumpMark | null>(null)
  const latest = useRef(items)
  const settle = useRef(0)
  const sidewaysAt = useRef(0)
  const pausedAt = useRef(0)
  const anchor = useRef<{ el: HTMLElement; top: number } | null>(null)
  const touchY = useRef(0)
  const touchX = useRef(0)
  const [away, setAway] = useState(false)
  const [fresh, setFresh] = useState(false)

  const place = useCallback((el: HTMLDivElement): void => {
    el.scrollTop = el.scrollHeight
    lastTop.current = el.scrollTop
  }, [])

  const toEnd = useCallback((): void => {
    const el = scrollRef.current
    window.clearTimeout(settle.current)
    stick.current = true
    mark.current = null
    setAway(false)
    if (el) place(el)
  }, [scrollRef, place])

  /** The reader goes up: what is there now is what they have seen. */
  const unstick = useCallback((): void => {
    if (!stick.current) return
    stick.current = false
    mark.current = jumpMark(latest.current)
    setFresh(false)
  }, [])

  const restick = useCallback((): void => {
    stick.current = true
    mark.current = null
  }, [])

  /** `sure`: a wheel up with room above always scrolls, however late; a key or a touch may not. */
  const pause = useCallback(
    (sure = false): void => {
      const el = scrollRef.current
      // Nothing above to go to: a short or empty chat, or already at its start.
      if (!el || el.scrollTop <= 0 || !stick.current) return
      unstick()
      pausedAt.current = performance.now()
      const from = el.scrollTop
      window.clearTimeout(settle.current)
      if (sure) return
      settle.current = window.setTimeout(() => {
        if (!stick.current && el.clientHeight > 0 && Math.abs(el.scrollTop - from) < 0.5) toEnd()
      }, SETTLE_MS)
    },
    [scrollRef, unstick, toEnd]
  )

  useLayoutEffect(() => {
    latest.current = items
    if (mark.current && !stick.current) setFresh(hasNewSince(items, mark.current))
  }, [items])

  // Shown, a view loaded or a new item: at the newest before the first paint. Text growing in
  // the last item is the ResizeObserver's below, once a frame after layout, where reading the
  // height is free: doing it here on every update forced a full layout per streamed word, a
  // third of the main thread with two panes streaming (#178).
  const count = items.length
  useLayoutEffect(() => {
    const el = scrollRef.current
    if (!el || !visible) return
    if (stick.current) place(el)
  }, [scrollRef, count, visible, place])

  // Back on screen: where it was left, whatever the browser kept of it.
  useLayoutEffect(() => {
    const el = scrollRef.current
    if (el && visible && !stick.current && Math.abs(el.scrollTop - lastTop.current) > 1)
      el.scrollTop = lastTop.current
  }, [scrollRef, visible])

  // Paced text, images and tool details can resize between thread updates. Follow
  // immediately: a catch-up animation makes the chat keep moving after output arrives.
  useEffect(() => {
    const el = scrollRef.current
    const col = colRef.current
    if (!el || !col) return
    const ro = new ResizeObserver(() => {
      // A hidden pane has no size; what it shows is decided when it is back.
      if (el.clientHeight === 0) return
      if (stick.current) place(el)
      else {
        const a = anchor.current
        if (a?.el.isConnected && Math.abs(a.el.offsetTop - a.top) > 0.5) {
          el.scrollTop += a.el.offsetTop - a.top
          a.top = a.el.offsetTop
          lastTop.current = el.scrollTop
        }
        // The end came into view by itself (a smaller message box): following again.
        const away = showJump(false, el)
        if (!away && performance.now() - pausedAt.current > LATE_MS) restick()
        setAway(away)
      }
    })
    ro.observe(col)
    // The viewport shrinks too (composer grows, approval bar, pane resize).
    ro.observe(el)
    return () => {
      ro.disconnect()
      window.clearTimeout(settle.current)
    }
  }, [scrollRef, place, restick])

  const onScroll = useCallback((): void => {
    const el = scrollRef.current
    if (!el || el.clientHeight === 0) return
    // Content growing can increase the bottom gap before its resize callback runs.
    // Only upward movement pauses follow; a gap by itself is not user input.
    const maxTop = el.scrollHeight - el.clientHeight
    const sideways = performance.now() - sidewaysAt.current < SIDEWAYS_MS
    const top = el.scrollTop
    const from = lastTop.current
    const up = top < Math.min(from, maxTop) - 0.5
    // The browser pulled it back because the content got shorter.
    const clamped = top < from && from > maxTop
    if (up && !sideways) unstick()
    // A smooth scroll starts with steps too small to tell: they add up.
    if (up || clamped || top > from) lastTop.current = top
    // Only getting to the end follows again: not standing there as a scroll up begins.
    if ((clamped || top > from) && maxTop - top < END_SLACK) restick()
    anchor.current = null
    if (!ANCHORS && !stick.current && colRef.current) {
      const row = firstInView(colRef.current, top)
      if (row) anchor.current = { el: row, top: row.offsetTop }
    }
    setAway(showJump(stick.current, el))
  }, [scrollRef, unstick, restick])

  const sideways = useCallback((): void => {
    sidewaysAt.current = performance.now()
  }, [])
  const touchStart = useCallback((e: TouchEvent): void => {
    touchX.current = e.touches[0]?.clientX ?? 0
    touchY.current = e.touches[0]?.clientY ?? 0
  }, [])
  // A tap is not a scroll; a finger moving down the screen is one, before the browser scrolls.
  const touchMove = useCallback(
    (e: TouchEvent): void => {
      const t = e.touches[0]
      if (!t || !stick.current) return
      const dy = t.clientY - touchY.current
      if (
        dy > TOUCH_PX &&
        dy > Math.abs(t.clientX - touchX.current) &&
        !innerScrollsUp(e.target, scrollRef.current)
      )
        pause()
    },
    [pause, scrollRef]
  )
  /** The scrollbar is held: nothing moves under it; let go at the end, it follows again. */
  const holdScrollbar = useCallback((): void => {
    const el = scrollRef.current
    if (!el || el.scrollTop <= 0 || !stick.current) return
    const from = el.scrollTop
    unstick()
    window.clearTimeout(settle.current)
    const release = (): void => {
      window.removeEventListener('pointerup', release)
      window.removeEventListener('pointercancel', release)
      if (!stick.current && Math.abs(el.scrollTop - from) < 0.5) toEnd()
    }
    window.addEventListener('pointerup', release)
    window.addEventListener('pointercancel', release)
  }, [scrollRef, unstick, toEnd])

  /** Something is opened by hand: it stays where it is, however much it shows below. */
  const hold = useCallback((): void => {
    const el = scrollRef.current
    if (!el || !stick.current) return
    unstick()
    window.clearTimeout(settle.current)
    pausedAt.current = performance.now()
    // What fits after all follows again.
    settle.current = window.setTimeout(() => {
      if (!stick.current && el.clientHeight > 0 && !showJump(false, el)) restick()
    }, SETTLE_MS)
  }, [scrollRef, unstick, restick])

  const following = useCallback((): boolean => stick.current, [])

  return {
    colRef,
    following,
    onScroll,
    pause,
    toEnd,
    away,
    fresh,
    sideways,
    touchStart,
    touchMove,
    holdScrollbar,
    hold
  }
}

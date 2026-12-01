import { useCallback, useEffect, useRef, type PointerEvent, type RefObject } from 'react'
import { flushSync } from 'react-dom'
import { motionMs } from '../lib/motion'
import { dropIndex, edgeScroll, makeRoom, type RowBox } from '../lib/reorder'

/** The pointer moves this far before a press is a drag, like a pane's. */
const START_PX = 6
const GLIDE_MS = 190
const EASE = 'cubic-bezier(0.22, 1, 0.36, 1)'
/** Controls on a row that keep their own press. */
const OWN_PRESS = '.ws-tg, .ws-add, input, textarea'

interface Drag {
  id: string
  el: HTMLElement
  els: HTMLElement[]
  from: number
  to: number
  rows: RowBox[]
  /** Pointer to the row's top, and the content's height, both fixed at pick up. */
  grab: number
  end: number
  y: number
  frame: number
  stop: () => void
}

const boxTop = (el: HTMLElement, list: HTMLElement): number =>
  el.getBoundingClientRect().top - list.getBoundingClientRect().top + list.scrollTop

/** One CSS animation of one element (or its pseudo-element), over a move in the document. */
const animKey = (a: Animation): string | null => {
  const name = (a as CSSAnimation).animationName
  return name ? `${(a.effect as KeyframeEffect | null)?.pseudoElement ?? ''}/${name}` : null
}

/**
 * Arranging a list by hand (#179). Rows are `[data-ws]` in `listRef`, in the order of `ids`.
 * Everything that follows the pointer is written to the elements, never to React state, so a
 * drag renders nothing; attributes and `style`, as React owns `className`.
 */
export function useReorder({
  listRef,
  ids,
  stamp,
  onMove,
  onSettled
}: {
  listRef: RefObject<HTMLElement | null>
  ids: string[]
  /** Changes when a row is made, deleted or renamed: a drag in hand is dropped. */
  stamp: string
  onMove: (id: string, index: number) => void
  /** The rows are at rest again (the selection marker is placed then). */
  onSettled: () => void
}) {
  const drag = useRef<Drag | null>(null)
  const settleTimer = useRef(0)
  const latest = useRef({ ids, onMove, onSettled })
  useEffect(() => {
    latest.current = { ids, onMove, onSettled }
  })

  const rowsOf = (list: HTMLElement): HTMLElement[] => [
    ...list.querySelectorAll<HTMLElement>('[data-ws]')
  ]

  /** Once nothing moves: the marker takes over from the rows' own tint. */
  const settle = useCallback(
    (after: number): void => {
      window.clearTimeout(settleTimer.current)
      const done = (): void => {
        const list = listRef.current
        if (!list || drag.current) return
        latest.current.onSettled()
        void list.offsetHeight
        delete list.dataset.sorting
      }
      if (after) settleTimer.current = window.setTimeout(done, after + 20)
      else done()
    },
    [listRef]
  )

  /**
   * Runs `change` and glides every row from where it was drawn to where it is then. Rows React
   * moves in the document would lose focus and restart their animations; both are put back.
   */
  const glide = useCallback(
    (change: () => void, moves = false): number => {
      const list = listRef.current
      const ms = motionMs(GLIDE_MS)
      if (!list) {
        change()
        return 0
      }
      const els = rowsOf(list)
      const before = new Map(els.map((el) => [el, boxTop(el, list)]))
      const top = list.scrollTop
      const focused = document.activeElement as HTMLElement | null
      const running = new Map<Element, Map<string, CSSNumberish | null>>()
      const each = (fn: (a: Animation, target: Element, key: string) => void): void => {
        for (const el of els)
          for (const a of el.getAnimations?.({ subtree: true }) ?? []) {
            const key = animKey(a)
            const target = (a.effect as KeyframeEffect | null)?.target
            if (key && target) fn(a, target, key)
          }
      }
      if (moves)
        each((a, target, key) => {
          if (!running.has(target)) running.set(target, new Map())
          running.get(target)!.set(key, a.startTime)
        })
      change()
      for (const el of els) el.style.transform = ''
      if (moves)
        each((a, target, key) => {
          const was = running.get(target)
          if (was?.has(key)) a.startTime = was.get(key) ?? null
          else if (Number.isFinite(a.effect?.getComputedTiming().endTime as number)) a.finish()
        })
      if (list.scrollTop !== top) list.scrollTop = top
      if (focused && focused !== document.activeElement && list.contains(focused))
        focused.focus({ preventScroll: true })
      if (ms)
        for (const el of rowsOf(list)) {
          const was = before.get(el)
          if (was === undefined) continue
          const dy = was - boxTop(el, list)
          // Added to whatever glide is still on its way, which is part of both measures.
          if (Math.abs(dy) > 0.5)
            el.animate([{ transform: `translateY(${dy}px)` }, { transform: 'translateY(0)' }], {
              duration: ms,
              easing: EASE,
              composite: 'add'
            })
        }
      return ms
    },
    [listRef]
  )

  /** Moves a row from the menu or the keyboard, with the same glide. */
  const move = useCallback(
    (id: string, index: number): void => {
      const list = listRef.current
      if (drag.current) return
      if (list) list.dataset.sorting = ''
      settle(glide(() => flushSync(() => latest.current.onMove(id, index)), true))
    },
    [listRef, glide, settle]
  )

  /** Lets go: to `to`, or back where it came from. */
  const release = useCallback(
    (to: number | null): void => {
      const d = drag.current
      if (!d) return
      drag.current = null
      cancelAnimationFrame(d.frame)
      d.stop()
      delete document.documentElement.dataset.sorting
      d.el.dataset.drag = 'drop'
      const ms = glide(() => {
        if (to !== null && to !== d.from) flushSync(() => latest.current.onMove(d.id, to))
      }, true)
      const unfold = (): void => {
        if (!d.el.isConnected) return settle(0)
        settle(
          glide(() => {
            delete d.el.dataset.drag
          })
        )
      }
      if (ms) window.setTimeout(unfold, ms)
      else unfold()
    },
    [glide, settle]
  )

  // Gone with the list, or with a row that was made, deleted or renamed meanwhile.
  useEffect(() => () => release(null), [release, stamp])
  useEffect(() => () => window.clearTimeout(settleTimer.current), [])

  const start = useCallback(
    (el: HTMLElement, pressY: number, y: number, pointerId: number): void => {
      const list = listRef.current
      if (!list) return
      const els = rowsOf(list)
      const from = els.indexOf(el)
      // A row being renamed is not one: nothing is dragged then.
      if (from < 0 || els.length !== latest.current.ids.length || els.length < 2) return
      const grab = pressY - el.getBoundingClientRect().top
      window.clearTimeout(settleTimer.current)
      list.dataset.sorting = ''
      document.documentElement.dataset.sorting = ''
      // Its chats fold away; what was under them glides up.
      glide(() => {
        el.dataset.drag = 'on'
      })
      try {
        el.setPointerCapture(pointerId)
      } catch {
        // The pointer is already up: the release below ends it.
      }
      // At rest, without the glide just started.
      const base = list.scrollTop - list.getBoundingClientRect().top
      const rows = els.map((r) => {
        const top = r.offsetTop + (r.offsetParent === list ? 0 : base)
        return { top, height: r.offsetHeight }
      })
      const last = rows.at(-1)!
      const onKey = (e: KeyboardEvent): void => {
        if (e.key !== 'Escape') return
        e.preventDefault()
        e.stopPropagation()
        release(null)
      }
      const onBlur = (): void => release(null)
      window.addEventListener('keydown', onKey, true)
      window.addEventListener('blur', onBlur)
      const d: Drag = {
        id: latest.current.ids[from]!,
        el,
        els,
        from,
        to: from,
        rows,
        grab,
        end: last.top + last.height,
        y,
        frame: 0,
        stop: () => {
          window.removeEventListener('keydown', onKey, true)
          window.removeEventListener('blur', onBlur)
        }
      }
      drag.current = d
      // No tooltip over a row in the hand.
      const titled = [el, ...el.querySelectorAll<HTMLElement>('[title]')].filter((x) => x.title)
      const titles = titled.map((x) => x.title)
      titled.forEach((x) => x.removeAttribute('title'))
      const stop = d.stop
      d.stop = () => {
        stop()
        titled.forEach((x, i) => {
          if (!x.title) x.title = titles[i]!
        })
      }
      const tick = (): void => {
        const box = list.getBoundingClientRect()
        const step = edgeScroll(d.y - box.top, box.height)
        if (step) list.scrollTop += step
        const want = d.y - d.grab - box.top + list.scrollTop
        const top = Math.max(rows[0]!.top, Math.min(want, d.end - rows[from]!.height))
        el.style.transform = `translateY(${top - rows[from]!.top}px)`
        const to = dropIndex(rows, from, top)
        if (to !== d.to) {
          d.to = to
          makeRoom(rows, from, to).forEach((dy, i) => {
            if (i !== from) els[i]!.style.transform = dy ? `translateY(${dy}px)` : ''
          })
        }
        d.frame = requestAnimationFrame(tick)
      }
      tick()
    },
    [listRef, glide, release]
  )

  const onPointerDown = useCallback(
    (e: PointerEvent): void => {
      if (e.button !== 0 || e.pointerType === 'touch' || e.ctrlKey || drag.current) return
      const target = e.target as HTMLElement
      const el = target.closest<HTMLElement>('[data-ws]')
      if (!el || !target.closest('.ws-wrap, .rail-ws') || target.closest(OWN_PRESS)) return
      const { clientX, clientY, pointerId } = e
      const off = (): void => {
        window.removeEventListener('pointermove', onMoveEvent)
        window.removeEventListener('pointerup', onUp)
        window.removeEventListener('pointercancel', onCancel)
      }
      const onMoveEvent = (ev: globalThis.PointerEvent): void => {
        if (ev.pointerId !== pointerId) return
        if (drag.current) {
          // A release the window never saw.
          if (ev.buttons === 0) {
            off()
            release(null)
          } else drag.current.y = ev.clientY
          return
        }
        if (Math.hypot(ev.clientX - clientX, ev.clientY - clientY) < START_PX) return
        start(el, clientY, ev.clientY, pointerId)
        if (!drag.current) off()
      }
      const onUp = (ev: globalThis.PointerEvent): void => {
        if (ev.pointerId !== pointerId) return
        off()
        // The click that follows a drag opens nothing, also after Esc.
        const d = drag.current
        if (!d && !el.dataset.drag) return
        const stopClick = (c: Event): void => {
          c.preventDefault()
          c.stopPropagation()
        }
        window.addEventListener('click', stopClick, { capture: true, once: true })
        window.setTimeout(() => window.removeEventListener('click', stopClick, true), 0)
        if (!d) return
        const side = listRef.current?.closest('.side')?.getBoundingClientRect()
        const inside =
          !!side &&
          ev.clientX >= side.left &&
          ev.clientX <= side.right &&
          ev.clientY >= side.top &&
          ev.clientY <= side.bottom
        release(inside ? d.to : null)
      }
      const onCancel = (): void => {
        off()
        release(null)
      }
      window.addEventListener('pointermove', onMoveEvent)
      window.addEventListener('pointerup', onUp)
      window.addEventListener('pointercancel', onCancel)
    },
    [listRef, release, start]
  )

  return { onPointerDown, move }
}

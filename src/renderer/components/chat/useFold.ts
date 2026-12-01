import { useLayoutEffect, useRef, type RefObject } from 'react'
import { motionMs } from '../../lib/motion'

/** As `--ui-time`. */
const FOLD_MS = 190

/**
 * The inside of a row that folds away (#181). Once it has closed it is hidden until found: out of
 * the tab order and from screen readers, at no layout cost, and still reached by find
 * (`beforematch` then opens its run). Set on the element: React knows `hidden` as a switch only.
 */
export function useFold(folded: boolean): RefObject<HTMLDivElement | null> {
  const ref = useRef<HTMLDivElement>(null)
  const was = useRef<boolean | null>(null)
  useLayoutEffect(() => {
    const el = ref.current
    const before = was.current
    was.current = folded
    if (!el) return
    if (!folded) {
      el.removeAttribute('hidden')
      return
    }
    const ms = before === false ? motionMs(FOLD_MS) : 0
    if (!ms) {
      el.setAttribute('hidden', 'until-found')
      return
    }
    const t = window.setTimeout(() => el.setAttribute('hidden', 'until-found'), ms + 20)
    return () => window.clearTimeout(t)
  }, [folded])
  return ref
}

// The thumb of a segmented control, sliding to the chosen button (#175). Placed by style, never
// state, so it doesn't re-render the control; the control draws it as ::before (refresh.css).
import { useLayoutEffect, type RefObject } from 'react'

export function useSegThumb(ref: RefObject<HTMLElement | null>, value: unknown): void {
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const place = (): void => {
      const on = el.querySelector<HTMLElement>('.seg-btn.on')
      el.style.setProperty('--thumb-x', `${on?.offsetLeft ?? 0}px`)
      el.style.setProperty('--thumb-w', `${on?.offsetWidth ?? 0}px`)
    }
    place()
    const ro = new ResizeObserver(place)
    ro.observe(el)
    return () => ro.disconnect()
  }, [ref, value])
}

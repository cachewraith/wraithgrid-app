// One answer from main per key, for the Changes panel's read-only views: asked again whenever
// the key changes, and never shown for a newer key (a slow answer for another pane or source
// can't land in this one, #140).
import { useEffect, useRef, useState } from 'react'

/** The answer for `key` with when it came (ms), or null while it is on its way. */
export function useAnswer<T>(key: string, ask: () => Promise<T>): { r: T; now: number } | null {
  const [got, setGot] = useState<{ key: string; r: T; now: number } | null>(null)
  const askRef = useRef(ask)
  useEffect(() => {
    askRef.current = ask
  })
  useEffect(() => {
    let live = true
    void askRef.current().then((r) => {
      if (live) setGot({ key, r, now: Date.now() })
    })
    return () => {
      live = false
    }
  }, [key])
  return got?.key === key ? got : null
}

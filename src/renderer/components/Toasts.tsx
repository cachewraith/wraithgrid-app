// In-app notes (Settings → In-app notes): a chat finished, waits for an approval or nears its
// limit while another one is in view. A plain row in the window's corner; it goes after a few
// seconds (never while the pointer or the keyboard is on it), a click shows that chat.
import { useEffect, useState } from 'react'
import { useActions, useApp } from '../app/services'
import type { Toast } from '../app/store'

const TOAST_MS = 5000

function Note({ toast }: { toast: Toast }) {
  // The action alone: `useActions()` is a new object after every store update.
  const { closeToast } = useActions()
  const [hold, setHold] = useState(false)
  useEffect(() => {
    if (hold) return
    const t = setTimeout(() => closeToast(toast.id, false), TOAST_MS)
    return () => clearTimeout(t)
  }, [closeToast, toast.id, hold])
  return (
    <button
      className="toast"
      title="Show this chat"
      onPointerEnter={() => setHold(true)}
      onPointerLeave={() => setHold(false)}
      onFocus={() => setHold(true)}
      onBlur={() => setHold(false)}
      onClick={() => closeToast(toast.id, true)}
    >
      <span className="toast-t">{toast.title}</span>
      <span className="toast-d">{toast.body}</span>
    </button>
  )
}

export function Toasts() {
  const toasts = useApp((s) => s.toasts)
  if (!toasts.length) return null
  return (
    <div className="toasts" role="status" aria-label="Notes">
      {toasts.map((t) => (
        <Note key={t.id} toast={t} />
      ))}
    </div>
  )
}

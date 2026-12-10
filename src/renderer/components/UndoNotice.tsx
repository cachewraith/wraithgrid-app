// What was just removed, in one line with Undo: shown only when the app can truly put it back
// (or, `plain`, a line that only says what the app did by itself).
// It goes after a few seconds, but never while the pointer or the keyboard is on it.
import { useEffect, useState } from 'react'
import { useActions, useApp } from '../app/services'

const UNDO_MS = 6000

function Notice({
  id,
  text,
  ms = UNDO_MS,
  plain = false
}: {
  id: string
  text: string
  ms?: number
  /** Only says what happened: nothing to put back. */
  plain?: boolean
}) {
  const actions = useActions()
  const [hover, setHover] = useState(false)
  const [focus, setFocus] = useState(false)
  useEffect(() => {
    if (hover || focus) return
    const t = setTimeout(() => actions.closeUndo(id, false), ms)
    return () => clearTimeout(t)
  }, [actions, id, ms, hover, focus])
  return (
    <div
      className="undo"
      role="status"
      onPointerEnter={() => setHover(true)}
      onPointerLeave={() => setHover(false)}
      onFocus={() => setFocus(true)}
      onBlur={() => setFocus(false)}
    >
      <span className="undo-t" title={text}>
        {text}
      </span>
      {plain ? null : (
        <button className="btn gh sm" onClick={() => actions.closeUndo(id, true)}>
          Undo
        </button>
      )}
    </div>
  )
}

export function UndoNotice() {
  const undo = useApp((s) => s.undo)
  return undo ? (
    <Notice key={undo.id} id={undo.id} text={undo.text} ms={undo.ms} plain={undo.plain} />
  ) : null
}

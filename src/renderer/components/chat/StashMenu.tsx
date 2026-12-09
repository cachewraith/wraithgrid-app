// The prompt stash's list (Ctrl+S / ⌘S in an empty message box): click one to put it back in
// the box (it leaves the stash), × deletes it. Portaled to <body> above the box, like a menu.
import { useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { SHORTCUT_HINT } from '../../app/shortcuts'
import { ago } from '../../lib/time'
import { stashLabel, type Stashed } from '../../lib/stash'
import { IconClose } from '../icons'

const EDGE = 4

export function StashMenu({
  at,
  width,
  items,
  onPick,
  onDrop,
  onClose
}: {
  /** Where the list's bottom-left corner goes (above the box). */
  at: { x: number; y: number }
  width: number
  items: Stashed[]
  onPick: (s: Stashed) => void
  onDrop: (s: Stashed) => void
  onClose: () => void
}) {
  const ref = useRef<HTMLDivElement>(null)
  const [top, setTop] = useState<number | null>(null)
  const [now] = useState(() => Date.now())

  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    setTop(Math.max(EDGE, at.y - el.getBoundingClientRect().height))
  }, [at, items.length])
  useLayoutEffect(() => {
    ref.current?.querySelector<HTMLButtonElement>('button')?.focus()
  }, [])

  const move = (step: 1 | -1): void => {
    const rows = [...(ref.current?.querySelectorAll<HTMLButtonElement>('.stash-t') ?? [])]
    if (!rows.length) return
    const i = rows.indexOf(document.activeElement as HTMLButtonElement)
    rows[(i + step + rows.length) % rows.length]!.focus()
  }

  return createPortal(
    <>
      <div className="cm-scrim" onClick={onClose} />
      <div
        ref={ref}
        className="cm stash-pop"
        role="dialog"
        aria-label="Stashed prompts"
        style={{
          left: Math.max(EDGE, Math.min(at.x, window.innerWidth - width - EDGE)),
          top: top ?? at.y,
          width,
          visibility: top === null ? 'hidden' : undefined
        }}
        onKeyDown={(e) => {
          e.stopPropagation()
          if (e.key === 'Escape' || e.key === 'Tab') {
            e.preventDefault()
            onClose()
          } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault()
            move(e.key === 'ArrowDown' ? 1 : -1)
          }
        }}
      >
        <div className="cm-hd stash-hd">
          <span>Stashed prompts</span>
          <kbd className="cm-kbd">{SHORTCUT_HINT.stash}</kbd>
        </div>
        {items.length ? (
          <ul className="stash-list">
            {items.map((s) => (
              <li key={s.id} className="stash-row">
                <button
                  className="cm-it stash-t"
                  title={s.text.length > 400 ? `${s.text.slice(0, 400)}…` : s.text}
                  onClick={() => onPick(s)}
                >
                  <span className="stash-lb">{stashLabel(s.text)}</span>
                  <span className="cm-note">{ago(s.at, now)}</span>
                </button>
                <button
                  className="stash-x"
                  aria-label={`Delete stashed prompt: ${stashLabel(s.text, 40)}`}
                  title="Delete"
                  onClick={() => onDrop(s)}
                >
                  <IconClose small />
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="stash-empty">
            Nothing stashed. {SHORTCUT_HINT.stash} in the message box sets its text aside.
          </p>
        )}
      </div>
    </>,
    document.body
  )
}

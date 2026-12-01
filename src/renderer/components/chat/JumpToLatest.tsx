import { useEffect, useRef } from 'react'
import { IconArrowDown } from '../icons'

/** The message box of the pane `from` is in, if that pane is the one in use. */
function boxOf(from: HTMLElement): HTMLTextAreaElement | null {
  const pane = from.closest('.pane')
  if (pane && !pane.classList.contains('focused')) return null
  return from.closest('.chat')?.querySelector<HTMLTextAreaElement>('.cc-box textarea') ?? null
}

/**
 * Back to the newest message (#177), centered just over whatever is under the conversation: it
 * sits in a row of no height between the two. Kept mounted so it fades out too.
 */
export function JumpToLatest({
  show,
  fresh,
  onJump
}: {
  show: boolean
  fresh: boolean
  onJump: () => void
}) {
  const ref = useRef<HTMLButtonElement>(null)
  const leave = (): void => {
    const el = ref.current
    if (!el) return
    const box = boxOf(el)
    if (box && !box.disabled) box.focus({ preventScroll: true })
    else el.blur()
  }
  // Scrolled to the end by hand: the focus doesn't stay on a button that is gone.
  useEffect(() => {
    if (!show && document.activeElement === ref.current) leave()
  }, [show])
  const label = fresh ? 'New messages' : 'Jump to latest'
  return (
    <div className="chat-jump-at">
      <button
        ref={ref}
        className={`chat-jump${show ? ' on' : ''}`}
        aria-label={label}
        aria-hidden={show ? undefined : true}
        tabIndex={show ? undefined : -1}
        onClick={() => {
          onJump()
          leave()
        }}
      >
        <IconArrowDown small />
        <span>{label}</span>
      </button>
      <span className="sr-only" role="status">
        {show && fresh ? 'New messages' : ''}
      </span>
    </div>
  )
}

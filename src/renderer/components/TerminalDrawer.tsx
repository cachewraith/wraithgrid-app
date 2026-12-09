// A chat's terminal drawer: a shell in the chat's folder (its worktree, on its
// machine) docked under the chat. 280px at first, at least 180px, at most 75% of the pane; the
// 6px strip at its top resizes it (double-click: back to 280). Hiding keeps the shell and this
// xterm alive (it stays mounted, like a hidden terminal pane); the trash icon ends the shell.
import { memo, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import {
  DRAWER_HEIGHT_DEFAULT,
  DRAWER_HEIGHT_MIN,
  DRAWER_MAX_SHARE,
  drawerPaneId
} from '@shared/types'
import { useServices } from '../app/services'
import { SHORTCUT_HINT } from '../app/shortcuts'
import { drawerHeight } from '../lib/drawer'
import { setPanelDragging } from '../lib/panel-drag'
import { IconClose, IconTrash } from './icons'
import { Terminal } from './Terminal'

interface Props {
  /** The chat pane it belongs to. */
  paneId: string
  open: boolean
  /** The saved height. */
  height: number
  paneHeight: number
  visible: boolean
  /** The chat pane has the focus. */
  focused: boolean
  fontFamily: string
  fontSize: number
}

const KEY_STEP = 20

function DrawerBody({ paneId, open, height, paneHeight, visible, focused, ...font }: Props) {
  const { store } = useServices()
  const ref = useRef<HTMLDivElement>(null)
  const drawn = drawerHeight(height, paneHeight)
  // Where the focus last was: the terminal takes it when the drawer opens and gives it back to
  // the message box when it hides; a click back into the chat is never taken over later.
  const [inside, setInside] = useState(open)
  const [dragging, setDragging] = useState(false)
  const abort = useRef<(() => void) | null>(null)
  useEffect(() => () => abort.current?.(), [])

  useEffect(() => {
    const onFocus = (e: FocusEvent): void =>
      setInside(!!ref.current?.contains(e.target as Node | null))
    document.addEventListener('focusin', onFocus)
    return () => document.removeEventListener('focusin', onFocus)
  }, [])
  const [shownOpen, setShownOpen] = useState(open)
  if (open !== shownOpen) {
    setShownOpen(open)
    if (open) setInside(true)
  }
  const insideRef = useRef(inside)
  useEffect(() => {
    insideRef.current = inside
  })
  const wasOpen = useRef(open)
  useEffect(() => {
    if (open === wasOpen.current) return
    wasOpen.current = open
    // Hidden while typing in it: back to the message box (the hidden xterm lost the focus).
    if (!open && insideRef.current)
      ref.current
        ?.closest('.pane')
        ?.querySelector<HTMLTextAreaElement>('.chat-host textarea')
        ?.focus()
  }, [open])

  const commit = (h: number): void => store.getState().setDrawerHeight(paneId, h)
  const clamp = (h: number): number => drawerHeight(Math.round(h), paneHeight)

  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>): void => {
    const el = ref.current
    if (e.button !== 0 || !el) return
    e.preventDefault()
    // On window, not the strip: Chromium can drop the pointer capture mid-drag (EdgeResizer).
    e.currentTarget.setPointerCapture(e.pointerId)
    const startY = e.clientY
    const startH = el.getBoundingClientRect().height
    let h = clamp(startH)
    setDragging(true)
    // The shell gets its new size once, on release (#126).
    setPanelDragging(true)
    const move = (ev: PointerEvent): void => {
      h = clamp(startH - (ev.clientY - startY))
      el.style.height = `${h}px`
    }
    const stop = (): void => {
      abort.current = null
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', end)
      setPanelDragging(false)
    }
    const end = (): void => {
      stop()
      setDragging(false)
      commit(h)
    }
    const up = (ev: PointerEvent): void => {
      move(ev)
      end()
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', end)
    abort.current = stop
  }

  const max = Math.round(Math.max(paneHeight * DRAWER_MAX_SHARE, DRAWER_HEIGHT_MIN))
  return (
    <div ref={ref} className="pdrawer" style={{ height: drawn }} hidden={!open}>
      <div
        className={`pdrawer-grip${dragging ? ' on' : ''}`}
        role="separator"
        aria-orientation="horizontal"
        aria-label="Resize the terminal"
        aria-valuemin={DRAWER_HEIGHT_MIN}
        aria-valuemax={max}
        aria-valuenow={drawn}
        tabIndex={0}
        title="Drag to resize, double-click to reset"
        onPointerDown={onPointerDown}
        onDoubleClick={() => commit(DRAWER_HEIGHT_DEFAULT)}
        onKeyDown={(e) => {
          if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
          e.preventDefault()
          commit(clamp(drawn + (e.key === 'ArrowUp' ? KEY_STEP : -KEY_STEP)))
        }}
      />
      <div className="pdrawer-bar">
        <span className="pdrawer-t">Terminal</span>
        <button
          className="icon-btn sm"
          aria-label="Kill the terminal"
          title="Kill the terminal (ends its shell)"
          onClick={() => store.getState().killDrawer(paneId)}
        >
          <IconTrash small />
        </button>
        <button
          className="icon-btn sm"
          aria-label="Hide the terminal"
          title={`Hide the terminal (${SHORTCUT_HINT.drawer}); its shell keeps running`}
          onClick={() => store.getState().toggleDrawer(paneId, false)}
        >
          <IconClose small />
        </button>
      </div>
      <div className="term-host pdrawer-term">
        <Terminal
          paneId={drawerPaneId(paneId)}
          drawerOf={paneId}
          visible={visible && open}
          focused={focused && inside}
          fontFamily={font.fontFamily}
          fontSize={font.fontSize}
        />
      </div>
    </div>
  )
}

/** Memoized with plain-value props: its pane re-renders on every frame its box moves (#126). */
export const TerminalDrawer = memo(DrawerBody)

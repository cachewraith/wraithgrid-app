// Preview annotations (#171): Annotate in the preview's toolbar. While it is on, the page's
// picker (lib/annotate-page.ts) reports what is under the pointer and what was clicked; this
// draws the highlight, the numbered markers and the comment boxes over the page, and keeps
// the notes until they go to the chat. Electron (<webview>) and Tauri (<iframe>) differ only
// in how a command reaches the page and how its messages come back (PreviewView.tsx).
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import {
  ANNOTATE_MAX,
  type AnnotateRect,
  type Annotation,
  type PickerCommand,
  type PickerMessage
} from '@shared/annotate'
import { IconTrash } from './icons'

type Frame = Extract<PickerMessage, { type: 'frame' }>
export type AnnotateStatus = 'off' | 'starting' | 'ready' | 'failed'

/** How long the page gets to answer `start` before Annotate says it can't reach it. */
const START_WAIT_MS = 3000

export interface AnnotateState {
  status: AnnotateStatus
  notes: Annotation[]
  frame: Frame | null
  /** The note whose comment box is open. */
  open: string | null
  /** The overlay is hidden for a screenshot of the window (Tauri). */
  hidden: boolean
  /** The pointer is over the app, not the page: no highlight. */
  away: boolean
}

export function useAnnotate(send: (cmd: PickerCommand) => void) {
  const [s, setS] = useState<AnnotateState>({
    status: 'off',
    notes: [],
    frame: null,
    open: null,
    hidden: false,
    away: false
  })
  const cur = useRef(s)
  const sendRef = useRef(send)
  useLayoutEffect(() => {
    cur.current = s
    sendRef.current = send
  })
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  useEffect(() => () => void (timer.current && clearTimeout(timer.current)), [])

  const track = (notes: Annotation[]) =>
    sendRef.current({
      type: 'track',
      items: notes.map((n) => ({ key: n.key, selector: n.el.selector }))
    })
  // (Re)start the picker in the page: on toggling on, and on every new document.
  const begin = useCallback(() => {
    sendRef.current({ type: 'start' })
    track(cur.current.notes)
    if (timer.current) clearTimeout(timer.current)
    timer.current = setTimeout(() => {
      setS((x) => (x.status === 'starting' ? { ...x, status: 'failed' } : x))
    }, START_WAIT_MS)
  }, [])

  const setOn = useCallback(
    (on: boolean) => {
      const was = cur.current.status !== 'off'
      if (on === was) return
      if (on) {
        setS((x) => ({ ...x, status: 'starting', frame: null }))
        begin()
      } else {
        sendRef.current({ type: 'stop' })
        if (timer.current) clearTimeout(timer.current)
        setS((x) => ({ ...x, status: 'off', open: null, frame: null }))
      }
    },
    [begin]
  )

  const onMessage = useCallback(
    (m: PickerMessage) => {
      const x = cur.current
      if (x.status === 'off') return
      if (m.type === 'hello') {
        // A new document: its picker starts afresh and finds the notes by selector.
        setS((y) => ({ ...y, status: 'starting', frame: null }))
        begin()
      } else if (m.type === 'started') setS((y) => ({ ...y, status: 'ready' }))
      // Only the pointer moving over the page ends `away`: a late frame (a box moved, a note was
      // added) must not bring back the highlight of an element the pointer has left.
      else if (m.type === 'frame') setS((y) => ({ ...y, frame: m, away: m.moved ? false : y.away }))
      else if (m.type === 'escape') {
        if (x.open) setS((y) => ({ ...y, open: null }))
        else setOn(false)
      } else if (m.type === 'pick') {
        if (x.notes.length >= ANNOTATE_MAX) return
        const notes = [...x.notes, { key: m.key, comment: '', el: m.el }]
        setS((y) => ({
          ...y,
          notes,
          open: m.key,
          // Shown at once, before the page's next frame says where it is.
          frame: y.frame
            ? { ...y.frame, rects: { ...y.frame.rects, [m.key]: m.el.rect } }
            : { type: 'frame', viewport: m.viewport, hover: null, rects: { [m.key]: m.el.rect } }
        }))
      }
    },
    [begin, setOn]
  )

  // The app only gets pointer moves when the pointer isn't over the page.
  const on = s.status !== 'off'
  useEffect(() => {
    if (!on) return
    const moved = () => {
      if (!cur.current.away) setS((y) => ({ ...y, away: true }))
    }
    window.addEventListener('pointermove', moved)
    return () => window.removeEventListener('pointermove', moved)
  }, [on])

  const setNotes = (notes: Annotation[], open: string | null = cur.current.open) => {
    setS((y) => ({ ...y, notes, open }))
    track(notes)
  }
  return {
    ...s,
    on,
    setOn,
    onMessage,
    /** Electron: the <webview> loaded a new document (Tauri's loader says `hello` itself). */
    pageLoaded: useCallback(() => {
      if (cur.current.status === 'off') return
      setS((y) => ({ ...y, status: 'starting', frame: null }))
      begin()
    }, [begin]),
    setOpen: (open: string | null) => setS((y) => ({ ...y, open })),
    setComment: (key: string, comment: string) =>
      setS((y) => ({
        ...y,
        notes: y.notes.map((n) => (n.key === key ? { ...n, comment } : n))
      })),
    remove: (key: string) =>
      setNotes(
        cur.current.notes.filter((n) => n.key !== key),
        null
      ),
    clear: () => setNotes([], null),
    setHidden: (hidden: boolean) => setS((y) => ({ ...y, hidden })),
    /** The markers to draw: number and the element's box now. */
    marks: () =>
      cur.current.notes.map((n, i) => ({
        n: i + 1,
        rect: cur.current.frame?.rects[n.key] ?? null
      })),
    /** Sent: the notes are done and Annotate goes off. */
    finish: () => {
      setNotes([], null)
      setOn(false)
    }
  }
}

export type Annotate = ReturnType<typeof useAnnotate>

/** The size of an element, followed. */
function useSize(ref: RefObject<HTMLElement | null>) {
  const [size, setSize] = useState({ width: 0, height: 0 })
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const read = () => setSize({ width: el.clientWidth, height: el.clientHeight })
    read()
    const ro = new ResizeObserver(read)
    ro.observe(el)
    return () => ro.disconnect()
  }, [ref])
  return size
}

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), Math.max(lo, hi))
const CARD_W = 280
const CARD_H = 168

/** What is drawn over the page while Annotate is on. */
export function AnnotateOverlay({ a }: { a: Annotate }) {
  const ref = useRef<HTMLDivElement>(null)
  const size = useSize(ref)
  const vp = a.frame?.viewport
  const s = vp && size.width ? size.width / vp.width : 1
  const box = (r: AnnotateRect) => ({
    left: r.x * s,
    top: r.y * s,
    width: r.width * s,
    height: r.height * s
  })
  const show = a.on && !a.hidden
  const hover = show && !a.away ? a.frame?.hover : null
  const openIdx = a.notes.findIndex((n) => n.key === a.open)
  const openNote = openIdx >= 0 ? a.notes[openIdx] : undefined
  return (
    <div ref={ref} className="pv-ann" aria-hidden={show ? undefined : true}>
      {hover ? (
        <>
          <div className="pv-ann-hover" style={box(hover.rect)} />
          <span
            className="pv-ann-tag mono"
            style={{
              left: clamp(hover.rect.x * s, 0, size.width - 220),
              top:
                hover.rect.y * s > 24
                  ? hover.rect.y * s - 22
                  : hover.rect.y * s + hover.rect.height * s + 4
            }}
          >
            {hover.label}
          </span>
        </>
      ) : null}
      {show
        ? a.notes.map((n, i) => {
            const r = a.frame?.rects[n.key]
            if (!r) return null
            const b = box(r)
            return (
              <div key={n.key}>
                <div className={`pv-ann-box${a.open === n.key ? ' on' : ''}`} style={b} />
                <button
                  type="button"
                  className="pv-ann-pin"
                  style={{
                    left: clamp(b.left, 12, size.width - 12),
                    top: clamp(b.top, 12, size.height - 12)
                  }}
                  aria-label={`Note ${i + 1}${n.comment ? `: ${n.comment}` : ''}`}
                  title={n.comment || 'No comment yet'}
                  onClick={() => a.setOpen(a.open === n.key ? null : n.key)}
                >
                  {i + 1}
                </button>
              </div>
            )
          })
        : null}
      {show && openNote ? (
        <NoteCard
          key={openNote.key}
          n={openIdx + 1}
          note={openNote}
          at={(() => {
            const r = a.frame?.rects[openNote.key]
            if (!r) return { left: 12, top: 12 }
            const b = box(r)
            const below = b.top + b.height + 10
            const top =
              below + CARD_H < size.height
                ? below
                : b.top - CARD_H - 10 > 0
                  ? b.top - CARD_H - 10
                  : clamp(b.top + 16, 8, size.height - CARD_H - 8)
            return { left: clamp(b.left, 8, size.width - CARD_W - 8), top }
          })()}
          onChange={(c) => a.setComment(openNote.key, c)}
          onClose={() => a.setOpen(null)}
          onRemove={() => a.remove(openNote.key)}
        />
      ) : null}
    </div>
  )
}

function NoteCard(p: {
  n: number
  note: Annotation
  at: { left: number; top: number }
  onChange: (comment: string) => void
  onClose: () => void
  onRemove: () => void
}) {
  const el = p.note.el
  const what =
    el.tag + (el.id ? `#${el.id}` : el.classes.length ? `.${el.classes.slice(0, 2).join('.')}` : '')
  return (
    <div
      className="pv-ann-card"
      role="group"
      aria-label={`Note ${p.n}`}
      style={{ left: p.at.left, top: p.at.top, width: CARD_W }}
    >
      <div className="pv-ann-card-h">
        <span className="pv-ann-num">{p.n}</span>
        <span className="mono pv-ann-what" title={el.selector}>
          {what}
          {el.text ? <span className="pv-ann-txt"> “{el.text.slice(0, 40)}”</span> : null}
        </span>
      </div>
      <textarea
        className="inpt"
        autoFocus
        rows={3}
        aria-label={`Comment for note ${p.n}`}
        placeholder="What should change here?"
        value={p.note.comment}
        onChange={(e) => p.onChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') {
            e.preventDefault()
            e.stopPropagation()
            p.onClose()
          } else if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault()
            p.onClose()
          }
        }}
      />
      <div className="pv-ann-card-a">
        <button type="button" className="btn gh" onClick={p.onRemove}>
          <IconTrash small /> Remove
        </button>
        <span className="pv-sp" />
        <button type="button" className="btn" onClick={p.onClose}>
          Done
        </button>
      </div>
    </div>
  )
}

/** The bar under the toolbar while Annotate is on. */
export function AnnotateBar(p: {
  a: Annotate
  sending: boolean
  error: string | null
  onSend: () => void
}) {
  const { a } = p
  if (!a.on) return null
  const n = a.notes.length
  const say =
    a.status === 'failed'
      ? 'Annotate can’t reach this page (it may block injected scripts).'
      : a.status === 'starting'
        ? 'Starting Annotate…'
        : n
          ? `${n} note${n === 1 ? '' : 's'}. Click another element to add one; Esc stops.`
          : 'Click an element to annotate it; Esc stops. Links and buttons don’t react meanwhile.'
  return (
    <div className="pv-bar pv-ann-bar" role="status">
      <span className={a.status === 'failed' ? 'pv-code' : undefined}>{p.error ?? say}</span>
      <span className="pv-sp" />
      {n ? (
        <button type="button" className="btn gh" onClick={a.clear}>
          Clear
        </button>
      ) : null}
      <button type="button" className="btn pri" disabled={!n || p.sending} onClick={p.onSend}>
        {p.sending ? 'Sending…' : 'Send to chat'}
      </button>
    </div>
  )
}

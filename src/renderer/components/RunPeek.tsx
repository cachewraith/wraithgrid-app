// The Running page's viewer: what one row runs, shown on the page itself (nothing navigates).
// A chat's thread as it streams, a pty's screen as the host keeps it, a dev server's address
// and log. Viewing never starts a CLI, resumes a session or attaches to a pty.
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode
} from 'react'
import { expandHome } from '@shared/paths'
import { useApp, useServices } from '../app/services'
import { drawnTheme, findPane } from '../app/store'
import { stripAnsi } from '../lib/ansi'
import { stepState, stepTextOf } from '../lib/chat-steps'
import { pendingApproval, type ChatItem } from '../lib/chat-thread'
import { openLabel, peekKind, sinceLabel, unshownText, type RunRow } from '../lib/running'
import { terminalFontStack, terminalTheme } from '../lib/term-theme'
import { hhmm } from '../lib/time'
import { fmtDayMonth } from '../lib/usage-format'
import { Markdown } from './chat/Markdown'
import { KIND_ICON, stepVerb } from './chat/ToolCard'
import { IconClose, IconWarn } from './icons'

/** A chat's last items the viewer draws: enough to see what it does, cheap to redraw. */
export const PEEK_ITEMS = 30
/** How often a pty's screen is read again while it is shown. */
const SCREEN_MS = 1000
/** A dev server's last log lines shown. */
const LOG_LINES = 200

const TONE: Partial<Record<RunRow['state'], string>> = {
  approval: 'warn',
  login: 'warn',
  working: 'working',
  command: 'working',
  running: 'working',
  starting: 'working'
}
export const toneOf = (r: RunRow): string => TONE[r.state] ?? ''

/** Keeps a scroll box at its end while it was there: new output follows, reading up stays. */
function useFollowEnd(dep: unknown): React.RefObject<HTMLDivElement | null> {
  const ref = useRef<HTMLDivElement>(null)
  const atEnd = useRef(true)
  useEffect(() => {
    const el = ref.current
    if (!el) return
    const onScroll = (): void => {
      atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24
    }
    el.addEventListener('scroll', onScroll, { passive: true })
    return () => el.removeEventListener('scroll', onScroll)
  }, [])
  useLayoutEffect(() => {
    const el = ref.current
    if (el && atEnd.current) el.scrollTop = el.scrollHeight
  }, [dep])
  return ref
}

// ---- Terminal ptys -----------------------------------------------------------------------

type Screen = { text: string; error: null } | { text: null; error: string }

/**
 * A pty's screen from the host's own copy, read again every second. The grid or drawer that
 * owns the pty keeps its live xterm: the pty bus has one sink per pty, so a second xterm would
 * take its output, and a second size would resize the pty under it. Read-only for the same
 * reason.
 */
function PeekTerminal({ row }: { row: RunRow }) {
  const { api } = useServices()
  const [screen, setScreen] = useState<Screen | null>(null)
  const font = useApp((s) => s.config.settings.fontFamily)
  const theme = useApp((s) => terminalTheme(s.config.settings.terminalPalette, drawnTheme(s)))
  const ref = useFollowEnd(screen?.text)
  const id = row.id

  useEffect(() => {
    let gone = false
    let timer: ReturnType<typeof setTimeout> | null = null
    const tick = async (): Promise<void> => {
      if (typeof document === 'undefined' || !document.hidden) {
        const r = await api.pty
          .read(id)
          .catch(() => ({ ok: false as const, error: 'Its screen could not be read.' }))
        if (gone) return
        const next: Screen = r.ok ? { text: r.text, error: null } : { text: null, error: r.error }
        setScreen((cur) => (cur && cur.text === next.text && cur.error === next.error ? cur : next))
      }
      if (!gone) timer = setTimeout(() => void tick(), SCREEN_MS)
    }
    void tick()
    return () => {
      gone = true
      if (timer) clearTimeout(timer)
    }
  }, [api, id])

  return (
    <>
      <div
        ref={ref}
        className="rp-screen"
        style={{ background: theme.background, color: theme.foreground }}
      >
        <pre
          aria-label="Its screen"
          aria-live="off"
          style={{ fontFamily: terminalFontStack(font) }}
          className={screen?.error ? 'rp-miss' : undefined}
        >
          {screen === null
            ? 'Reading its screen…'
            : screen.error !== null
              ? screen.error
              : screen.text || '(an empty screen)'}
        </pre>
      </div>
      <p className="rp-foot">
        A read-only copy of its screen, read again every second.
        {row.openId ? ' Live view and typing in its project.' : ''}
      </p>
    </>
  )
}

// ---- Chats and side chats ----------------------------------------------------------------

function PeekItem({
  it,
  live,
  last,
  cwd,
  home
}: {
  it: ChatItem
  live: boolean
  last: boolean
  cwd: string
  home: string
}): ReactNode {
  switch (it.kind) {
    case 'user':
      return (
        <div className="rp-it rp-user">
          <span className="rp-who">You</span>
          <p>
            {it.text}
            {it.images ? ` (${it.images} ${it.images === 1 ? 'image' : 'images'})` : ''}
          </p>
        </div>
      )
    case 'assistant':
      return (
        <div className="rp-it rp-agent">
          <Markdown text={it.text} streaming={live && last} />
        </div>
      )
    case 'tool': {
      const asked = it.approval?.questions?.length ?? 0
      const state = stepState(it, live)
      if (asked) {
        return (
          <div className={`rp-it rp-step${state === 'waiting' ? ' warn' : ''}`}>
            <span className="rp-step-t">
              Asks {asked} {asked === 1 ? 'question' : 'questions'}
            </span>
            {state === 'waiting' ? <span className="rp-step-st">waiting for you</span> : null}
          </div>
        )
      }
      const Icon = KIND_ICON[it.toolKind]
      const { text, full } = stepTextOf(it, cwd, home)
      return (
        <div className={`rp-it rp-step${state === 'waiting' ? ' warn' : ''}`} title={full}>
          <span className="rp-step-i" aria-hidden="true">
            <Icon small />
          </span>
          <span className="rp-step-v">{stepVerb(it.toolKind, state)}</span>
          <span className="rp-step-t">{text}</span>
          {state === 'waiting' ? <span className="rp-step-st">Needs approval</span> : null}
          {state === 'denied' || state === 'stopped' ? (
            <span className="rp-step-st">{state}</span>
          ) : null}
        </div>
      )
    }
    case 'notice':
      return <div className={`rp-it rp-note-it ${it.level}`}>{it.text}</div>
    case 'handoff':
      return <div className="rp-it rp-note-it divider">{it.divider}</div>
    case 'turn':
      return it.error ? <div className="rp-it rp-note-it error">{it.error}</div> : null
    case 'thinking':
      return null
  }
}

/** The chat's last items, read-only, from the chat bus (the saved view, then what streams). */
function PeekChat({ row }: { row: RunRow }) {
  const { chat } = useServices()
  const id = row.id
  const thread = useSyncExternalStore(
    useCallback((cb) => chat.subscribe(id, cb), [chat, id]),
    () => chat.thread(id)
  )
  const pane = useApp((s) => (row.paneId ? findPane(s.config, row.paneId)?.pane : undefined))
  const home = useApp((s) => s.info.homeDir)
  // A chat in a project not opened since launch has only what streamed since: its saved view
  // is read too (a read of the file; the CLI is not started). Side chats are never saved; a
  // closed chat's view is gone with it.
  const canLoad = row.kind === 'chat' && !!row.paneId
  useEffect(() => {
    if (canLoad) void chat.load(id)
  }, [chat, id, canLoad])

  // Thinking is not shown; a turn's end only when it failed.
  const items = thread.items.filter((it) =>
    it.kind === 'turn' ? !!it.error : it.kind !== 'thinking'
  )
  const shown = items.slice(-PEEK_ITEMS)
  const last = shown.at(-1)
  const waiting = thread.busy ? pendingApproval(thread) : null
  const ref = useFollowEnd(thread)
  const cwd = expandHome(pane?.cwd ?? '', home)
  const model = thread.model ?? pane?.model ?? null

  return (
    <>
      <div className="rp-meta">
        <span>Model: {model ?? 'the account’s default'}</span>
        {items.length > shown.length ? (
          <span>
            Last {shown.length} of {items.length}
          </span>
        ) : null}
      </div>
      <div ref={ref} className="rp-thread" aria-label="Its conversation" role="log">
        {shown.length === 0 ? (
          <p className="rp-empty">Nothing said yet.</p>
        ) : (
          shown.map((it) => (
            <PeekItem
              key={it.id}
              it={it}
              live={thread.busy}
              last={it === last}
              cwd={cwd}
              home={home}
            />
          ))
        )}
      </div>
      {waiting ? (
        <p className="rp-wait" role="status">
          <IconWarn small />
          <span>
            <b>Needs you:</b>{' '}
            {waiting.approval?.questions?.length
              ? 'it asks a question.'
              : `approve “${stepTextOf(waiting, cwd, home).text}”.`}{' '}
            {row.openId ? 'Answer it in its project.' : ''}
          </span>
        </p>
      ) : null}
      <p className="rp-foot">Read-only. Viewing doesn’t start or resume it.</p>
    </>
  )
}

// ---- Dev servers -------------------------------------------------------------------------

function PeekServer({ row }: { row: RunRow }) {
  const { api } = useServices()
  const pv = useApp((s) => s.previews[row.id] ?? null)
  const lines = pv?.log.slice(-LOG_LINES) ?? []
  const ref = useFollowEnd(`${lines.length}:${lines.at(-1) ?? ''}`)
  return (
    <>
      <div className="rp-meta">
        {pv?.url ? (
          <a
            href={pv.url}
            onClick={(e) => {
              e.preventDefault()
              void api.shell.openExternal(pv.url)
            }}
          >
            {pv.url}
          </a>
        ) : (
          <span>No address yet</span>
        )}
      </div>
      <div ref={ref} className="rp-screen rp-log">
        <pre aria-label="Server log" className="mono">
          {lines.map(stripAnsi).join('\n') || 'No output yet.'}
        </pre>
      </div>
    </>
  )
}

// ---- The viewer --------------------------------------------------------------------------

export function RunPeek({
  row,
  gone,
  now,
  inline,
  onStop,
  onOpen,
  onClose
}: {
  row: RunRow
  /** It stopped (or is no longer listed): what was known, without actions. */
  gone: boolean
  now: number
  /** Under its row (a narrow page) rather than beside the list. */
  inline: boolean
  onStop: (row: RunRow) => void
  onOpen: (row: RunRow) => void
  onClose: () => void
}) {
  const since = sinceLabel(row.since, now, hhmm, (at) => fmtDayMonth(at))
  const open = gone ? null : openLabel(row)
  const unshown = gone ? '' : unshownText(row)
  const kind = peekKind(row)
  const tone = gone ? '' : toneOf(row)
  return (
    <section
      className={`run-peek${inline ? ' inline' : ''}`}
      aria-label={`${row.what}: ${row.title}`}
      data-peek={row.id}
    >
      <header className="rp-hd">
        <div className="rp-tt">
          <span className="rp-what">{row.what}</span>
          <h2 title={row.title}>{row.title}</h2>
          <span className="rp-sub">
            {[row.where || 'In no project', since].filter(Boolean).join(' · ')}
          </span>
        </div>
        <span className={`run-st${tone ? ` ${tone}` : ''}`}>{gone ? 'Stopped' : row.word}</span>
        <button
          className="icon-btn"
          aria-label="Close the viewer"
          title="Close (Esc)"
          onClick={onClose}
        >
          <IconClose small />
        </button>
      </header>
      {gone ? (
        <p className="rp-note">Not running any more.</p>
      ) : (
        <>
          <div className="rp-acts">
            {open ? (
              <button className="btn sm" onClick={() => onOpen(row)}>
                {open}
              </button>
            ) : null}
            <button className="btn sm" onClick={() => onStop(row)}>
              Stop
            </button>
          </div>
          {unshown ? <p className="rp-note">{unshown}</p> : null}
          <div className="rp-body">
            {kind === 'terminal' ? (
              <PeekTerminal key={row.id} row={row} />
            ) : kind === 'chat' ? (
              <PeekChat key={row.id} row={row} />
            ) : (
              <PeekServer key={row.id} row={row} />
            )}
          </div>
        </>
      )}
    </section>
  )
}

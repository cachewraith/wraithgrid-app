import {
  Fragment,
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
  type RefObject
} from 'react'
import { AGENT_CLI_LABEL, AGENT_PROVIDER_LABEL } from '@shared/agent-clis'
import { contractHome, expandHome } from '@shared/paths'
import { useActions, useApp, useServices, usePref } from '../../app/services'
import { accountById, findPane } from '../../app/store'
import { newThread, pendingApproval, type ChatItem, type ChatThread } from '../../lib/chat-thread'
import { buildSlashItems, leadingCommand, splitMentions, type SlashItem } from '../../lib/slash'
import {
  IconClock,
  IconFork,
  IconQuote,
  IconRestart,
  IconRewind,
  IconSpeaker,
  IconStop
} from '../icons'
import { clockOpts, hhmm, messageTime } from '../../lib/time'
import { heard } from '../../lib/chat-announce'
import { fmtUntil } from '../../lib/usage-format'
import { fmtWhen } from '@shared/schedule'
import { useShallow } from 'zustand/react/shallow'
import { Composer, type ComposerHandle } from './Composer'
import { FirstRows, FirstWhere, useFolderFacts } from './FirstScreen'
import { ProviderLogo } from '../ProviderLogo'
import { cycleModes, type ChatBackgroundTask } from '@shared/chat'
import {
  AccountPicker,
  EffortPicker,
  ModePicker,
  ModelPicker,
  type AccountChoice
} from './ModelPicker'
import { liveWindow } from '@shared/usage'
import { useTicker } from '../UsageView'
import { CopyButton, Markdown } from './Markdown'
import { useFollow, innerScrollsUp } from './useFollow'
import { useDrawn } from './useDrawn'
import { rowState } from '../../lib/chat-rows'
import { formatDuration, planSteps, stepState, type RowPlan } from '../../lib/chat-steps'
import { JumpToLatest } from './JumpToLatest'
import { paceStep, revealedWords } from '../../lib/stream-pace'
import { motionMs, motionReduced } from '../../lib/motion'
import { panelDragging } from '../../lib/panel-drag'
import { promptHistory } from '../../lib/prompt-history'
import { ImageViewer } from './ImageViewer'
import { QuestionCard } from './QuestionCard'
import { ReplyButton } from './ReplyButton'
import { quoteSnippet, quotedCode, splitQuotes } from '../../lib/quotes'
import { waitsItsTurn } from '../../lib/chat-queue'
import { RunLine } from './RunLine'
import { ApprovalBar, ToolCard } from './ToolCard'
import { useFold } from './useFold'
import { PlanCard } from './PlanCard'
import { TurnFiles } from './TurnFiles'
import { FindBar } from './FindBar'
import { planOf } from '../../lib/chat-plan'
import { turnEdits, type TurnEdits } from '../../lib/turn-edits'
import { IS_MAC, isCommandKey, keyContext } from '../../app/shortcuts'
import { sideCommand } from '../../lib/fork'
import { SideChat } from './SideChat'

interface Props {
  paneId: string
  visible: boolean
  focused: boolean
}

/** Seconds since `since`, ticking while it is set. */
function useElapsed(since: number | null): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (since === null) return
    const t = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(t)
  }, [since])
  return since === null ? 0 : Math.max(0, now - since)
}

/**
 * Work the agent left running after its turn (#39): says the chat is waiting on it, not
 * stopped. claude reads each result in a turn of its own when it ends.
 */
function BackgroundTasks({ tasks }: { tasks: ChatBackgroundTask[] }) {
  const now = useTicker(1000)
  return (
    <div className="chat-bg" role="status" aria-live="polite">
      <div className="cb-head">
        <span className="pn-spin bg" aria-hidden="true" />
        <span>
          {tasks.length === 1 ? 'Running in background' : `${tasks.length} running in background`}
        </span>
        <span className="cb-hint">it reports back when done</span>
      </div>
      {tasks.map((x) => (
        <div key={x.id} className="cb-task">
          <span className="cb-kind">
            {x.kind === 'shell' ? '$' : x.kind === 'agent' ? '◇' : '•'}
          </span>
          <span className="cb-label" title={x.label}>
            {x.label}
          </span>
          <span className="cw-time">{formatDuration(Math.max(0, now - x.since))}</span>
        </div>
      ))}
    </div>
  )
}

/** A sent message's images as tiles (#50); a click opens them at full size. */
function UserImages({
  paneId,
  item
}: {
  paneId: string
  item: Extract<ChatItem, { kind: 'user' }>
}) {
  const { chat } = useServices()
  const [open, setOpen] = useState<number | null>(null)
  const thumbs = item.thumbs ?? []
  if (!thumbs.length)
    // Saved before thumbnails, or still being made: the count.
    return item.images ? (
      <span className="cmsg-imgs">
        {item.images} image{item.images === 1 ? '' : 's'}
      </span>
    ) : null
  return (
    <>
      <div className={`cmsg-thumbs${thumbs.length === 1 ? ' one' : ''}`}>
        {thumbs.map((src, i) => (
          <button
            key={i}
            className="cmsg-thumb"
            aria-label={`Open image ${i + 1} of ${thumbs.length}`}
            onClick={() => setOpen(i)}
          >
            <img src={src} alt="" draggable={false} decoding="async" />
          </button>
        ))}
      </div>
      {open !== null ? (
        <ImageViewer
          images={chat.images(paneId, item.id) ?? thumbs}
          at={Math.min(open, thumbs.length - 1)}
          onMove={setOpen}
          onClose={() => setOpen(null)}
        />
      ) : null}
    </>
  )
}

/**
 * Streamed text revealed at a steady pace (#52), a whole word at a time (#62), instead of in the
 * bursts it arrives in. Once
 * the stream ends (turn over, Stop, or a tool call next) all of it shows at once.
 */
/** How long text must stop growing before the working line shows under it again (#129). */
const TEXT_QUIET_MS = 1200
/** How often streamed text shows more: about as often as claude sends it. */
const REVEAL_MS = 50

function usePacedText(text: string, streaming: boolean, visible: boolean): string {
  const [paced] = useState(() => streaming && !motionReduced())
  // A long answer already there when the view opened (back to the pane) isn't replayed.
  const [shown, setShown] = useState(() => (paced && text.length < 200 ? 0 : text.length))
  const target = useRef(text.length)
  useLayoutEffect(() => {
    target.current = text.length
  })
  const on = paced && streaming
  useEffect(() => {
    // A hidden pane draws nothing: no frame loop (#141); back in view it catches up in 0.5 s.
    if (!on || !visible) return
    let raf = 0
    let last = performance.now()
    const tick = (now: number): void => {
      const dt = now - last
      // At most REVEAL_MS apart: each step restyles and lays out the growing message, and at
      // every frame that alone kept WebKitGTK's main thread busy while a chat streamed (#178).
      // A panel drag gets the frames; the reveal catches up after the release (#126).
      if (dt >= REVEAL_MS - 2 && !panelDragging()) {
        last = now
        setShown((n) => paceStep(n, target.current, dt))
      }
      raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [on, visible])
  return on ? revealedWords(text, shown) : text
}

function AgentMessage({
  paneId,
  id,
  text,
  streaming,
  visible
}: {
  paneId: string
  id: string
  text: string
  streaming: boolean
  visible: boolean
}) {
  const shown = usePacedText(text, streaming, visible)
  return (
    <div className={`cmsg agent${streaming ? ' streaming' : ''}`}>
      <Markdown text={shown} streaming={streaming} />
      {streaming ? null : (
        <div className="cmsg-tools">
          <CopyButton text={text} label="Copy answer" />
          <ReadAloudButton id={`${paneId}:${id}`} text={text} />
          <ForkButton paneId={paneId} itemId={id} />
        </div>
      )}
    </div>
  )
}

const noSubscribe = (): (() => void) => () => {}

/** Read aloud (toggles to Stop); a one-line note when this computer has no voice. */
function ReadAloudButton({ id, text }: { id: string; text: string }) {
  const { speech } = useServices()
  const playing = useSyncExternalStore(
    speech?.subscribe ?? noSubscribe,
    () => speech?.isPlaying(id) ?? false
  )
  const note = useSyncExternalStore(
    speech?.subscribe ?? noSubscribe,
    () => speech?.noteFor(id) ?? null
  )
  // Its chat closed (or the reply left the view) while it was read: the voice stops too.
  useEffect(
    () => () => {
      if (speech?.isPlaying(id)) speech.stop()
    },
    [speech, id]
  )
  if (!speech) return null
  const label = playing ? 'Stop' : 'Read aloud'
  return (
    <>
      <button
        className={`md-copy${playing ? ' on' : ''}`}
        aria-label={label}
        aria-pressed={playing}
        title={label}
        onClick={() => speech.toggle(id, text)}
      >
        {playing ? <IconStop small /> : <IconSpeaker small />}
      </button>
      {note ? (
        <span className="cmsg-note" role="status">
          {note}
        </span>
      ) : null}
    </>
  )
}

/** Fork from here: a new chat that carries the conversation up to this reply. */
function ForkButton({ paneId, itemId }: { paneId: string; itemId: string }) {
  const { forkChat } = useActions()
  return (
    <button
      className="md-copy"
      aria-label="Fork from here"
      title="Fork from here: a new chat that knows the conversation up to this reply"
      onClick={() => forkChat(paneId, itemId)}
    >
      <IconFork small />
    </button>
  )
}

/** When a message was sent or an answer began (settings, `showTimes`); nothing on older views. */
function MessageTime({ at }: { at?: number }) {
  return at === undefined ? null : (
    <time
      className="cmsg-time cw-time"
      dateTime={new Date(at).toISOString()}
      title={new Date(at).toLocaleString(undefined, clockOpts())}
    >
      {messageTime(at)}
    </time>
  )
}

/** On a user message's hover: Rewind to here (#170), files and/or conversation. */
function RewindButton({ paneId, itemId }: { paneId: string; itemId: string }) {
  const { openModal } = useActions()
  return (
    <div className="cmsg-tools">
      <button
        className="md-copy"
        aria-label="Rewind to here"
        title="Rewind to here"
        onClick={() => openModal({ kind: 'rewind', paneId, itemId })}
      >
        <IconRewind small />
      </button>
    </div>
  )
}

/**
 * One item with its row. Memoized, and given only what it uses (`rowState`): a switch or a turn's
 * start renders no settled message again (#178). Folding changes the row around the item, never
 * the item (#181).
 */
export const Row = memo(function Row({
  enter,
  run,
  cont,
  under,
  folded,
  end,
  ...item
}: Parameters<typeof Item>[0] & { enter: boolean } & Pick<
    RowPlan,
    'run' | 'cont' | 'under' | 'folded' | 'end'
  >) {
  const cls = `chat-it ${item.item.kind}${enter ? ' enter' : ''}`
  if (!run)
    return (
      <div className={cls}>
        <Item {...item} />
      </div>
    )
  // Its dot on the run's timeline (#191): the step's state, where the line starts and stops.
  const dot = item.item.kind === 'tool' ? stepState(item.item, item.live) : 'think'
  const spine = ` sp-${dot}${cont ? '' : ' sp-top'}${end ? ' sp-end' : ''}`
  return (
    <FoldRow
      className={`${cls} cstep${spine}${cont ? ' cont' : ''}${under ? ' under' : ''}${folded ? ' folded' : ''}`}
      run={run}
      folded={folded}
    >
      <Item {...item} />
    </FoldRow>
  )
})

/** A row of a run: closes to nothing when its run folds (#181). */
function FoldRow({
  className,
  run,
  folded,
  children
}: {
  className: string
  run: string
  folded: boolean
  children: ReactNode
}) {
  const ref = useFold(folded)
  return (
    <div className={className} data-run={run}>
      <div className="cstep-in" ref={ref}>
        {children}
      </div>
    </div>
  )
}

const Item = memo(function Item({
  paneId,
  item,
  live,
  streaming,
  visible,
  cwd,
  home,
  dir,
  edits
}: {
  paneId: string
  item: ChatItem
  live: boolean
  streaming: boolean
  visible: boolean
  cwd: string
  home: string
  /** The folder a step ran in, when it is worth saying. */
  dir: string
  /** A finished turn's: the files it changed. */
  edits?: TurnEdits
}) {
  const thinkingView = usePref('thinkingView')
  const showTimes = usePref('showTimes')
  switch (item.kind) {
    case 'user': {
      // Quotes it replies to (#184) sit above the bubble; the bubble holds what was typed. Saved
      // and old messages carry them as leading blockquotes, so both read the same.
      const { quotes, rest } = splitQuotes(item.text)
      return (
        <div className="cmsg user">
          {showTimes ? <MessageTime at={item.at} /> : null}
          <RewindButton paneId={paneId} itemId={item.id} />
          <div className="cmsg-col">
            {quotes.length ? (
              <div className="cmsg-quotes">
                {quotes.map((q, i) => (
                  <QuoteCard key={i} text={q} />
                ))}
              </div>
            ) : null}
            {rest.trim() || item.images || !quotes.length ? (
              <div className="cmsg-bubble">
                <UserImages paneId={paneId} item={item} />
                <UserText text={rest} />
              </div>
            ) : null}
          </div>
        </div>
      )
    }
    case 'assistant':
      return (
        <>
          <AgentMessage
            paneId={paneId}
            id={item.id}
            text={item.text}
            streaming={streaming}
            visible={visible}
          />
          {showTimes && !streaming ? <MessageTime at={item.at} /> : null}
        </>
      )
    case 'handoff':
      return (
        <>
          <div className="cdiv" role="separator">
            <ProviderLogo cli={item.toCli} />
            <span>{item.divider}</span>
          </div>
          <details className="chat-handoff">
            <summary>
              Handoff from {AGENT_PROVIDER_LABEL[item.fromCli]} · {item.messages} messages{' '}
              <span>show</span>
            </summary>
            <pre>{item.text}</pre>
          </details>
        </>
      )
    case 'thinking':
      return item.text.trim() && thinkingView !== 'hidden' ? (
        <details className="cthink" open={thinkingView === 'open'}>
          <summary>Thought process</summary>
          <div className="cthink-body">{item.text}</div>
        </details>
      ) : null
    case 'tool': {
      const plan = planOf(item)
      return plan !== null ? (
        <PlanCard paneId={paneId} item={item} plan={plan} live={live} />
      ) : (
        <ToolCard item={item} live={live} cwd={cwd} home={home} dir={dir} />
      )
    }
    case 'notice':
      return item.level === 'divider' ? (
        <div className="cdiv" role="separator" aria-label={item.text}>
          <span>{item.text}</span>
        </div>
      ) : (
        <div className={`cnote ${item.level}`}>{item.text}</div>
      )
    case 'turn': {
      const foot = item.error ? (
        <div className="cnote error">{item.error}</div>
      ) : item.durationMs !== null || item.costUsd !== null ? (
        <div className="cturn">
          {[
            item.durationMs !== null ? formatDuration(item.durationMs) : null,
            item.costUsd ? `$${item.costUsd.toFixed(item.costUsd < 0.01 ? 4 : 2)}` : null
          ]
            .filter(Boolean)
            .join(' · ')}
        </div>
      ) : null
      return edits ? (
        <>
          <TurnFiles paneId={paneId} edits={edits} />
          {foot}
        </>
      ) : (
        foot
      )
    }
  }
})

/**
 * A chat pane (ADR 0002): the conversation with the pane's CLI running headless. It never
 * knows which CLI that is; main's adapter turned the CLI's output into ChatEvents.
 */
/**
 * Settings → Read out (`announce`): a live region per chat, for screen readers. Only changes
 * after the view opened are said; nothing is drawn.
 */
function ChatAnnouncer({ thread, cwd, home }: { thread: ChatThread; cwd: string; home: string }) {
  const mode = usePref('announce')
  const [said, setSaid] = useState('')
  const { busy, items } = thread
  const asking = busy && !!pendingApproval(thread)
  const last = useRef({ state: { busy, asking }, from: items.length })
  useEffect(() => {
    const was = last.current
    if (was.state.busy === busy && was.state.asking === asking && was.from >= items.length) return
    const state = { busy, asking }
    const got = heard(was.state, state, items, was.from, mode, cwd, home)
    last.current = { state, from: got.from }
    if (got.say.length) setSaid(got.say.join('. '))
  }, [busy, asking, items, mode, cwd, home])
  return (
    <div className="sr-only" aria-live="polite" aria-atomic="true">
      {said}
    </div>
  )
}

function ChatViewBody({ paneId, visible, focused }: Props) {
  const { chat, store } = useServices()
  const actions = useActions()
  const thread = useSyncExternalStore(
    useCallback((cb) => chat.subscribe(paneId, cb), [chat, paneId]),
    () => chat.thread(paneId)
  )
  const pane = useApp((s) => findPane(s.config, paneId)?.pane)
  const account = useApp((s) => accountById(s.config, pane?.accountId ?? null))
  const started = useApp((s) => !!s.runtime[paneId]?.started)
  const exit = useApp((s) => s.runtime[paneId]?.exit ?? null)
  const home = useApp((s) => s.info.homeDir)
  const canTakeFocus = useApp(
    (s) => s.view === 'grid' && s.modal === null && s.closingPaneId !== paneId
  )

  useEffect(() => {
    store.getState().requestStart(paneId)
  }, [store, paneId])

  // Follow new output while the view is at the bottom; leave it alone once scrolled up.
  const scrollRef = useRef<HTMLDivElement>(null)
  const follow = useFollow(scrollRef, thread.items, visible)
  const { colRef, onScroll, pause, toEnd, hold } = follow

  const {
    first: from,
    drawn,
    touched
  } = useDrawn(scrollRef, thread.items, visible, follow.following)

  // Items already there when the view opened, or read from disk, appear at once; new ones
  // animate in.
  const [opened] = useState(() => chat.thread(paneId).items.length)
  const still = Math.max(opened, thread.restored)

  const elapsed = useElapsed(thread.busy ? thread.turnStartedAt : null)
  // ↑/↓ in the box step through this chat's sent prompts (#132). Only user messages and a
  // loaded view change it, and both bump `seq`: not every streamed token (#141).
  const history = useMemo(
    () => promptHistory(thread.items),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [thread.seq, thread.restored]
  )
  // Text that stopped growing (#129): the turn goes on unseen (e.g. Claude writing a big tool
  // call), so after a short quiet the working line comes back under it.
  const tail = thread.items[thread.items.length - 1]
  const textKey =
    thread.busy && tail?.kind === 'assistant' ? `${tail.id}:${tail.text.length}` : null
  const [quietKey, setQuietKey] = useState<string | null>(null)
  useEffect(() => {
    if (!textKey) return
    const t = setTimeout(() => setQuietKey(textKey), TEXT_QUIET_MS)
    return () => clearTimeout(t)
  }, [textKey])
  // Select → Reply (#164): the selection goes to the message box as a quote, once per id.
  const [quote, setQuote] = useState<{ id: number; text: string } | null>(null)
  const reply = useCallback((text: string) => setQuote((q) => ({ id: (q?.id ?? 0) + 1, text })), [])
  // The side chat docked on the right (`/side`, "Ask in side chat"): selected text goes into
  // its box as a quote, once per id.
  const side = useApp((s) => s.sideChats[paneId] ?? null)
  const [sideQuote, setSideQuote] = useState<{ id: number; text: string } | null>(null)
  // Closed: a quote it never took must not come back in the next one.
  if (!side && sideQuote) setSideQuote(null)
  const askSide = useCallback(
    (question: string, quote: string | null): void => {
      void actions.openSideChat(paneId, question, quote).then((err) => {
        if (err) chat.notice(paneId, 'error', `Side chat: ${err}`)
      })
    },
    [actions, chat, paneId]
  )
  const sideAbout = useCallback(
    (text: string): void => {
      askSide('', null)
      setSideQuote((q) => ({ id: (q?.id ?? 0) + 1, text }))
    },
    [askSide]
  )
  // The first screen (#176): nothing was said yet. A chat reopened from disk waits for its view.
  const [loaded, setLoaded] = useState(!pane?.hasConversation)
  useEffect(() => {
    let live = true
    void chat.load(paneId).then(() => live && setLoaded(true))
    return () => {
      live = false
    }
  }, [chat, paneId])
  const first =
    loaded &&
    newThread(thread) &&
    (thread.items.length === 0 ||
      (!pane?.hasConversation &&
        (!!exit?.spawnError ||
          !thread.items.some((it) => it.kind === 'notice' && it.level === 'error'))))
  const branch = useApp((s) => s.git[paneId]?.branch ?? '')
  const cwdAbs = expandHome(pane?.cwd ?? '', home)
  // The account's own folder: claude's plan files land there, not in the project.
  const agentDir = useApp((s) =>
    expandHome(accountById(s.config, pane?.accountId ?? null)?.configDir ?? '', home)
  )
  const remote = useApp((s) => !!findPane(s.config, paneId)?.ws.machineId)
  const facts = useFolderFacts(paneId, cwdAbs, first && visible && !remote, focused)
  const boxRef = useRef<ComposerHandle>(null)
  const [hasDraft, setHasDraft] = useState(false)
  const [worktree, setWorktree] = useState(false)
  const [making, setMaking] = useState(false)
  const [madeError, setMadeError] = useState<string | null>(null)
  // Another folder: what was chosen for the last one is over.
  const [lastCwd, setLastCwd] = useState(cwdAbs)
  if (lastCwd !== cwdAbs) {
    setLastCwd(cwdAbs)
    setWorktree(false)
    setMadeError(null)
  }
  if (making && !first) setMaking(false)
  const glideFrom = useRef<number | null>(null)
  const leave = useCallback((): void => {
    const root = scrollRef.current?.closest<HTMLElement>('.chat')
    const box = root?.querySelector('.cc-box')
    if (!root || !box) return
    glideFrom.current = box.getBoundingClientRect().bottom
    const rows = root.querySelector<HTMLElement>('.fs-rows')
    const ms = motionMs(190)
    if (!rows || !ms) return
    // The rows fade where they were while the box glides past them.
    const at = rows.getBoundingClientRect()
    const base = root.getBoundingClientRect()
    const ghost = rows.cloneNode(true) as HTMLElement
    ghost.inert = true
    ghost.setAttribute('aria-hidden', 'true')
    ghost.classList.add('ghost')
    ghost.style.cssText = `top:${at.top - base.top}px;left:${at.left - base.left}px;width:${at.width}px;height:${at.height}px`
    root.append(ghost)
    window.setTimeout(() => ghost.remove(), ms + 30)
  }, [])
  const firstRef = useRef(first)
  useLayoutEffect(() => {
    const was = firstRef.current
    firstRef.current = first
    const from = glideFrom.current
    if (first || !was || from === null) return
    glideFrom.current = null
    const foot = scrollRef.current?.closest('.chat')?.querySelector<HTMLElement>('.chat-foot')
    const box = foot?.querySelector('.cc-box')
    const ms = motionMs(300)
    if (!foot || !box || !ms) return
    const dy = from - box.getBoundingClientRect().bottom
    if (Math.abs(dy) > 1)
      foot.animate([{ transform: `translateY(${dy}px)` }, { transform: 'none' }], {
        duration: ms,
        easing: 'cubic-bezier(0.22, 1, 0.36, 1)'
      })
  }, [first])
  const send = useCallback(
    (text: string, images: Parameters<typeof actions.chatSend>[2]): void => {
      // `/side <question>` (or `/btw`) asks in the side chat; nothing goes to this one.
      const ask = images.length ? null : sideCommand(text)
      if (ask) return askSide(ask.question, ask.quote)
      toEnd()
      if (firstRef.current) leave()
      if (firstRef.current && worktree) {
        setMaking(true)
        setMadeError(null)
        void actions.chatSendInWorktree(paneId, text, images).then((err) => {
          // Until its message shows, the screen says what it waits for.
          if (err !== null) setMaking(false)
          setMadeError(err)
        })
        return
      }
      actions.chatSubmit(paneId, text, images)
    },
    [actions, paneId, toEnd, leave, worktree, askSide]
  )
  const toRows = useCallback((): boolean => {
    const root = scrollRef.current?.closest('.chat')
    const row = [
      ...(root?.querySelectorAll<HTMLElement>('.fs-r, .fs-tb, .fs-start button') ?? [])
    ].find((x) => x.tagName === 'BUTTON' && x.offsetParent && !(x as HTMLButtonElement).disabled)
    row?.focus()
    return !!row
  }, [])
  // Runs of steps (#181): which are folded, and what their lines say.
  const thinking = usePref('thinkingView')
  const fold = usePref('toolView') === 'collapsed'
  const toolCalls = usePref('chatToolCalls')
  const [openRuns, setOpenRuns] = useState<ReadonlySet<string>>(() => new Set())
  const [held, setHeld] = useState<ReadonlySet<string> | null>(null)
  const { items: all, busy, turnStartedAt } = thread
  const plan = useMemo(
    () =>
      planSteps(all, {
        busy,
        turnStartedAt,
        thinking,
        fold,
        toolCalls,
        open: openRuns,
        held,
        cwd: cwdAbs,
        home
      }),
    [all, busy, turnStartedAt, thinking, fold, toolCalls, openRuns, held, cwdAbs, home]
  )
  // What each finished turn changed: the same objects while its steps are, so rows keep still.
  const edits = useMemo(() => turnEdits(all, cwdAbs, agentDir), [all, cwdAbs, agentDir])
  // Find in chat (Ctrl+F / ⌘F by default) while this chat is focused, where its `when` says.
  const [find, setFind] = useState(0)
  useEffect(() => {
    if (!focused || !visible || first) return
    const onKey = (e: KeyboardEvent): void => {
      const at = e.target instanceof Element ? e.target : null
      if (!isCommandKey('find', e, keyContext(at, true), IS_MAC) || store.getState().modal) return
      e.preventDefault()
      e.stopPropagation()
      setFind((n) => n + 1)
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [focused, visible, first, store])
  const closeFind = useCallback((): void => {
    setFind(0)
    boxRef.current?.focus()
  }, [])
  const findAway = useCallback((): void => pause(true), [pause])
  // Up in the chat, nothing more folds until the reader is back at its end.
  if (follow.away && held === null) setHeld(plan.folds)
  else if (!follow.away && held !== null) setHeld(null)
  const toggleRun = useCallback(
    (run: string): void => {
      hold()
      setOpenRuns((was) => {
        const next = new Set(was)
        if (!next.delete(run)) next.add(run)
        return next
      })
    },
    [hold]
  )
  // The browser found text in a folded step: its run opens.
  useEffect(() => {
    const col = colRef.current
    if (!col) return
    const found = (e: Event): void => {
      const run = (e.target as HTMLElement).closest<HTMLElement>('[data-run]')?.dataset.run
      if (run) setOpenRuns((was) => new Set(was).add(run))
    }
    col.addEventListener('beforematch', found)
    return () => col.removeEventListener('beforematch', found)
  }, [colRef])
  if (!pane) return null

  const cwdLabel = contractHome(cwdAbs, home)
  const cliLabel = account ? AGENT_CLI_LABEL[account.cli] : 'agent'
  const approval = thread.busy ? pendingApproval(thread) : null
  const last = thread.items[thread.items.length - 1]
  const streamingId = thread.busy && last?.kind === 'assistant' ? last.id : null
  const ready = started && !exit && !making
  const working = thread.busy && !approval && (!streamingId || quietKey === textKey)
  // The last row drawn; when it is a step, Working is the tip of its timeline (#191).
  let lastShown = all.length - 1
  while (lastShown >= 0 && plan.rows[lastShown]!.skip) lastShown--
  const tip = working && lastShown >= from && !!plan.rows[lastShown]!.run

  return (
    <>
      <div className={`chat${first ? ' first' : ''}${first && hasDraft ? ' typing' : ''}`}>
        <div
          className="chat-scroll"
          ref={scrollRef}
          onScroll={onScroll}
          onWheelCapture={(e) => {
            if (Math.abs(e.deltaY) < Math.abs(e.deltaX)) follow.sideways()
            else if (wheelScrollsUp(e.nativeEvent, scrollRef.current)) pause(true)
          }}
          onTouchStartCapture={follow.touchStart}
          onTouchMoveCapture={follow.touchMove}
          onPointerDown={(e) => {
            // Held, a scroll up may be the scrollbar's, overlay ones included (WebKitGTK, #186).
            follow.press()
            // Only a press on the scrollbar; the empty margins beside the column are not input.
            const el = e.currentTarget
            if (e.target === el && e.nativeEvent.offsetX >= el.clientWidth) follow.holdScrollbar()
          }}
          onKeyDownCapture={(e) => {
            if (
              (['ArrowUp', 'PageUp', 'Home'].includes(e.key) || (e.key === ' ' && e.shiftKey)) &&
              !innerScrollsUp(e.target, scrollRef.current)
            )
              pause()
          }}
        >
          <div className="chat-col" ref={colRef} onClickCapture={touched}>
            {first
              ? null
              : drawn.map((it, i) => {
                  const row = plan.rows[from + i]!
                  if (row.skip) return null
                  const { run, cont, under, folded, dir } = row
                  // Working goes on from the run's last dot (#191).
                  const end = row.end && !(tip && from + i === lastShown)
                  const head = run && (row.lead || i === 0) ? plan.heads.get(run) : undefined
                  return (
                    <Fragment key={it.id}>
                      {head ? <RunLine run={run} {...head} onToggle={toggleRun} /> : null}
                      <Row
                        paneId={paneId}
                        item={it}
                        enter={from + i >= still}
                        {...rowState(it, streamingId, row.current, visible)}
                        cwd={cwdAbs}
                        home={home}
                        run={run}
                        cont={cont}
                        under={under}
                        folded={folded}
                        end={end}
                        dir={dir}
                        edits={it.kind === 'turn' ? edits.get(it.id) : undefined}
                      />
                    </Fragment>
                  )
                })}
            {working ? (
              <div className={`chat-working${tip ? ' sp-tip' : ''}`} aria-live="polite">
                {account ? (
                  <span className="cw-logo" aria-hidden="true">
                    <ProviderLogo cli={account.cli} size={15} fallbackName={account.name} />
                  </span>
                ) : null}
                <span className="cw-label">
                  {last?.kind === 'tool' || last?.kind === 'assistant' ? 'Working' : 'Thinking'}
                </span>
                {elapsed >= 2000 ? (
                  <span className="cw-time">{formatDuration(elapsed)}</span>
                ) : null}
              </div>
            ) : null}
            {thread.background.length ? <BackgroundTasks tasks={thread.background} /> : null}
          </div>
        </div>
        <ChatAnnouncer thread={thread} cwd={cwdAbs} home={home} />
        {find && !first ? (
          <FindBar
            scrollRef={scrollRef}
            signal={find}
            focused={focused}
            onScrollAway={findAway}
            onClose={closeFind}
          />
        ) : null}
        <ReplyButton root={scrollRef} onReply={reply} onSide={sideAbout} />
        <JumpToLatest show={follow.away} fresh={follow.fresh} onJump={follow.jump} />
        {first ? (
          <FirstWhere
            paneId={paneId}
            cwdLabel={cwdLabel}
            branch={facts === undefined ? '' : facts ? (facts.branch ?? '') : branch}
            worktree={worktree}
          />
        ) : null}
        <ChatFoot
          paneId={paneId}
          first={first}
          box={boxRef}
          onDraft={setHasDraft}
          onDown={toRows}
          cliLabel={cliLabel}
          cwdLabel={cwdLabel}
          ready={ready}
          busy={thread.busy}
          approval={approval}
          history={history}
          models={thread.models}
          running={thread.model}
          controls={thread.controls}
          commands={thread.commands}
          terminalOnly={thread.terminalOnly}
          autoFocus={focused && visible && canTakeFocus}
          quote={quote}
          onSend={send}
        />
        {first ? (
          <FirstRows
            paneId={paneId}
            cwdAbs={cwdAbs}
            cli={account?.cli ?? null}
            facts={remote ? null : facts}
            box={boxRef}
            hasDraft={hasDraft}
            worktree={worktree}
            making={making}
            error={madeError}
            onWorktree={setWorktree}
          />
        ) : null}
      </div>
      {side ? (
        <SideChat
          paneId={paneId}
          sideId={side.id}
          started={side.started}
          error={side.error}
          quote={sideQuote}
          onAdd={reply}
        />
      ) : null}
    </>
  )
}

interface FootProps {
  paneId: string
  /** The first screen says where it works and what is wrong; the box then doesn't. */
  first: boolean
  box: RefObject<ComposerHandle | null>
  onDraft: (has: boolean) => void
  onDown: () => boolean
  cliLabel: string
  cwdLabel: string
  ready: boolean
  busy: boolean
  approval: Extract<ChatItem, { kind: 'tool' }> | null
  history: string[]
  models: ChatThread['models']
  running: string | null
  controls: ChatThread['controls']
  commands: ChatThread['commands']
  terminalOnly: string[]
  autoFocus: boolean
  quote: { id: number; text: string } | null
  onSend: (text: string, images: Parameters<ReturnType<typeof useActions>['chatSend']>[2]) => void
}

/**
 * Everything under the thread: queued messages, the approval or question card, the stopped
 * and sign-in bars, the message box and its pickers. Memoized, so a streamed token, which
 * changes none of its props, doesn't re-render it (#141).
 */
const ChatFoot = memo(function ChatFoot({
  paneId,
  first,
  box,
  onDraft,
  onDown,
  cliLabel,
  cwdLabel,
  ready,
  busy,
  approval,
  history,
  models,
  running,
  controls,
  commands,
  terminalOnly,
  autoFocus,
  quote,
  onSend
}: FootProps) {
  const { api } = useServices()
  const actions = useActions()
  const drop = useApp((s) => s.chatDrops[paneId] ?? null)
  const pane = useApp((s) => findPane(s.config, paneId)?.pane)
  const account = useApp((s) => accountById(s.config, pane?.accountId ?? null))
  const exit = useApp((s) => s.runtime[paneId]?.exit ?? null)
  // The `/` menu: the CLI's commands for this chat.
  const [modelSignal, setModelSignal] = useState(0)
  const [effortSignal, setEffortSignal] = useState(0)
  const [modeSignal, setModeSignal] = useState(0)
  const slashItems = useMemo(
    () => buildSlashItems(commands, terminalOnly),
    [commands, terminalOnly]
  )
  // The `@` menu (#159): main lists the pane's own folder.
  const listFiles = useCallback((q: string) => api.chat.listFiles(paneId, q), [api, paneId])
  // All accounts: same-CLI continuation or a cross-CLI handoff (#78).
  const accounts = useApp((s) => s.config.accounts)
  const accountInfo = useApp((s) => s.accountInfo)
  const limits = useApp((s) => s.usage.limits)
  // A limit past its reset reads 0%.
  const at = useTicker(60_000)
  const choices = useMemo((): AccountChoice[] => {
    return accounts.map((a) => {
      const five = liveWindow(limits[a.id]?.fiveHour ?? null, at)
      return {
        id: a.id,
        cli: a.cli,
        name: a.name,
        plan: accountInfo[a.id]?.info?.plan ?? null,
        sessionPct: five ? Math.round(five.utilization * 100) : null,
        signedIn: a.signedIn
      }
    })
  }, [accounts, accountInfo, limits, at])
  const branch = useApp((s) => s.git[paneId]?.branch ?? '')
  // Race this prompt (#168): a local chat in a git repository.
  const raceable = useApp((s) => !!s.git[paneId]?.repo && !findPane(s.config, paneId)?.ws.machineId)
  const currentChoice = choices.find((c) => c.id === account?.id)
  // "Send later" (#77): this chat's queued messages, and when its account's limit resets.
  const queued = useApp(
    useShallow((s) =>
      s.config.schedules.filter(
        (j) => j.oneShot && j.target.kind === 'chat' && j.target.paneId === paneId
      )
    )
  )
  // Messages sent while it worked, waiting for the turn to end (`whileWorking`).
  const waiting = useApp((s) => s.chatQueue[paneId])
  const steer = !waitsItsTurn(usePref('whileWorking'), account?.cli ?? null, busy, 0)
  const resetAt = (() => {
    const l = account ? limits[account.id] : undefined
    const times = [l?.fiveHour, l?.sevenDay]
      .map((w) => liveWindow(w ?? null, at))
      .filter((w) => w && w.utilization > 0)
      .map((w) => w!.resetsAt)
      .filter((t) => t > at)
    return times.length ? Math.min(...times) : null
  })()
  if (!pane) return null

  const asking = !!approval?.approval?.questions
  const notSignedIn = !!account && !account.signedIn
  // What the `/` menu's own commands do.
  const chosenModel = models.find((m) => m.value === (pane.model ?? 'default')) ?? models[0]
  const autoMode = chosenModel?.autoMode === true
  // The pick shows at once; `pane.chatMode` also follows what the CLI reports (and a refused
  // switch puts it back), so waiting for the CLI here only made the picker look stuck.
  const mode = pane.chatMode ?? 'default'
  const runCommand = (item: SlashItem): void => {
    if (item.name === 'new') actions.chatNew(paneId)
    else if (item.name === 'model') setModelSignal((n) => n + 1)
    else if (item.name === 'effort') setEffortSignal((n) => n + 1)
    else if (item.name === 'mode') setModeSignal((n) => n + 1)
    else if (item.name === 'usage') actions.setView('usage')
  }

  return (
    <div className="chat-foot">
      {queued.map((j) => (
        <div key={j.id} className="cqueue" role="status" aria-label="Queued message">
          <IconClock small />
          <span className="cqueue-t" title={j.prompt}>
            {j.prompt}
          </span>
          <span className="cqueue-w">
            {j.when.kind === 'reset'
              ? `when ${account?.name ?? 'the'} limit resets${j.nextAt ? ` · ${fmtUntil(j.nextAt, at)}` : ''}`
              : j.nextAt
                ? `at ${fmtWhen(j.nextAt, at, hhmm)} · ${fmtUntil(j.nextAt, at)}`
                : 'queued'}
          </span>
          <button className="btn sm gh" onClick={() => actions.deleteJob(j.id)}>
            Cancel
          </button>
          <button className="btn sm" onClick={() => actions.runJobNow(j.id)}>
            Send now
          </button>
        </div>
      ))}
      {waiting?.map((m) => (
        <div key={m.id} className="cqueue" role="status" aria-label="Queued message">
          <IconClock small />
          <span className="cqueue-t" title={m.text}>
            {m.text || `${m.images.length} image${m.images.length === 1 ? '' : 's'}`}
          </span>
          <span className="cqueue-w">{busy ? 'after this turn' : 'not sent'}</span>
          <button className="btn sm gh" onClick={() => actions.dropQueued(paneId, m.id)}>
            Cancel
          </button>
          <button
            className="btn sm"
            disabled={!ready}
            onClick={() => actions.sendQueued(paneId, m.id)}
          >
            Send now
          </button>
        </div>
      ))}
      {approval?.approval?.questions ? (
        <QuestionCard
          key={approval.approval.reqId}
          questions={approval.approval.questions}
          cli={account?.cli ?? null}
          onAnswer={(answers) =>
            actions.chatApprove(paneId, approval.approval!.reqId, 'allow', answers)
          }
          onSkip={() => actions.chatApprove(paneId, approval.approval!.reqId, 'deny')}
        />
      ) : approval?.approval ? (
        <ApprovalBar
          key={approval.approval.reqId}
          item={approval}
          onDecide={(d) => actions.chatApprove(paneId, approval.approval!.reqId, d)}
        />
      ) : null}
      {exit && !(first && exit.spawnError) ? (
        <div className="chat-bar err">
          <span>
            {exit.spawnError
              ? (exit.message ?? 'The agent could not start.')
              : 'The agent stopped.'}
            {!exit.spawnError && exit.message ? (
              <span className="mono"> {exit.message}</span>
            ) : null}
          </span>
          {api.cloud && !exit.spawnError ? (
            <button
              className="btn gh"
              onClick={() =>
                actions.openModal({
                  kind: 'feedback',
                  report: {
                    title: `${cliLabel} stopped`,
                    log: `${cliLabel} stopped\n${exit.message ?? 'No message.'}`
                  }
                })
              }
            >
              Report this
            </button>
          ) : null}
          <button className="btn" onClick={() => actions.restartPane(paneId)}>
            <IconRestart small /> Restart
          </button>
        </div>
      ) : notSignedIn ? (
        <div className="chat-bar">
          <span>{account.name} is not signed in. Sign in once, then come back.</span>
          <button className="btn" onClick={() => actions.loginAccount(account.id)}>
            Sign in
          </button>
        </div>
      ) : null}
      <Composer
        draftKey={paneId}
        drop={drop}
        onDropTaken={() => actions.takeChatDrop(paneId)}
        placeholder={
          asking ? 'Answer the questions above, or Skip to type instead…' : `Message ${cliLabel}…`
        }
        ready={ready}
        busy={busy}
        steer={steer}
        waiting={asking}
        history={history}
        autoFocus={autoFocus}
        quote={quote}
        voice={api.voice}
        meta={first ? [] : [cwdLabel, branch]}
        handle={box}
        onDraft={onDraft}
        onDown={first ? onDown : undefined}
        model={
          // Any CLI whose adapter reports models gets the controls.
          currentChoice || models.length || pane.model ? (
            <>
              {currentChoice ? (
                <AccountPicker
                  current={currentChoice}
                  accounts={choices}
                  busy={busy}
                  onPick={(id) =>
                    actions.openModal({ kind: 'switchChatAccount', paneId, accountId: id })
                  }
                  onSignIn={(id) => actions.loginAccount(id)}
                />
              ) : null}
              <ModelPicker
                models={models}
                model={pane.model}
                running={running}
                openSignal={modelSignal}
                onModel={(m) => actions.chatSetModel(paneId, m)}
                // The Race dialog (#168) with the box's text, its runner list in focus.
                onSeveral={
                  raceable
                    ? () =>
                        actions.openModal({
                          kind: 'race',
                          paneId,
                          prompt: box.current?.text() ?? '',
                          focus: 'runners'
                        })
                    : undefined
                }
              />
              <EffortPicker
                efforts={chosenModel?.efforts ?? []}
                effort={pane.effort}
                busy={busy}
                openSignal={effortSignal}
                onEffort={(e) => actions.chatSetEffort(paneId, e)}
              />
              <ModePicker
                mode={mode}
                autoMode={autoMode}
                modes={controls?.modes}
                asks={controls?.approvals ?? true}
                openSignal={modeSignal}
                onMode={(m) => actions.chatSetMode(paneId, m)}
              />
            </>
          ) : null
        }
        onCycleMode={() => {
          const list = cycleModes(autoMode).filter((m) => !controls || controls.modes.includes(m))
          actions.chatSetMode(paneId, list[(list.indexOf(mode) + 1) % list.length]!)
        }}
        commands={slashItems}
        onListFiles={listFiles}
        onCommand={runCommand}
        onSend={onSend}
        onStop={() => actions.chatInterrupt(paneId)}
        onPickFiles={() => api.chat.pickFiles(paneId)}
        sendLater={
          account
            ? {
                reset:
                  resetAt !== null
                    ? {
                        label: `When ${account.name}'s limit resets`,
                        hint: fmtUntil(resetAt, at)
                      }
                    : null,
                onQueue: (text, when) => actions.queueMessage(paneId, text, when)
              }
            : undefined
        }
        filePath={api.chat.filePath}
        onRace={
          raceable ? (text) => actions.openModal({ kind: 'race', paneId, prompt: text }) : undefined
        }
      />
    </div>
  )
})

/** Lines past which a sent quote is cut until it is opened. */
const QUOTE_LINES = 2

/** The earlier message a quote came from: the latest one above `from` that contains its text. */
function quoteSource(from: HTMLElement, text: string): HTMLElement | null {
  const snippet = quoteSnippet(text).toLowerCase()
  const chat = from.closest('.chat')
  const own = from.closest('.cmsg')
  if (!snippet || !chat) return null
  const all = [...chat.querySelectorAll<HTMLElement>('.cmsg')]
  const before = own ? all.slice(0, all.indexOf(own as HTMLElement)) : all
  return (
    before
      .reverse()
      .find((m) => (m.textContent ?? '').replace(/\s+/g, ' ').toLowerCase().includes(snippet)) ??
    null
  )
}

/**
 * What a sent message replies to (#164, #184): a quiet line above the bubble, two lines until a
 * click opens it whole; "Show in chat" scrolls to the message it came from and marks it.
 */
function QuoteCard({ text }: { text: string }) {
  const ref = useRef<HTMLDivElement>(null)
  const [open, setOpen] = useState(false)
  const code = quotedCode(text)
  const shown = code ? code.code : text
  const long = shown.split('\n').length > QUOTE_LINES || shown.length > 240
  const jump = (): void => {
    const el = ref.current && quoteSource(ref.current, text)
    if (!el) return
    el.scrollIntoView({ block: 'center', behavior: 'smooth' })
    el.classList.remove('quote-hit')
    void el.offsetWidth // restart the mark when it is clicked again
    el.classList.add('quote-hit')
    window.setTimeout(() => el.classList.remove('quote-hit'), 1600)
  }
  return (
    <div ref={ref} className={`cmsg-quote${open ? ' open' : ''}`}>
      <button
        className="cmsg-quote-t"
        aria-expanded={long ? open : undefined}
        aria-label={long ? (open ? 'Show less of the quote' : 'Show all of the quote') : 'Quote'}
        title={code?.lang ? `Quoted ${code.lang}` : undefined}
        onClick={long ? () => setOpen(!open) : jump}
      >
        <IconQuote small />
        <blockquote className={`cmsg-quote-tx${code ? ' code' : ''}`}>{shown}</blockquote>
      </button>
      <button className="cmsg-quote-go" onClick={jump} title="Scroll to where this came from">
        Show in chat
      </button>
    </div>
  )
}

/** A message that starts with `/command` shows the command as a chip; `@path` mentions too (#159). */
function UserText({ text }: { text: string }) {
  const cmd = leadingCommand(text)
  const rest = cmd ? cmd.rest : text
  return (
    <>
      {cmd ? <span className="cmd-chip">/{cmd.name}</span> : null}
      {cmd && rest ? ' ' : null}
      {splitMentions(rest).map((part, i) =>
        part.mention ? (
          <span key={i} className="cmd-chip mention" title={part.text.slice(1)}>
            {part.text}
          </span>
        ) : (
          part.text
        )
      )}
    </>
  )
}

/**
 * True when a wheel event moves the chat itself up: mostly vertical (a sideways swipe over a
 * code block has small vertical noise), and not taken by an inner box that can still scroll up.
 */
function wheelScrollsUp(e: WheelEvent, chat: HTMLElement | null): boolean {
  if (!chat || e.deltaY >= 0 || Math.abs(e.deltaY) < Math.abs(e.deltaX)) return false
  return !innerScrollsUp(e.target, chat)
}

/** Memoized: a pane re-renders on every frame its box moves (a panel drag, #126); its body
 *  only needs to when its own props change. */
export const ChatView = memo(ChatViewBody)

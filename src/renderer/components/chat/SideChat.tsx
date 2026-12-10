// A side chat (`/side`, "Ask in side chat"): a temporary chat docked on the right of a chat
// pane, with the pane's account, CLI, model and folder, seeded with the conversation so far.
// Its own short transcript and box; each answer can go into the main chat's box as a quote
// (Add to chat). Closing it ends its session; it is never saved.
import { sideAnswers } from '../../lib/side-answers'
import { memo, useCallback, useLayoutEffect, useMemo, useRef, useSyncExternalStore } from 'react'
import { AGENT_CLI_LABEL } from '@shared/agent-clis'
import { expandHome } from '@shared/paths'
import type { ChatImage } from '@shared/chat'
import { useActions, useApp, useServices } from '../../app/services'
import { accountById, findPane } from '../../app/store'
import { pendingApproval, type ChatItem } from '../../lib/chat-thread'
import { splitQuotes } from '../../lib/quotes'
import { formatDuration } from '../../lib/chat-steps'
import { IconClose, IconQuote, IconSideChat } from '../icons'
import { ProviderLogo } from '../ProviderLogo'
import { useTicker } from '../UsageView'
import { Composer } from './Composer'
import { CopyButton, Markdown } from './Markdown'
import { QuestionCard } from './QuestionCard'
import { ApprovalBar, ToolCard } from './ToolCard'

interface Props {
  /** The chat pane it is docked in. */
  paneId: string
  /** Its own chat session id (`<paneId>-side`). */
  sideId: string
  started: boolean
  error: string | null
  /** Text selected in the main chat to ask about: a quote in this box, once per id. */
  quote: { id: number; text: string } | null
  /** Add to chat: the answer as a quote in the main chat's box. */
  onAdd: (text: string) => void
}

const SideItem = memo(function SideItem({
  item,
  answer,
  streaming,
  live,
  cwd,
  home,
  onAdd
}: {
  item: ChatItem
  /** On an answer's last text part: the whole answer (Copy / Add to chat go there, once). */
  answer: string | undefined
  streaming: boolean
  live: boolean
  cwd: string
  home: string
  onAdd: (text: string) => void
}) {
  switch (item.kind) {
    case 'user': {
      const { quotes, rest } = splitQuotes(item.text)
      return (
        <div className="cmsg user sc-user">
          <div className="cmsg-col">
            {quotes.map((q, i) => (
              <div key={i} className="sc-quote" title={q}>
                <IconQuote small />
                <span>{q}</span>
              </div>
            ))}
            {rest.trim() || item.images ? (
              <div className="cmsg-bubble">
                {rest}
                {item.images ? (
                  <span className="cmsg-imgs">
                    {' '}
                    {item.images} image{item.images === 1 ? '' : 's'}
                  </span>
                ) : null}
              </div>
            ) : null}
          </div>
        </div>
      )
    }
    case 'assistant':
      return (
        <div className={`cmsg agent${streaming ? ' streaming' : ''}`}>
          <Markdown text={item.text} streaming={streaming} />
          {streaming || answer === undefined ? null : (
            <div className="cmsg-tools sc-tools">
              <CopyButton text={answer} label="Copy answer" />
              <button
                className="sc-add"
                title="Put this answer in the main chat's message box as a quote"
                onClick={() => onAdd(answer)}
              >
                <IconQuote small />
                Add to chat
              </button>
            </div>
          )}
        </div>
      )
    case 'tool':
      return <ToolCard item={item} live={live} cwd={cwd} home={home} dir="" />
    case 'notice':
      return item.level === 'divider' ? null : (
        <div className={`cnote ${item.level}`}>{item.text}</div>
      )
    case 'turn':
      return item.error ? <div className="cnote error">{item.error}</div> : null
    default:
      return null
  }
})

/** The side chat's working line: the same one the chat shows. */
function Working({ since, label }: { since: number | null; label: string }) {
  const now = useTicker(1000)
  const elapsed = since === null ? 0 : Math.max(0, now - since)
  return (
    <>
      <span className="cw-label">{label}</span>
      {elapsed >= 2000 ? <span className="cw-time">{formatDuration(elapsed)}</span> : null}
    </>
  )
}

function SideChatBody({ paneId, sideId, started, error, quote, onAdd }: Props) {
  const { chat } = useServices()
  const actions = useActions()
  const thread = useSyncExternalStore(
    useCallback((cb) => chat.subscribe(sideId, cb), [chat, sideId]),
    () => chat.thread(sideId)
  )
  const pane = useApp((s) => findPane(s.config, paneId)?.pane)
  const account = useApp((s) => accountById(s.config, pane?.accountId ?? null))
  const home = useApp((s) => s.info.homeDir)
  const scrollRef = useRef<HTMLDivElement>(null)
  // Follows its end while the reader is there.
  const stick = useRef(true)
  useLayoutEffect(() => {
    const el = scrollRef.current
    if (el && stick.current) el.scrollTop = el.scrollHeight
  }, [thread.items, thread.busy])
  const send = useCallback(
    (text: string, images: ChatImage[]) => {
      stick.current = true
      actions.sideChatSend(paneId, text, images)
    },
    [actions, paneId]
  )
  const stop = useCallback(() => actions.sideChatInterrupt(paneId), [actions, paneId])

  const cwd = expandHome(pane?.cwd ?? '', home)
  const cliLabel = account ? AGENT_CLI_LABEL[account.cli] : 'agent'
  const approval = thread.busy ? pendingApproval(thread) : null
  const last = thread.items[thread.items.length - 1]
  const streamingId = thread.busy && last?.kind === 'assistant' ? last.id : null
  const answers = useMemo(() => sideAnswers(thread.items, thread.busy), [thread.items, thread.busy])
  const working = thread.busy && !approval && !streamingId

  return (
    <aside className="sc-panel" aria-label="Side chat">
      <header className="sc-head">
        <IconSideChat small />
        <span className="sc-title">Side chat</span>
        <span className="sc-note">Not saved</span>
        <button
          className="md-copy sc-x"
          aria-label="Close side chat"
          title="Close the side chat (ends its session)"
          onClick={() => actions.closeSideChat(paneId)}
        >
          <IconClose small />
        </button>
      </header>
      <div
        className="sc-scroll"
        ref={scrollRef}
        onScroll={(e) => {
          const el = e.currentTarget
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40
        }}
      >
        <div className="sc-col">
          {thread.items.length === 0 && !thread.busy ? (
            <p className="sc-empty">
              Ask about this conversation without adding to it. Add to chat puts an answer in your
              message as a quote.
            </p>
          ) : null}
          {thread.items.map((it) =>
            it.kind === 'thinking' ? null : (
              <SideItem
                key={it.id}
                item={it}
                answer={answers.get(it.id)}
                streaming={it.id === streamingId}
                live={thread.busy}
                cwd={cwd}
                home={home}
                onAdd={onAdd}
              />
            )
          )}
          {working ? (
            <div className="chat-working" aria-live="polite">
              {account ? (
                <span className="cw-logo" aria-hidden="true">
                  <ProviderLogo cli={account.cli} size={15} fallbackName={account.name} />
                </span>
              ) : null}
              <Working
                since={thread.turnStartedAt}
                label={last?.kind === 'tool' || last?.kind === 'assistant' ? 'Working' : 'Thinking'}
              />
            </div>
          ) : null}
        </div>
      </div>
      <div className="sc-foot">
        {approval?.approval?.questions ? (
          <QuestionCard
            key={approval.approval.reqId}
            questions={approval.approval.questions}
            cli={account?.cli ?? null}
            onAnswer={(answers) =>
              actions.chatApprove(sideId, approval.approval!.reqId, 'allow', answers)
            }
            onSkip={() => actions.chatApprove(sideId, approval.approval!.reqId, 'deny')}
          />
        ) : approval?.approval ? (
          <ApprovalBar
            key={approval.approval.reqId}
            item={approval}
            onDecide={(d) => actions.chatApprove(sideId, approval.approval!.reqId, d)}
          />
        ) : null}
        {error ? (
          <div className="chat-bar err">
            <span>{error}</span>
            <button className="btn" onClick={() => void actions.openSideChat(paneId, '', null)}>
              Start again
            </button>
          </div>
        ) : null}
        <Composer
          placeholder={started ? `Ask ${cliLabel} on the side…` : 'Starting the side chat…'}
          ready={!error}
          busy={thread.busy}
          autoFocus
          meta={[]}
          quote={quote}
          onSend={send}
          onStop={stop}
        />
      </div>
    </aside>
  )
}

/** Memoized: the main chat streaming renders none of it. */
export const SideChat = memo(SideChatBody)

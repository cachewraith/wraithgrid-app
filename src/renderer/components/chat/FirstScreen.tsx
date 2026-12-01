import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
  type RefObject
} from 'react'
import { useShallow } from 'zustand/react/shallow'
import type { FolderFacts } from '@shared/ipc-contract'
import { AGENT_CLI_LABEL, type AgentCli } from '@shared/agent-clis'
import { baseName, contractHome, expandHome } from '@shared/paths'
import { liveWindow } from '@shared/usage'
import { useActions, useApp, usePref, useServices } from '../../app/services'
import { accountById, findPane } from '../../app/store'
import { nextAccount } from '../../lib/auto-switch'
import {
  COMMIT,
  NEW_PROJECT,
  REVIEW,
  STATUS_WORD,
  fileMention,
  isUnder,
  plusMinus,
  sameFolder,
  startersFor
} from '../../lib/first-screen'
import { joinPath, splitFolder } from '../../lib/folder-path'
import { ago } from '../../lib/time'
import { fmtUntil } from '../../lib/usage-format'
import { IconBranch, IconCommit, IconFile, IconFolder } from '../icons'
import { ProviderLogo } from '../ProviderLogo'
import { useNow } from '../ProjectView'
import { useTicker } from '../UsageView'
import type { ComposerHandle } from './Composer'

/** Repositories and files shown before Show all. */
const SHOWN = 4
const CHATS = 3
const FILES = 6

/**
 * The folder's git facts: undefined while read, null when there are none. Read when the screen
 * opens and when its pane is used again; nothing polls (#141).
 */
export function useFolderFacts(
  paneId: string,
  cwd: string,
  on: boolean,
  focused: boolean
): FolderFacts | null | undefined {
  const { api } = useServices()
  const [read, setRead] = useState<{ cwd: string; facts: FolderFacts | null } | null>(null)
  useEffect(() => {
    if (!on) return
    let live = true
    let tries = 0
    let timer = 0
    const ask = (): void => {
      void api.git
        .folder(paneId)
        .catch(() => null)
        .then((facts) => {
          if (!live) return
          // The move is saved a moment after it shows: this was still the old folder.
          if (facts?.path && !sameFolder(facts.path, cwd) && tries++ < 12)
            timer = window.setTimeout(ask, 250)
          else setRead({ cwd, facts: facts && facts.kind !== 'none' ? facts : null })
        })
    }
    ask()
    const onFocus = (): void => ask()
    window.addEventListener('focus', onFocus)
    return () => {
      live = false
      window.clearTimeout(timer)
      window.removeEventListener('focus', onFocus)
    }
  }, [api, paneId, cwd, on, focused])
  return read?.cwd === cwd ? read.facts : undefined
}

/** The line over the box: folder and branch; a folder the chat moved into goes back. */
export function FirstWhere({
  paneId,
  cwdLabel,
  branch,
  worktree
}: {
  paneId: string
  cwdLabel: string
  branch: string
  worktree: boolean
}) {
  const actions = useActions()
  // Where it moved from; after a restart, the project's own folder when that is above it.
  const from = useApp((s) => {
    const moved = s.chatFrom[paneId]
    if (moved) return moved
    const ws = findPane(s.config, paneId)?.ws
    const top = ws?.folder
      ? contractHome(expandHome(ws.folder, s.info.homeDir), s.info.homeDir)
      : ''
    return top && isUnder(cwdLabel, top) ? top : null
  })
  const { name, parent } = splitFolder(cwdLabel)
  const back = from !== null && !sameFolder(from, cwdLabel) ? from : null
  return (
    <div className="fs-where">
      <IconFolder small />
      <span className="fs-path" title={cwdLabel}>
        {back !== null ? (
          <button
            className="fs-dim"
            title={`Back to ${baseName(back)}`}
            onClick={() => actions.chatMove(paneId, back)}
          >
            <bdi>{baseName(back)}/</bdi>
          </button>
        ) : parent ? (
          <span className="fs-dim">
            <bdi>{parent.replace(/[\\/]?$/, parent.includes('\\') ? '\\' : '/')}</bdi>
          </span>
        ) : null}
        <span className="fs-leaf">{name}</span>
      </span>
      {branch || worktree ? (
        <span className="fs-br">
          <IconBranch small />
          <span className="ell">
            {worktree ? `new worktree from ${branch || 'this commit'}` : branch}
          </span>
        </span>
      ) : null}
    </div>
  )
}

function Group({
  head,
  side,
  children
}: {
  head?: ReactNode
  side?: ReactNode
  children: ReactNode
}) {
  return (
    <div className="fs-grp">
      {head ? (
        <div className="fs-gh">
          <span>{head}</span>
          <span className="fs-sp" />
          {side}
        </div>
      ) : null}
      {children}
    </div>
  )
}

function Row({
  icon,
  name,
  mono,
  detail,
  end,
  go,
  when,
  className,
  label,
  onClick
}: {
  icon: ReactNode
  name: string
  mono?: boolean
  detail?: string
  end?: ReactNode
  /** What Enter does, shown on hover and focus. */
  go: string
  when?: string
  className?: string
  label?: string
  onClick: () => void
}) {
  return (
    <button
      className={`fs-r${className ? ` ${className}` : ''}`}
      aria-label={label ?? `${name}. ${go}`}
      onClick={onClick}
    >
      <span className="fs-ic">{icon}</span>
      <span className="fs-m">
        <span className={`fs-n ell${mono ? ' mono' : ''}`}>{name}</span>
        {detail ? <span className="fs-d ell">{detail}</span> : null}
      </span>
      <span className="fs-e">
        <span className="fs-go">{go}</span>
        {end}
      </span>
      <span className="fs-w">{when}</span>
    </button>
  )
}

function Lines({ f }: { f: { added: number; removed: number } }) {
  const { add, del } = plusMinus(f)
  return (
    <>
      {add ? <span className="fs-add">{add}</span> : null}
      {del ? <span className="fs-del">{del}</span> : null}
    </>
  )
}

/** In a low pane the list gives way from its end, whole rows at a time; the box never does. */
function useFit(ref: RefObject<HTMLDivElement | null>, key: unknown): void {
  useLayoutEffect(() => {
    const list = ref.current
    const chat = list?.closest<HTMLElement>('.chat')
    if (!list || !chat) return
    const fit = (): void => {
      const height = chat.clientHeight
      if (!height) return
      list.querySelectorAll<HTMLElement>('[data-cut]').forEach((el) => {
        el.hidden = false
        delete el.dataset.cut
      })
      chat.classList.toggle('low', height < 620)
      if (height >= 620) return
      const over = (): boolean => list.scrollHeight > list.clientHeight + 1
      const cut = (el: HTMLElement): void => {
        el.hidden = true
        el.dataset.cut = ''
      }
      for (const g of [...list.querySelectorAll<HTMLElement>(':scope > *')].reverse()) {
        if (!over()) return
        const rows = [...g.querySelectorAll<HTMLElement>('.fs-r')]
        while (over() && rows.length) cut(rows.pop()!)
        if (over() || !g.querySelector('.fs-r:not([hidden])')) cut(g)
      }
    }
    fit()
    const ro = new ResizeObserver(fit)
    ro.observe(chat)
    const foot = chat.querySelector('.chat-foot')
    if (foot) ro.observe(foot)
    return () => ro.disconnect()
  }, [ref, key])
}

export interface FirstProps {
  paneId: string
  cwdAbs: string
  cli: AgentCli | null
  facts: FolderFacts | null | undefined
  box: RefObject<ComposerHandle | null>
  hasDraft: boolean
  worktree: boolean
  making: boolean
  error: string | null
  onWorktree: (on: boolean) => void
}

/** The rows under (in a low pane: over) the box. Nothing here ever sends a message. */
export function FirstRows({
  paneId,
  cwdAbs,
  cli,
  facts,
  box,
  hasDraft,
  worktree,
  making,
  error,
  onWorktree
}: FirstProps) {
  const actions = useActions()
  const ref = useRef<HTMLDivElement>(null)
  const now = useNow()
  const pane = useApp((s) => findPane(s.config, paneId)?.pane)
  const ws = useApp((s) => findPane(s.config, paneId)?.ws)
  const home = useApp((s) => s.info.homeDir)
  const exit = useApp((s) => s.runtime[paneId]?.exit ?? null)
  const [all, setAll] = useState(false)
  const [allFiles, setAllFiles] = useState(false)
  const remote = !!ws?.machineId
  // Other agents at work in this very folder.
  const others = useApp(
    useShallow((s) =>
      s.config.workspaces.flatMap((w) =>
        w.machineId || remote
          ? []
          : w.panes.filter(
              (p) =>
                p.id !== paneId &&
                !p.shell &&
                p.view !== 'preview' &&
                ['running', 'background', 'approval'].includes(s.runtime[p.id]?.status ?? '') &&
                sameFolder(expandHome(p.cwd, s.info.homeDir), cwdAbs)
            )
      )
    )
  )
  const accounts = useApp((s) => s.config.accounts)
  const activeAt = useApp(useShallow((s) => others.map((p) => s.runtime[p.id]?.activeAt ?? null)))
  const add = (text: string): void => box.current?.add(text)
  const logo = (accountId: string | null): ReactNode => {
    const a = accounts.find((x) => x.id === accountId)
    return a ? <ProviderLogo cli={a.cli} fallbackName={a.name} size={15} /> : <IconFolder small />
  }
  const earlier = (ws?.history ?? [])
    .filter((h) => !h.pane.shell && sameFolder(expandHome(h.pane.cwd, home), cwdAbs))
    .slice(0, CHATS)
  const key = [facts, all, allFiles, others.length, earlier.length, worktree, error, exit, making]
  useFit(ref, key.map((k) => (typeof k === 'object' ? (k ? 1 : 0) : k)).join())

  if (!pane || !ws) return null
  const starters = startersFor(facts ?? null)
  const starting = facts === undefined && !remote

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    const rows = [
      ...e.currentTarget.querySelectorAll<HTMLElement>('.fs-r, .fs-tb, .fs-start button')
    ].filter((x) => x.offsetParent && !(x as HTMLButtonElement).disabled)
    const at = rows.indexOf(e.target as HTMLElement)
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const to = at + (e.key === 'ArrowDown' ? 1 : -1)
      if (to < 0) box.current?.focus()
      else rows[Math.min(to, rows.length - 1)]?.focus()
    } else if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      box.current?.focus()
    } else if (
      e.key.length === 1 &&
      e.key !== ' ' &&
      !e.ctrlKey &&
      !e.metaKey &&
      !e.altKey &&
      !e.nativeEvent.isComposing
    )
      // The letter lands in the box.
      box.current?.focus()
  }

  const repos = facts?.kind === 'folder' ? facts.repos : []
  const files = facts?.kind === 'repo' ? facts.files : []
  const rename = (
    <>
      Not committed
      <Lines f={{ added: facts?.added ?? 0, removed: facts?.removed ?? 0 }} />
    </>
  )

  return (
    <div className="fs-rows" ref={ref} onKeyDown={onKeyDown} aria-busy={starting || undefined}>
      <Says
        paneId={paneId}
        cli={cli}
        box={box}
        hasDraft={hasDraft}
        worktree={worktree}
        making={making}
        error={error}
        branch={facts?.branch ?? null}
        other={others[0]?.title ?? null}
        onWorktree={onWorktree}
      />
      {others.length && !worktree && !making ? (
        <Group head="Working in this folder now">
          {others.slice(0, CHATS).map((p, i) => (
            <Row
              key={p.id}
              className="busy"
              icon={logo(p.accountId)}
              name={p.title}
              go="Open"
              end={<span className="sch-st working">working</span>}
              when={activeAt[i] ? ago(activeAt[i], now) : ''}
              onClick={() => actions.revealPane(p.id)}
            />
          ))}
          <div className="fs-say in">
            <span className="fs-t">
              {others.length > 1 ? 'These chats' : 'Both chats'} would edit the same files.
            </span>
            {facts?.kind === 'repo' && facts.commits.length ? (
              <button className="fs-tb" onClick={() => onWorktree(true)}>
                Use a separate worktree
              </button>
            ) : null}
          </div>
        </Group>
      ) : null}
      {starting ? (
        <Group head={<span className="fs-pend" style={{ width: 150 }} />}>
          {[46, 78, 62, 70].map((w) => (
            <div key={w} className="fs-r" aria-hidden="true">
              <span className="fs-ic">
                <IconFolder small />
              </span>
              <span className="fs-m">
                <span className="fs-pend" style={{ width: `${w}%` }} />
              </span>
              <span />
              <span className="fs-pend" style={{ width: 20 }} />
            </div>
          ))}
        </Group>
      ) : null}
      {repos.length ? (
        <Group
          head={`${repos.length} ${repos.length === 1 ? 'repository' : 'repositories'} in this folder`}
          side={
            repos.length > SHOWN && !all ? (
              <button onClick={() => setAll(true)}>Show all</button>
            ) : null
          }
        >
          {(all ? repos : repos.slice(0, SHOWN)).map((r) => (
            <Row
              key={r.name}
              className="repo"
              icon={<IconFolder small />}
              name={r.name}
              detail={r.changed ? (r.branch ?? 'detached') : r.subject}
              go="Work here"
              end={
                r.changed ? (
                  <span>
                    {r.changed} {r.changed === 1 ? 'file' : 'files'}
                    <Lines f={r} />
                  </span>
                ) : null
              }
              when={r.time ? ago(r.time, now) : ''}
              onClick={() => {
                if (actions.chatMove(paneId, joinPath(pane.cwd, r.name))) box.current?.focus()
              }}
            />
          ))}
        </Group>
      ) : null}
      {files.length ? (
        <Group
          head={rename}
          side={
            <>
              {files.length > FILES && !allFiles ? (
                <button onClick={() => setAllFiles(true)}>
                  Show all {facts!.changed > files.length ? `first ${files.length}` : files.length}
                </button>
              ) : null}
              <button onClick={() => add(REVIEW)}>Review</button>
              <button onClick={() => add(COMMIT)}>Commit</button>
            </>
          }
        >
          {(allFiles ? files : files.slice(0, FILES)).map((f) => (
            <Row
              key={f.path}
              icon={
                <span className="fs-let" title={STATUS_WORD[f.status] ?? 'Changed'}>
                  {f.status}
                </span>
              }
              name={f.path}
              label={`${f.path}, ${STATUS_WORD[f.status] ?? 'changed'}. Add to message`}
              mono
              go="Add to message"
              end={
                <span>
                  <Lines f={f} />
                </span>
              }
              onClick={() => add(fileMention(f.path))}
            />
          ))}
        </Group>
      ) : null}
      {facts?.kind === 'repo' && facts.commits.length ? (
        <Group head="Latest commits">
          {(files.length ? facts.commits.slice(0, 2) : facts.commits).map((c) => (
            <Row
              key={c.sha}
              icon={<IconCommit small />}
              name={c.subject}
              go="Add to message"
              end={<span className="mono">{c.sha}</span>}
              when={c.time ? ago(c.time, now) : ''}
              // Its id only: a subject is text from others and never goes into a prompt.
              onClick={() => add(`${c.sha} `)}
            />
          ))}
        </Group>
      ) : null}
      {facts?.kind === 'empty' ? (
        <Group head="This folder is empty">
          <Row
            icon={<IconFile small />}
            name="Set up a new project"
            detail="Say what it should do; the stack is picked with you"
            go="Add to message"
            onClick={() => add(NEW_PROJECT)}
          />
          <Row
            icon={<IconBranch small />}
            name="Clone a repository…"
            detail="As a project of its own"
            go="Open"
            onClick={() =>
              actions.openModal({ kind: 'newProject', git: { repo: '', branch: null, prompt: '' } })
            }
          />
          <ChooseFolder paneId={paneId} box={box} />
        </Group>
      ) : null}
      {earlier.length ? (
        <Group
          head="Earlier chats here"
          side={<button onClick={() => actions.openProject(ws.id)}>All chats</button>}
        >
          {earlier.map((h) => (
            <Row
              key={h.pane.id}
              icon={logo(h.pane.accountId)}
              name={h.pane.title}
              go="Reopen"
              when={ago(h.closedAt, now)}
              onClick={() => actions.reopenChat(ws.id, h.pane.id)}
            />
          ))}
        </Group>
      ) : null}
      {starters.length && !starting ? (
        <div className="fs-grp fs-starters">
          <div className="fs-start" role="group" aria-label="Start with">
            {starters.map((s) => (
              <button key={s.label} title={s.text} onClick={() => add(s.text)}>
                {s.label}
              </button>
            ))}
          </div>
        </div>
      ) : null}
    </div>
  )
}

function ChooseFolder({ paneId, box }: { paneId: string; box: RefObject<ComposerHandle | null> }) {
  const { api } = useServices()
  const actions = useActions()
  const cwd = useApp((s) => findPane(s.config, paneId)?.pane.cwd ?? '')
  return (
    <Row
      icon={<IconFolder small />}
      name="Choose another folder…"
      go="Open"
      onClick={() => {
        void api.dialog.pickFolder(cwd).then((dir) => {
          if (dir && actions.chatMove(paneId, dir)) box.current?.focus()
        })
      }}
    />
  )
}

/** A sentence over the rows when something needs saying first: what is wrong and the way on. */
function Says({
  paneId,
  cli,
  box,
  hasDraft,
  worktree,
  making,
  error,
  branch,
  other,
  onWorktree
}: {
  paneId: string
  cli: AgentCli | null
  box: RefObject<ComposerHandle | null>
  hasDraft: boolean
  worktree: boolean
  making: boolean
  error: string | null
  branch: string | null
  other: string | null
  onWorktree: (on: boolean) => void
}) {
  const actions = useActions()
  const exit = useApp((s) => s.runtime[paneId]?.exit ?? null)
  const account = useApp((s) => {
    const id = findPane(s.config, paneId)?.pane.accountId ?? null
    return accountById(s.config, id)
  })
  const accounts = useApp((s) => s.config.accounts)
  const limits = useApp((s) => s.usage.limits)
  const at = useApp((s) => s.config.settings.autoSwitchAt)
  const order = usePref('switchOrder')
  const now = useTicker(30_000)
  const [refused, setRefused] = useState<string | null>(null)
  const name = cli ? AGENT_CLI_LABEL[cli] : 'The agent'

  if (exit?.spawnError)
    return (
      <div className="fs-say err" role="alert">
        <span className="fs-t">
          <em>{name} did not start</em>
          <small>
            {exit.message ?? 'It could not be started on this computer.'} What you type here is
            kept.
          </small>
        </span>
        <span className="fs-acts">
          <button className="fs-tb" onClick={() => actions.openSettings('clis')}>
            Choose its path…
          </button>
          <button className="fs-tb solid" onClick={() => actions.chatRetry(paneId)}>
            Try again
          </button>
        </span>
      </div>
    )
  if (making)
    return (
      <div className="fs-say" role="status">
        <span className="fs-t">
          Making the worktree…
          <small>Your message is sent as soon as its agent runs.</small>
        </span>
      </div>
    )
  const lim = account ? limits[account.id] : undefined
  const full = [
    { word: '5-hour', w: liveWindow(lim?.fiveHour ?? null, now) },
    { word: 'weekly', w: liveWindow(lim?.sevenDay ?? null, now) }
  ].filter((x) => x.w && x.w.utilization >= 1)
  // The later one, when both are used up.
  const out = full.sort((a, b) => b.w!.resetsAt - a.w!.resetsAt)[0]
  if (account && out?.w) {
    const to = nextAccount(accounts, account, limits, now, at, order)
    const toPct = to
      ? Math.max(
          liveWindow(limits[to.id]?.fiveHour ?? null, now)?.utilization ?? 0,
          liveWindow(limits[to.id]?.sevenDay ?? null, now)?.utilization ?? 0
        )
      : 0
    const back = new Date(out.w.resetsAt)
    const clock = back.toLocaleTimeString(undefined, {
      hour: '2-digit',
      minute: '2-digit',
      hourCycle: 'h23'
    })
    const day =
      back.toDateString() === new Date(now).toDateString()
        ? clock
        : `${back.toLocaleDateString(undefined, { weekday: 'short' })} ${clock}`
    return (
      <div className="fs-say warn" role="status">
        <span className="fs-t">
          <em>
            {account.name} has used its {out.word} limit
          </em>
          <small>
            Back at {day}, in {fmtUntil(out.w.resetsAt, now)}.
            {to ? ` ${to.name} has ${Math.max(0, Math.round((1 - toPct) * 100))}% left.` : ''}
            {refused ? ` ${refused}` : ''}
          </small>
        </span>
        <span className="fs-acts">
          <button
            className="fs-tb"
            disabled={!hasDraft}
            title={hasDraft ? undefined : 'Write the message first'}
            onClick={() => box.current?.queue('reset')}
          >
            Send at {day}
          </button>
          {to ? (
            <button
              className="fs-tb solid"
              onClick={() => void actions.chatSwitchAccount(paneId, to.id).then(setRefused)}
            >
              Use {to.name}
            </button>
          ) : null}
        </span>
      </div>
    )
  }
  if (worktree)
    return (
      <div className="fs-say">
        <span className="fs-t">
          This chat gets its own worktree
          <small>
            Made from {branch ?? 'this commit'} when you send.
            {other ? ` ${other} keeps working in the folder itself.` : ''}
            {error ? ` ${error}` : ''}
          </small>
        </span>
        <button className="fs-tb" onClick={() => onWorktree(false)}>
          Undo
        </button>
      </div>
    )
  return null
}

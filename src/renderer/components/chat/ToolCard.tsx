import { memo, useState, type ReactNode } from 'react'
import type { ApprovalDecision, ToolKind, ToolPreview } from '@shared/chat'
import { usePref } from '../../app/services'
import { plainFirstLine } from '../../lib/markdown'
import {
  SHOW_TIME_MS,
  editCounts,
  failure,
  formatDuration,
  splitCd,
  stepMs,
  stepState,
  stepTextOf,
  type StepState,
  type ToolItem
} from '../../lib/chat-steps'
import { useTicker } from '../UsageView'
import { isPlanTool } from '../../lib/chat-plan'
import { CopyButton, Markdown } from './Markdown'
import {
  IconCheck,
  IconChevron,
  IconFile,
  IconGlobe,
  IconList,
  IconRename,
  IconSearch,
  IconSparkle,
  IconTerminal,
  IconTool
} from '../icons'

export const KIND_ICON: Record<ToolKind, (p: { small?: boolean }) => ReactNode> = {
  shell: IconTerminal,
  edit: IconRename,
  read: IconFile,
  search: IconSearch,
  web: IconGlobe,
  agent: IconSparkle,
  todo: IconList,
  other: IconTool
}

/** A tool's name as a verb phrase while it runs and once it has. */
const KIND_LABEL: Record<ToolKind, string> = {
  shell: 'Ran',
  edit: 'Edited',
  read: 'Read',
  search: 'Searched',
  web: 'Fetched',
  agent: 'Agent',
  todo: 'Tasks',
  other: 'Used'
}

/** Asked about and not answered yet: it hasn't happened. */
const KIND_WAITING: Record<ToolKind, string> = {
  shell: 'Run',
  edit: 'Edit',
  read: 'Read',
  search: 'Search',
  web: 'Fetch',
  agent: 'Agent',
  todo: 'Tasks',
  other: 'Use'
}

/** While it runs: the word with light passing over it, no spinner (#175). */
const KIND_RUNNING: Record<ToolKind, string> = {
  shell: 'Running',
  edit: 'Editing',
  read: 'Reading',
  search: 'Searching',
  web: 'Fetching',
  agent: 'Agent',
  todo: 'Tasks',
  other: 'Using'
}

/** A step's first word as its row says it: "Failed", "Run", "Running" or "Ran". */
export function stepVerb(kind: ToolKind, state: StepState): string {
  if (state === 'error') return 'Failed'
  return (state === 'running' ? KIND_RUNNING : state === 'waiting' ? KIND_WAITING : KIND_LABEL)[
    kind
  ]
}

export function Preview({ preview, live = false }: { preview: ToolPreview; live?: boolean }) {
  switch (preview.type) {
    case 'code':
      return <pre className="ct-code">{preview.text}</pre>
    case 'diff': {
      const del = preview.before ? preview.before.split('\n') : []
      const add = preview.after ? preview.after.split('\n') : []
      return (
        <pre className="ct-diff">
          {del.map((l, i) => (
            <div key={`d${i}`} className="del">
              <span>-</span>
              {l}
            </div>
          ))}
          {add.map((l, i) => (
            <div key={`a${i}`} className="add">
              <span>+</span>
              {l}
            </div>
          ))}
        </pre>
      )
    }
    case 'todos':
      return (
        <ul className="ct-todos">
          {preview.items.map((t, i) => (
            <li key={i} className={t.status}>
              <span className="md-box">{t.status === 'done' ? <IconCheck small /> : null}</span>
              <span className={t.status === 'active' && live ? 'sweep' : undefined}>{t.text}</span>
            </li>
          ))}
        </ul>
      )
  }
}

/** How long a step has been running, once that is worth saying. */
function StepClock({ since }: { since: number }) {
  const now = useTicker(1000)
  const ms = now - since
  return ms >= SHOW_TIME_MS ? <span className="ct-time">{formatDuration(ms)}</span> : null
}

/** One tool call: a line that opens to its input and output (#181). */
export const ToolCard = memo(function ToolCard({
  item,
  live,
  cwd,
  home,
  dir
}: {
  item: ToolItem
  /** The turn is still running, so a tool without output is still working. */
  live: boolean
  /** The pane's folder: paths inside it are shown relative. */
  cwd: string
  home: string
  /** Where it ran, when the row before it ran elsewhere. */
  dir: string
}) {
  const openByDefault = usePref('toolView') === 'open'
  const [open, setOpen] = useState(item.toolKind === 'todo' || openByDefault)
  // Input and output are drawn when it opens, and stay for the closing animation (#178).
  const [drawn, setDrawn] = useState(open)
  if (open && !drawn) setDrawn(true)
  const state = stepState(item, live)
  const running = state === 'running'
  const hasBody = !!item.preview || !!item.output || !!item.result
  // Claude's questions (#127): one quiet line; the questions themselves are in the card below.
  const asked = item.approval?.questions?.length ?? 0
  if (asked) {
    const word =
      state === 'waiting'
        ? 'waiting for you'
        : item.approval!.decided === 'allow'
          ? 'answered'
          : item.approval!.decided === 'deny'
            ? 'skipped'
            : ''
    return (
      <div className={`ct ct-ask ct-${state}`}>
        <div className="ct-h">
          <span className="ct-q">
            Claude {state === 'waiting' ? 'asks' : 'asked'} {asked}{' '}
            {asked === 1 ? 'question' : 'questions'}
          </span>
          <span className="ct-sub" />
          <span className="ct-state">{word}</span>
        </div>
      </div>
    )
  }
  const { text, full } = stepTextOf(item, cwd, home)
  // While a described command runs, the command itself under its words (#191). No CLI streams
  // a tool's output, so this is the line there is.
  const cmd = running && item.toolKind === 'shell' ? (splitCd(full)?.rest ?? full) : ''
  const liveLine = cmd.trimStart().split(/\r?\n/, 1)[0] ?? ''
  const tail = liveLine && liveLine !== text ? liveLine : ''
  const counts = editCounts(item)
  const failed = state === 'error' ? failure(item) : null
  const ms = state === 'done' || state === 'error' ? stepMs(item) : 0
  // A task list's own answer says nothing the list doesn't.
  const output = item.toolKind === 'todo' && !item.isError ? null : item.output
  const copy = [
    item.toolKind === 'shell' && item.preview?.type === 'code' ? item.preview.text : '',
    output ?? ''
  ]
    .filter(Boolean)
    .join('\n')
  return (
    <div className={`ct ct-${state}${open ? ' open' : ''}`}>
      <button
        className="ct-h"
        title={full}
        onClick={() => hasBody && setOpen(!open)}
        aria-expanded={hasBody ? open : undefined}
        disabled={!hasBody}
      >
        <span className={`ct-name${running ? ' sweep' : ''}`}>
          {stepVerb(item.toolKind, state)}
        </span>
        <span className="ct-what">
          <span className={`ct-sub${item.toolKind === 'todo' ? ' ui' : ''}`}>{text}</span>
          {dir ? <span className="ct-dir">in {dir}</span> : null}
          {counts ? (
            <span className="ct-dif">
              {counts.add ? <b>+{counts.add}</b> : null}
              {counts.del ? <i>−{counts.del}</i> : null}
            </span>
          ) : null}
        </span>
        {failed ? <span className="ct-state">{failed.label}</span> : null}
        {state === 'waiting' ? <span className="ct-state">Needs approval</span> : null}
        {state === 'stopped' || state === 'denied' ? (
          <span className="ct-state">{state}</span>
        ) : null}
        {running && item.at !== undefined ? <StepClock since={item.at} /> : null}
        {ms >= SHOW_TIME_MS ? <span className="ct-time">{formatDuration(ms)}</span> : null}
        {hasBody ? <IconChevron small className="ct-chev" /> : <span className="ct-nochev" />}
      </button>
      {tail && !open ? (
        <div className="ct-live" title={full}>
          $ {tail}
        </div>
      ) : null}
      {failed?.why && !open ? <div className="ct-why">{failed.why}</div> : null}
      {item.result && !open ? (
        <button
          className={`ct-res${item.result.ok ? '' : ' err'}`}
          tabIndex={-1}
          aria-hidden="true"
          onClick={() => setOpen(true)}
        >
          {plainFirstLine(item.result.text)}
        </button>
      ) : null}
      <div
        className="ct-body"
        onTransitionEnd={(e) => {
          if (!open && e.target === e.currentTarget) setDrawn(false)
        }}
      >
        {drawn ? (
          <div className="ct-inner">
            {item.preview?.type === 'todos' ? <Preview preview={item.preview} live={live} /> : null}
            {(item.preview && item.preview.type !== 'todos') || output || item.result ? (
              <div className={`ct-det${item.preview?.type === 'todos' ? ' todo' : ''}`}>
                {item.preview && item.preview.type !== 'todos' ? (
                  <Preview preview={item.preview} live={live} />
                ) : null}
                {output ? (
                  <pre className={`ct-out${item.isError ? ' err' : ''}`}>{output}</pre>
                ) : null}
                {item.result ? (
                  <div className={`ct-md${item.result.ok ? '' : ' err'}`}>
                    <Markdown text={item.result.text} />
                  </div>
                ) : null}
                {copy ? <CopyButton text={copy} label="Copy step" /> : null}
              </div>
            ) : null}
          </div>
        ) : null}
      </div>
    </div>
  )
})

/** The question above the composer while the agent waits to run a tool. */
export function ApprovalBar({
  item,
  onDecide
}: {
  item: ToolItem
  onDecide: (decision: ApprovalDecision) => void
}) {
  const Icon = KIND_ICON[item.toolKind]
  // A proposed plan: the plan card above shows it; approving it leaves plan mode.
  if (isPlanTool(item.name))
    return (
      <div className="ca" role="alertdialog" aria-label="Approve the plan?">
        <div className="ca-q">
          <span className="ca-ic">
            <IconList small />
          </span>
          <span>
            Approve the <strong>plan</strong>?
          </span>
          <span className="ca-sub" title="It leaves plan mode and starts on it.">
            It leaves plan mode and starts on it.
          </span>
        </div>
        <div className="ca-btns">
          <button className="btn pri" onClick={() => onDecide('allow')}>
            Approve
          </button>
          {item.approval?.canAlways ? (
            <button
              className="btn"
              title="Approve, and remember it the way the agent suggests (e.g. accept edits for this session)"
              onClick={() => onDecide('always')}
            >
              Always allow
            </button>
          ) : null}
          <button className="btn gh ca-deny" onClick={() => onDecide('deny')}>
            Keep planning
          </button>
        </div>
      </div>
    )
  return (
    <div className="ca" role="alertdialog" aria-label={`Allow ${item.name}?`}>
      <div className="ca-q">
        <span className="ca-ic">
          <Icon small />
        </span>
        <span>
          Allow <strong>{item.name}</strong>?
        </span>
        <span className="ca-sub" title={item.subtitle}>
          {item.subtitle}
        </span>
      </div>
      {item.preview && item.preview.type !== 'todos' ? (
        <div className="ca-preview">
          <Preview preview={item.preview} />
        </div>
      ) : null}
      <div className="ca-btns">
        <button className="btn pri" onClick={() => onDecide('allow')}>
          Allow
        </button>
        {item.approval?.canAlways ? (
          <button
            className="btn"
            title="Allow, and remember it the way the agent suggests (e.g. accept edits for this session)"
            onClick={() => onDecide('always')}
          >
            Always allow
          </button>
        ) : null}
        <button className="btn gh ca-deny" onClick={() => onDecide('deny')}>
          Deny
        </button>
      </div>
    </div>
  )
}

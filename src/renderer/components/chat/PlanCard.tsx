import { memo, useState } from 'react'
import { useServices } from '../../app/services'
import { findPane } from '../../app/store'
import { planFileName, planIsLong } from '../../lib/chat-plan'
import { stepState, type ToolItem } from '../../lib/chat-steps'
import { IconImport } from '../icons'
import { CopyButton, Markdown } from './Markdown'

/** Saves the plan as a .md file through a download link. */
function download(text: string, name: string): void {
  const url = URL.createObjectURL(new Blob([text], { type: 'text/markdown;charset=utf-8' }))
  const a = document.createElement('a')
  a.href = url
  a.download = name
  a.style.display = 'none'
  document.body.append(a)
  a.click()
  a.remove()
  window.setTimeout(() => URL.revokeObjectURL(url), 1000)
}

/**
 * A proposed plan (claude's ExitPlanMode) as its markdown rather than a tool line, folded to its
 * first lines when long. Approving it is still the approval bar above the box.
 */
export const PlanCard = memo(function PlanCard({
  paneId,
  item,
  plan,
  live
}: {
  paneId: string
  item: ToolItem
  plan: string
  live: boolean
}) {
  const { store } = useServices()
  const long = planIsLong(plan)
  const [open, setOpen] = useState(false)
  const state = stepState(item, live)
  const said =
    state === 'waiting'
      ? 'Waiting for approval'
      : state === 'denied'
        ? 'Kept planning'
        : state === 'done'
          ? 'Approved'
          : state === 'error'
            ? 'Not approved'
            : ''
  const save = (): void => {
    // Read when clicked: the title is not worth a re-render of the card.
    const title = findPane(store.getState().config, paneId)?.pane.title ?? ''
    download(plan, planFileName(title))
  }
  return (
    <div className={`cplan cplan-${state}${long && !open ? ' folded' : ''}`}>
      <div className="cplan-h">
        <span className="cplan-t">Proposed plan</span>
        {said ? <span className="cplan-s">{said}</span> : null}
        <span className="cplan-sp" />
        <CopyButton text={plan} label="Copy plan" />
        <button className="md-copy" aria-label="Download plan" title="Download .md" onClick={save}>
          <IconImport small />
        </button>
      </div>
      <div className="cplan-b">
        <Markdown text={plan} />
      </div>
      {long ? (
        <button className="cplan-more" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Show less' : 'Show full plan'}
        </button>
      ) : null}
    </div>
  )
})

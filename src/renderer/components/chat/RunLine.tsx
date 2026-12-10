import { memo } from 'react'
import { formatDuration, type RunHead } from '../../lib/chat-steps'
import { IconChevron } from '../icons'

/** A run of steps as one line (#181): what it did, opening to the steps; a hollow node on the run's timeline (#191). */
export const RunLine = memo(function RunLine({
  run,
  label,
  failed,
  ms,
  open,
  down,
  onToggle
}: RunHead & { run: string; onToggle: (run: string) => void }) {
  return (
    <div className={`chat-it run-line${down ? ' sp-down' : ''}`}>
      <button className="ct-run" aria-expanded={open} onClick={() => onToggle(run)}>
        <IconChevron small className="ct-chev" />
        <span className="ct-sum" title={failed ? `${label}, ${failed}` : label}>
          {label}
          {failed ? (
            <>
              , <em>{failed}</em>
            </>
          ) : null}
        </span>
        {ms ? <span className="ct-time">{formatDuration(ms)}</span> : null}
      </button>
    </div>
  )
})

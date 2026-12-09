import { memo, useState } from 'react'
import { useActions } from '../../app/services'
import type { TurnEdits } from '../../lib/turn-edits'
import { IconChevron } from '../icons'

/**
 * Under a finished turn that edited files: "3 files changed +12 −4", opening to the files.
 * A file or "View diff" opens the Changes panel for this chat's folder (the panel has no
 * per-file selection to open at).
 */
export const TurnFiles = memo(function TurnFiles({
  paneId,
  edits
}: {
  paneId: string
  edits: TurnEdits
}) {
  const actions = useActions()
  const [open, setOpen] = useState(false)
  const n = edits.files.length
  const showDiff = (): void => {
    actions.focusPane(paneId)
    actions.toggleDiff(true)
  }
  return (
    <div className={`cfiles${open ? ' open' : ''}`}>
      <div className="cfiles-h">
        <button className="cfiles-sum" aria-expanded={open} onClick={() => setOpen(!open)}>
          <IconChevron small className="ct-chev" />
          <span>
            {n} {n === 1 ? 'file' : 'files'} changed
          </span>
          {edits.add || edits.del ? (
            <span className="cfiles-n">
              <b>+{edits.add}</b> <i>−{edits.del}</i>
            </span>
          ) : null}
        </button>
        <button className="cfiles-go" onClick={showDiff}>
          View diff
        </button>
      </div>
      {open ? (
        <ul className="cfiles-list">
          {edits.files.map((f) => (
            <li key={f.path}>
              <button className="cfiles-f" title={`${f.path}: show in Changes`} onClick={showDiff}>
                <span className="cfiles-p">{f.path}</span>
                {f.counted && (f.add || f.del) ? (
                  <span className="cfiles-n">
                    {f.add ? <b>+{f.add}</b> : null} {f.del ? <i>−{f.del}</i> : null}
                  </span>
                ) : null}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  )
})

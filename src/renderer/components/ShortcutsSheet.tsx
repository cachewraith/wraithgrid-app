import { useMemo } from 'react'
import { SHORTCUT_IDS } from '@shared/types'
import { useActions, useApp } from '../app/services'
import {
  SHORTCUT_GROUP,
  SHORTCUT_GROUPS,
  SHORTCUT_LABEL,
  WHEN_LABEL,
  bindingKeys,
  buildKeymap,
  fixedRows
} from '../app/shortcuts'
import { Dialog } from './Dialog'
import { IconClose } from './icons'

/** The keymap as it is now (commands with a key, then the fixed ones), by group. */
export function ShortcutsSheet() {
  const actions = useActions()
  const saved = useApp((s) => s.config.settings.shortcuts)
  const map = useMemo(() => buildKeymap(saved), [saved])
  const fixed = fixedRows()
  return (
    <Dialog onClose={actions.closeModal} className="w4" labelledBy="sc-t">
      <div className="dlg-hd">
        <h2 id="sc-t">Keyboard shortcuts</h2>
        <button
          className="icon-btn"
          aria-label="Close (Esc)"
          title="Close (Esc)"
          onClick={actions.closeModal}
        >
          <IconClose />
        </button>
      </div>
      <div className="dlg-bd" style={{ gap: 0 }}>
        {SHORTCUT_GROUPS.map((group) => {
          const rows = [
            ...SHORTCUT_IDS.filter((id) => SHORTCUT_GROUP[id] === group && map[id].chord).map(
              (id) => ({
                label: SHORTCUT_LABEL[id],
                where: map[id].when === 'always' ? null : WHEN_LABEL[map[id].when].toLowerCase(),
                keys: bindingKeys(map[id].chord!)
              })
            ),
            ...fixed
              .filter((r) => r.group === group)
              .map((r) => ({ label: r.label, where: null, keys: r.keys }))
          ]
          if (!rows.length) return null
          return (
            <section key={group} className="scl" aria-label={group}>
              <h3 className="km-h">{group}</h3>
              {rows.map((r) => (
                <div key={r.label} className="sc-row">
                  <span>
                    {r.label}
                    {r.where ? <span className="hint"> · {r.where}</span> : null}
                  </span>
                  <span className="keys">
                    {r.keys.map((k, i) =>
                      k === '…' || k === '/' ? <span key={i}>{k}</span> : <kbd key={i}>{k}</kbd>
                    )}
                  </span>
                </div>
              ))}
            </section>
          )
        })}
      </div>
      <div className="dlg-ft">
        <span className="hint">Change them in Settings → Keyboard.</span>
        <button className="btn" onClick={actions.closeModal} data-autofocus>
          Done
        </button>
      </div>
    </Dialog>
  )
}

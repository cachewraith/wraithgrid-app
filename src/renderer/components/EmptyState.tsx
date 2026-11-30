import { useActions, useApp, useServices } from '../app/services'
import { activeWorkspace } from '../app/store'
import { SHORTCUT_HINT } from '../app/shortcuts'
import { PRESETS, type PresetId } from '../layout/presets'
import { emptySlotIds } from '../layout/tree'
import { PRESET_ICON } from './TopBar'
import { IconPlus } from './icons'

export function EmptyState() {
  const { store } = useServices()
  const actions = useActions()
  const name = useApp((s) => activeWorkspace(s).name)

  // A preset creates the slots, then asks for the first pane's account and folder.
  const startFrom = (id: PresetId): void => {
    actions.applyPreset(id)
    const slot = emptySlotIds(activeWorkspace(store.getState()).layout)[0] ?? null
    actions.openModal({ kind: 'newPane', slotId: slot })
  }

  return (
    <div className="empty">
      <div className="empty-in">
        <h1>No chats in {name}</h1>
        <p>A chat runs an agent in one folder, as the account you pick.</p>
        <button
          className="btn pri"
          title={`New chat (${SHORTCUT_HINT.newPane})`}
          onClick={() => actions.openModal({ kind: 'newPane', slotId: null })}
        >
          <IconPlus />
          New chat<kbd>{SHORTCUT_HINT.newPane}</kbd>
        </button>
        <div className="empty-lay">
          <span>Or start from a layout</span>
          {PRESETS.map((p) => (
            <button key={p.id} className="btn gh" title={p.label} onClick={() => startFrom(p.id)}>
              {PRESET_ICON[p.id]()}
              {p.label}
            </button>
          ))}
        </div>
      </div>
    </div>
  )
}

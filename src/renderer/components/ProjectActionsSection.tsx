// A project's actions on its screen: named commands, each run in
// a new terminal in the project's folder. Added, edited and removed here; run from here, the
// top bar's Actions, the project's menu in the sidebar, or search.
import { useState } from 'react'
import {
  PROJECT_ACTION_COMMAND_MAX,
  PROJECT_ACTION_NAME_MAX,
  PROJECT_ACTIONS_MAX,
  type ProjectAction,
  type Workspace
} from '@shared/types'
import { useActions } from '../app/services'
import { cleanAction } from '../lib/project-actions'
import { newId } from '../lib/ids'
import { IconPlay, IconPlus, IconRename } from './icons'

export function ProjectActionsSection({ ws }: { ws: Workspace }) {
  const actions = useActions()
  const [editing, setEditing] = useState<ProjectAction | null>(null)
  const n = ws.actions.length
  const isNew = !!editing && !ws.actions.some((a) => a.id === editing.id)
  const form = (a: ProjectAction) => (
    <ActionForm
      action={a}
      onCancel={() => setEditing(null)}
      onRemove={
        isNew
          ? undefined
          : () => {
              actions.removeProjectAction(ws.id, a.id)
              setEditing(null)
            }
      }
      onSave={(next) => {
        actions.saveProjectAction(ws.id, next)
        setEditing(null)
      }}
    />
  )
  return (
    <section className="team pa" aria-label="Actions">
      <div className="team-hd">
        <h2 className="pj-h">Actions</h2>
        <span className="team-n">
          {n
            ? `${n} saved · also in the top bar and search`
            : 'Commands you run often, each in a new terminal in this folder'}
        </span>
      </div>
      <div className="team-list">
        {ws.actions.map((a) => (
          <div key={a.id}>
            <div className={`pa-row${editing?.id === a.id ? ' sel' : ''}`}>
              <span className="pa-name">{a.name}</span>
              <code className="pa-cmd" title={a.command}>
                {a.command}
              </code>
              <button
                className="btn gh sm"
                aria-label={`Run ${a.name}`}
                onClick={() => void actions.runProjectAction(ws.id, a.id)}
              >
                <IconPlay small />
                Run
              </button>
              <button
                className="icon-btn sm"
                aria-label={`Edit ${a.name}`}
                title="Edit"
                onClick={() => setEditing(a)}
              >
                <IconRename small />
              </button>
            </div>
            {editing?.id === a.id ? form(editing) : null}
          </div>
        ))}
        {editing && isNew ? (
          form(editing)
        ) : n < PROJECT_ACTIONS_MAX ? (
          <button
            className="team-add"
            onClick={() => setEditing({ id: newId('act'), name: '', command: '', icon: '' })}
          >
            <IconPlus small />
            Add action
          </button>
        ) : null}
      </div>
    </section>
  )
}

function ActionForm({
  action,
  onSave,
  onCancel,
  onRemove
}: {
  action: ProjectAction
  onSave: (a: ProjectAction) => void
  onCancel: () => void
  onRemove?: () => void
}) {
  const [name, setName] = useState(action.name)
  const [command, setCommand] = useState(action.command)
  const next = cleanAction({ ...action, name, command })
  return (
    <form
      className="pa-edit"
      aria-label={onRemove ? `Edit ${action.name}` : 'New action'}
      onSubmit={(e) => {
        e.preventDefault()
        if (next) onSave(next)
      }}
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.stopPropagation()
          onCancel()
        }
      }}
    >
      <label className="team-f">
        <span>Name</span>
        <input
          className="inpt sans"
          value={name}
          maxLength={PROJECT_ACTION_NAME_MAX}
          placeholder="Dev server"
          aria-label="Action name"
          autoFocus
          onChange={(e) => setName(e.target.value)}
        />
      </label>
      <label className="team-f">
        <span>
          Command <em>runs in the project folder</em>
        </span>
        <input
          className="inpt mono"
          value={command}
          maxLength={PROJECT_ACTION_COMMAND_MAX}
          placeholder="bun run dev"
          aria-label="Action command"
          spellCheck={false}
          onChange={(e) => setCommand(e.target.value)}
        />
      </label>
      <div className="team-ft">
        {onRemove ? (
          <button type="button" className="btn gh" onClick={onRemove}>
            Delete
          </button>
        ) : null}
        <span className="team-sp" />
        <button type="button" className="btn gh" onClick={onCancel}>
          Cancel
        </button>
        <button type="submit" className="btn" disabled={!next}>
          Save
        </button>
      </div>
    </form>
  )
}

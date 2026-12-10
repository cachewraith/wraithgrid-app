// The top bar's Actions button: the active project's saved commands, each opened in a new
// terminal in the project's folder. Hidden while the project has none; edited on its page.
import { useState, type MouseEvent } from 'react'
import { useActions, useApp } from '../app/services'
import { activeWorkspace } from '../app/store'
import { ContextMenu, type MenuPoint } from './ContextMenu'
import { IconRename, IconTerminal } from './icons'

const WIDTH = 260

export function ActionsButton() {
  const actions = useActions()
  const ws = useApp(activeWorkspace)
  const [menu, setMenu] = useState<MenuPoint | null>(null)
  if (!ws.actions.length) return null
  const open = (e: MouseEvent<HTMLButtonElement>): void => {
    const r = e.currentTarget.getBoundingClientRect()
    setMenu({ x: Math.max(8, Math.min(r.left, window.innerWidth - WIDTH - 8)), y: r.bottom + 6 })
  }
  return (
    <>
      <button
        className={`top-git top-act${menu ? ' open' : ''}`}
        aria-label={`Actions: ${ws.actions.length}`}
        aria-haspopup="menu"
        title="Run a project action in a new terminal"
        onClick={open}
      >
        <IconTerminal small />
        <span className="top-git-b">Actions</span>
      </button>
      {menu ? (
        <ContextMenu
          at={menu}
          width={WIDTH}
          label="Actions"
          onClose={() => setMenu(null)}
          items={[
            ...ws.actions.map((a) => ({
              label: a.name,
              sub: a.command,
              icon: <IconTerminal small />,
              onSelect: () => void actions.runProjectAction(ws.id, a.id)
            })),
            {
              label: 'Edit actions…',
              icon: <IconRename small />,
              divider: true,
              onSelect: () => actions.openProject(ws.id)
            }
          ]}
        />
      ) : null}
    </>
  )
}

// A project's setup for the worktrees Wraithgrid makes (#168), on its screen: files copied from
// the main checkout, the command run (suggested from the lockfile) and the PORT base.
import { useEffect, useState } from 'react'
import { PORT_BASE_MAX, validCopyPattern, type WorktreeSetup } from '@shared/worktree-setup'
import type { Workspace } from '@shared/types'
import { useActions, useServices } from '../app/services'
import { projectFolder } from '../lib/team'

const patternsText = (copy: readonly string[]): string => copy.join(', ')
const parsePatterns = (text: string): string[] =>
  text
    .split(/[,\n]/)
    .map((p) => p.trim())
    .filter(Boolean)

export function WorktreeSetupSection({ ws }: { ws: Workspace }) {
  const { api } = useServices()
  const actions = useActions()
  const setup = ws.worktreeSetup
  const folder = projectFolder(ws)
  const [suggested, setSuggested] = useState<string | null>(null)
  const [copy, setCopy] = useState(() => patternsText(setup.copy))
  const [command, setCommand] = useState(setup.command ?? '')
  const [base, setBase] = useState(String(setup.basePort))

  useEffect(() => {
    let live = true
    if (folder) void api.git.setupSuggest(folder).then((c) => live && setSuggested(c))
    return () => {
      live = false
    }
  }, [api, folder])

  const patterns = parsePatterns(copy)
  const badPattern = patterns.find((p) => !validCopyPattern(p))
  const port = Number(base)
  const portOk = Number.isInteger(port) && port >= 0 && port <= PORT_BASE_MAX
  const next: WorktreeSetup = {
    copy: patterns.filter(validCopyPattern),
    // Untouched (empty) while a suggestion stands: keep following the lockfile.
    command: setup.command === null && command.trim() === '' ? null : command.trim(),
    basePort: portOk ? port : setup.basePort
  }
  const changed =
    patternsText(next.copy) !== patternsText(setup.copy) ||
    next.command !== setup.command ||
    next.basePort !== setup.basePort

  return (
    <section className="wts" aria-label="Worktree setup">
      <div className="team-hd">
        <h2 className="pj-h">New worktrees</h2>
        <span className="team-n">
          Set up each branch folder Wraithgrid makes, before its agent starts
        </span>
      </div>
      <form
        className="wts-form"
        onSubmit={(e) => {
          e.preventDefault()
          if (changed && !badPattern && portOk) actions.setWorktreeSetup(ws.id, next)
        }}
      >
        <label className="team-f">
          <span>
            Copy from the project <em>uncommitted files, e.g. .env*</em>
          </span>
          <input
            className="inpt mono"
            value={copy}
            aria-label="Files to copy"
            aria-invalid={!!badPattern}
            placeholder=".env*"
            onChange={(e) => setCopy(e.target.value)}
          />
        </label>
        <label className="team-f">
          <span>
            Then run{' '}
            <em>
              {setup.command === null && !command.trim()
                ? suggested
                  ? 'suggested from the lockfile'
                  : 'nothing found to install'
                : command.trim()
                  ? 'your command'
                  : 'nothing'}
            </em>
          </span>
          <input
            className="inpt mono"
            value={command}
            aria-label="Setup command"
            placeholder={suggested ?? 'bun install'}
            onChange={(e) => setCommand(e.target.value)}
          />
        </label>
        <label className="team-f wts-port">
          <span>
            PORT base <em>+n</em>
          </span>
          <input
            className="inpt mono"
            inputMode="numeric"
            value={base}
            aria-label="Port base"
            aria-invalid={!portOk}
            onChange={(e) => setBase(e.target.value.replace(/[^0-9]/g, ''))}
          />
        </label>
        <div className="wts-ft">
          <span className={`wts-hint${badPattern ? ' team-warn' : ''}`}>
            {badPattern
              ? `“${badPattern}” can’t be copied: use a path inside the project.`
              : portOk && port
                ? `Worktree 1 runs on PORT ${port + 1}, worktree 2 on ${port + 2}… (Preview too). 0: no PORT.`
                : 'No PORT is set.'}
          </span>
          {setup.command !== null ? (
            <button
              type="button"
              className="btn gh"
              onClick={() => {
                setCommand('')
                actions.setWorktreeSetup(ws.id, { ...next, command: null })
              }}
            >
              Use the suggestion
            </button>
          ) : null}
          <button type="submit" className="btn" disabled={!changed || !!badPattern || !portOk}>
            Save
          </button>
        </div>
      </form>
    </section>
  )
}

// What the live checks found (lib/live-alerts.ts), at the top of the main area: one plain row
// each for "this version is no longer supported", a newer version (Update now or Download ·
// What's new · Later) and an important announcement. Update and info announcements are quiet
// notes in the window's corner (LiveNotes). Text only; color only marks state.
import type { ReactNode } from 'react'
import type { Announcement } from '@shared/ipc-contract'
import { useActions, useApp, useServices } from '../app/services'
import { downloadUrl } from '../lib/live-alerts'

function useOpen(): (url: string) => void {
  const { api } = useServices()
  return (url) => void api.shell.openExternal(url)
}

/** Update now / Restart to update / Download, and the line that goes with them. */
function useUpdateAction(
  version: string | null,
  inPlace: boolean
): {
  line: string | null
  buttons: ReactNode
} {
  const actions = useActions()
  const open = useOpen()
  const { install, installError } = useApp((s) => s.update)
  const download = (
    <button className="btn sm" onClick={() => open(downloadUrl(version))}>
      Download
    </button>
  )
  if (install.phase === 'downloading')
    return {
      line: `Downloading ${install.version}… ${Math.round(install.percent)}%`,
      buttons: (
        <button className="btn sm gh" onClick={actions.cancelUpdate}>
          Cancel
        </button>
      )
    }
  if (install.phase === 'checking') return { line: 'Getting the download…', buttons: null }
  if (install.phase === 'installing')
    return {
      line: `Installing ${install.version}. Wraithgrid restarts when it is done.`,
      buttons: null
    }
  if (install.phase === 'ready')
    return {
      line: null,
      buttons: (
        <button className="btn sm pri" onClick={() => void actions.restartToUpdate()}>
          Restart to update
        </button>
      )
    }
  if (installError)
    return {
      line: installError.error,
      buttons: installError.manual ? (
        download
      ) : (
        <>
          <button className="btn sm" onClick={() => void actions.installUpdate()}>
            Try again
          </button>
          {download}
        </>
      )
    }
  return {
    line: null,
    buttons: inPlace ? (
      <button className="btn sm pri" onClick={() => void actions.installUpdate()}>
        Update now
      </button>
    ) : (
      download
    )
  }
}

function UpdateRow() {
  const actions = useActions()
  const u = useApp((s) => s.alerts.update)
  const hidden = useApp((s) => s.alerts.laterUntil > 0 || s.alerts.waiting !== null)
  const off = useApp((s) => s.config.settings.prefs.updateAlerts === 'off')
  const ready = useApp((s) =>
    s.update.install.phase === 'ready' ? s.update.install.version : null
  )
  // The newest the app knows of: a later check may have found one past the bar's.
  const latest = useApp((s) => (s.update.result?.status === 'available' ? s.update.result : null))
  // A check since then found this version current (e.g. the channel went back to stable).
  const current = useApp((s) => s.update.result?.status === 'current')
  const shown = current
    ? null
    : latest && u && latest.latest.version !== u.latest.version
      ? latest
      : u
  const act = useUpdateAction(shown?.latest.version ?? null, shown?.inPlace !== false)
  if (!shown || hidden || off) return null
  const version = ready ?? shown.latest.version
  const headline = shown.headline ?? null
  return (
    <div className="live-bar" role="region" aria-label="Update">
      <span className="live-bar-t">
        <span className="live-bar-k">Wraithgrid {version} is ready</span>
        {act.line ? (
          <span className="live-bar-d" title={act.line}>
            {act.line}
          </span>
        ) : headline ? (
          <span className="live-bar-d" title={headline}>
            {headline}
          </span>
        ) : null}
      </span>
      {act.buttons}
      <button className="btn sm gh" onClick={actions.showUpdates}>
        What’s new
      </button>
      <button className="btn sm gh" onClick={actions.laterUpdate}>
        Later
      </button>
    </div>
  )
}

function UnsupportedRow() {
  const actions = useActions()
  const min = useApp((s) => s.alerts.unsupported)
  const latest = useApp((s) => (s.update.result?.status === 'available' ? s.update.result : null))
  const target = latest?.latest.version ?? min?.minVersion ?? null
  const act = useUpdateAction(target, latest?.inPlace === true)
  if (!min) return null
  return (
    <div className="live-bar" data-tone="warn" role="alert">
      <span className="live-bar-t">
        <span className="live-bar-k">This version is no longer supported. Update to {target}</span>
        {act.line ? (
          <span className="live-bar-d" title={act.line}>
            {act.line}
          </span>
        ) : null}
      </span>
      {act.buttons}
      <button className="btn sm gh" onClick={actions.showUpdates}>
        What’s new
      </button>
    </div>
  )
}

function AnnouncementRow({ a }: { a: Announcement }) {
  const actions = useActions()
  const open = useOpen()
  const text = [a.title, a.body].filter(Boolean)
  return (
    <div className="live-bar" role="region" aria-label="Announcement">
      <span className="live-bar-t">
        <span className="live-bar-k">{text[0]}</span>
        {text[1] ? (
          <span className="live-bar-d" title={text[1]}>
            {text[1]}
          </span>
        ) : null}
      </span>
      {a.url ? (
        <button className="btn sm" onClick={() => open(a.url!)}>
          Open
        </button>
      ) : null}
      <button className="btn sm gh" onClick={() => actions.dismissAnnouncement(a.id)}>
        Dismiss
      </button>
    </div>
  )
}

/** The rows over the grid; nothing when there is nothing to say. */
export function LiveBars() {
  const unsupported = useApp((s) => s.alerts.unsupported !== null)
  const important = useApp((s) => s.alerts.important[0] ?? null)
  return (
    <>
      {unsupported ? <UnsupportedRow /> : <UpdateRow />}
      {important ? <AnnouncementRow a={important} /> : null}
    </>
  )
}

/** Update and info announcements: a quiet note each in the corner until closed. */
export function LiveNotes() {
  const actions = useActions()
  const open = useOpen()
  const notes = useApp((s) => s.alerts.notes)
  if (!notes.length) return null
  return (
    <div className="live-notes" role="status" aria-label="Notes from Wraithgrid">
      {notes.map((a) => (
        <div key={a.id} className="live-note">
          <div className="live-note-h">
            <span className="live-note-t">{a.title || 'Wraithgrid'}</span>
            <button
              className="live-note-x"
              aria-label="Dismiss"
              title="Dismiss"
              onClick={() => actions.dismissAnnouncement(a.id)}
            >
              ×
            </button>
          </div>
          {a.body ? <p className="live-note-d">{a.body}</p> : null}
          {a.url ? (
            <button className="live-note-a" onClick={() => open(a.url!)}>
              Open
            </button>
          ) : null}
        </div>
      ))}
    </div>
  )
}

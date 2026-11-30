// Settings → Data and storage, and the details of Settings → Updates and about.
import { useState } from 'react'
import { exportSettings, importSettings, resetSettings } from '../../lib/settings-backup'
import { useActions, useApp, useServices } from '../../app/services'
import { Row } from './rows'

export function LocationRow() {
  const path = useApp((s) => s.info.configPath)
  return <Row title="Settings file" desc={<span className="mono">{path}</span>} />
}

export function ExportRow() {
  const { api, store } = useServices()
  const [note, setNote] = useState('')
  const save = async (): Promise<void> => {
    const r = await api.backup.save(exportSettings(store.getState().config.settings))
    setNote(r === null ? '' : r.ok ? 'Saved.' : r.error)
  }
  return (
    <Row title="Export settings" desc={note || 'Looks, options and shortcuts. Never logins.'}>
      <button className="btn" onClick={() => void save()}>
        Export…
      </button>
    </Row>
  )
}

export function ImportRow() {
  const { api, store } = useServices()
  const actions = useActions()
  const [note, setNote] = useState('')
  const open = async (): Promise<void> => {
    const r = await api.backup.open()
    if (!r) return
    if (!r.ok) return setNote(r.error)
    const next = importSettings(r.text, store.getState().config.settings)
    if (!next.ok) return setNote(next.error)
    actions.updateSettings(next.settings)
    setNote('Imported.')
  }
  return (
    <Row title="Import settings" desc={note || 'From a file Export made.'}>
      <button className="btn" onClick={() => void open()}>
        Import…
      </button>
    </Row>
  )
}

export function ResetRow() {
  const { store } = useServices()
  const actions = useActions()
  const [asking, setAsking] = useState(false)
  return (
    <Row
      title="Reset all settings"
      desc={
        asking
          ? 'Looks, options and shortcuts go back to their defaults.'
          : 'Accounts, projects, chats and paths are kept.'
      }
    >
      {asking ? (
        <>
          <button className="btn gh" onClick={() => setAsking(false)}>
            Cancel
          </button>
          <button
            className="btn danger"
            onClick={() => {
              actions.updateSettings(resetSettings(store.getState().config.settings))
              setAsking(false)
            }}
          >
            Reset settings
          </button>
        </>
      ) : (
        <button className="btn" onClick={() => setAsking(true)}>
          Reset…
        </button>
      )}
    </Row>
  )
}

export function SystemDetailsRow() {
  const info = useApp((s) => s.info)
  const [copied, setCopied] = useState(false)
  const copy = (): void => {
    const text = `Wraithgrid ${info.version}\n${info.platform}\n${navigator.userAgent}`
    void navigator.clipboard.writeText(text).then(() => setCopied(true))
  }
  return (
    <Row title="System details" desc="For a report you write yourself.">
      <button className="btn" onClick={copy}>
        {copied ? 'Copied' : 'Copy details'}
      </button>
    </Row>
  )
}

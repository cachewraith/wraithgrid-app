// Settings → Profile: the computers signed in to this Wraithgrid account. Another one can be
// signed out from here (its session ends on the server); this one has its own Sign out row.
import { useCallback, useEffect, useState } from 'react'
import type { CloudDevice } from '@shared/ipc-contract'
import type { CloudApi } from '../app/cloud'
import { ago } from '../lib/time'
import { Row } from './settings/rows'

const PLATFORM = { linux: 'Linux', macos: 'macOS', windows: 'Windows' } as const

function seen(iso: string, now: number): string {
  const s = ago(Date.parse(iso), now)
  return s === 'now' ? 'seen just now' : `seen ${s} ago`
}

function DeviceRow({
  device,
  here,
  now,
  onSignOut
}: {
  device: CloudDevice
  here: boolean
  now: number
  onSignOut: () => Promise<string | null>
}) {
  const [asking, setAsking] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const signOut = (): void => {
    setBusy(true)
    void onSignOut().then((problem) => {
      setBusy(false)
      setAsking(false)
      setError(problem)
    })
  }
  return (
    <li className="dev">
      <div className="set-tx">
        <div className="set-t">
          {device.name}
          {here ? <span className="set-val"> · This computer</span> : null}
        </div>
        <div className="set-d">
          {asking
            ? 'Sign it out? Wraithgrid there asks to sign in again.'
            : `${PLATFORM[device.platform] ?? device.platform} · Wraithgrid ${device.appVersion} · ${seen(device.lastSeenAt, now)}`}
        </div>
        {error ? (
          <div className="hint err" role="alert">
            {error}
          </div>
        ) : null}
      </div>
      {here ? null : asking ? (
        <div className="set-c">
          <button className="btn gh" autoFocus disabled={busy} onClick={() => setAsking(false)}>
            Cancel
          </button>
          <button
            className="btn dng"
            aria-label={`Confirm sign out of ${device.name}`}
            disabled={busy}
            onClick={signOut}
          >
            Sign out
          </button>
        </div>
      ) : (
        <button
          className="btn"
          aria-label={`Sign out ${device.name}`}
          onClick={() => setAsking(true)}
        >
          Sign out
        </button>
      )}
    </li>
  )
}

export function CloudDevices({
  cloud,
  thisDevice
}: {
  cloud: CloudApi
  thisDevice: string | null
}) {
  const [list, setList] = useState<{ devices: CloudDevice[]; at: number } | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(
    () =>
      cloud.devices().then((r) => {
        setError(r.ok ? null : r.error)
        if (r.ok) setList({ devices: r.devices, at: Date.now() })
      }),
    [cloud]
  )
  useEffect(() => {
    void load()
  }, [load])

  const signOut = async (id: string): Promise<string | null> => {
    const r = await cloud.signOutDevice(id)
    // Gone already (signed out elsewhere) shows in the new list.
    await load()
    return r.ok ? null : r.error
  }
  const retry = (): void => {
    setError(null)
    void load()
  }

  return (
    <Row
      title="Signed-in devices"
      desc={
        error
          ? undefined
          : !list
            ? 'Loading…'
            : list.devices.length
              ? 'Computers using this account.'
              : 'No computers are signed in.'
      }
      stack
    >
      {error ? (
        <div className="dev-err">
          <span className="hint err" role="alert">
            {error}
          </span>
          <button className="btn" onClick={retry}>
            Retry
          </button>
        </div>
      ) : list?.devices.length ? (
        <ul className="devs" aria-label="Signed-in devices">
          {list.devices.map((d) => (
            <DeviceRow
              key={d.id}
              device={d}
              here={d.id === thisDevice}
              now={list.at}
              onSignOut={() => signOut(d.id)}
            />
          ))}
        </ul>
      ) : null}
    </Row>
  )
}

// Settings → Profile: the signed-in Wraithgrid account (wraithgrid-server), not the agent CLIs'
// accounts. Signing in happens on the account gate (AuthGate); the name and picture are edited
// in ProfileDialog, the password (email accounts) here.
import { useState, type FormEvent } from 'react'
import { useCloud } from '../app/cloud'
import { useActions } from '../app/services'
import { newPasswordProblem } from '../lib/auth-forms'
import { CloudDevices } from './CloudDevices'
import { Row } from './settings/rows'
import { UserAvatar, useUserPhoto } from './UserAvatar'

const PLAN_LABEL = { free: 'Free', pro: 'Pro', team: 'Team' } as const
const PROVIDER_LABEL = { google: 'Google', github: 'GitHub', email: 'Email' } as const

function PasswordRow() {
  const account = useCloud()
  const [open, setOpen] = useState(false)
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const [confirm, setConfirm] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState(false)
  const [busy, setBusy] = useState(false)
  if (!account) return null

  const close = (): void => {
    setOpen(false)
    setError(null)
    setCurrent('')
    setNext('')
    setConfirm('')
  }
  const save = (e: FormEvent): void => {
    e.preventDefault()
    const problem = current ? newPasswordProblem(next, confirm) : 'Enter your current password.'
    setError(problem)
    if (problem) return
    setBusy(true)
    void account.cloud
      .changePassword(current, next)
      .then((r) => {
        if (!r.ok) return setError(r.error)
        setDone(true)
        close()
      })
      .finally(() => setBusy(false))
  }
  const field = (
    label: string,
    value: string,
    set: (v: string) => void,
    complete: 'current-password' | 'new-password'
  ) => (
    <label>
      {label}
      <input
        className="inpt sans"
        type="password"
        value={value}
        onChange={(e) => set(e.target.value)}
        autoComplete={complete}
        maxLength={128}
        disabled={busy}
      />
    </label>
  )

  if (!open)
    return (
      <Row
        title="Password"
        desc={done ? 'Changed. Your other computers were signed out.' : undefined}
      >
        <button className="btn" onClick={() => setOpen(true)}>
          Change password
        </button>
      </Row>
    )
  return (
    <Row title="Password" stack>
      <form className="acct-forms" onSubmit={save} noValidate>
        {field('Current password', current, setCurrent, 'current-password')}
        {field('New password (12+ characters)', next, setNext, 'new-password')}
        {field('Confirm new password', confirm, setConfirm, 'new-password')}
        {error ? (
          <span className="hint warn" role="alert">
            {error}
          </span>
        ) : null}
        <div className="inrow">
          <button className="btn pri" type="submit" disabled={busy}>
            {busy ? 'Saving…' : 'Change password'}
          </button>
          <button className="btn gh" type="button" onClick={close} disabled={busy}>
            Cancel
          </button>
        </div>
      </form>
    </Row>
  )
}

export function CloudAccountRow() {
  const actions = useActions()
  const account = useCloud()
  const photo = useUserPhoto()
  const [busy, setBusy] = useState(false)
  const user = account?.status?.user
  if (!account || !user) return null
  const signOut = (): void => {
    setBusy(true)
    void account.cloud.signOut().finally(() => setBusy(false))
  }
  return (
    <>
      <div className="set-prof">
        <UserAvatar name={user.name} size={56} photo={photo} />
        <div className="set-tx">
          <strong>{user.name}</strong>
          <div className="set-d">{user.email}</div>
        </div>
        <button className="btn" onClick={() => actions.openModal({ kind: 'profile' })}>
          Edit profile
        </button>
      </div>
      <Row title="Plan">
        <span className="set-val">
          {PLAN_LABEL[user.plan]}
          {user.status === 'past_due' ? ' · payment due' : ''}
        </span>
      </Row>
      <Row title="Signs in with">
        <span className="set-val">
          {user.providers.map((p) => PROVIDER_LABEL[p]).join(', ') || 'Email'}
        </span>
      </Row>
      {user.providers.includes('email') ? <PasswordRow /> : null}
      <CloudDevices cloud={account.cloud} thisDevice={account.status?.deviceId ?? null} />
      <Row title="Sign out" desc="Agent accounts on this computer keep their own logins.">
        <button className="btn" onClick={signOut} disabled={busy}>
          Sign out
        </button>
      </Row>
    </>
  )
}

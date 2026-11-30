// Settings → General → Web access: lets the web app (app.wraithgrid.cachewraith.com) work on
// this computer's projects (their folders and chats) through the end-to-end encrypted relay
// (lib/relay/host.ts). Pairing gives a one-time link to open in the browser; paired browsers are
// listed with Remove. Tool approvals from those browsers are a separate opt-in (off by default).
import { useEffect, useState, useSyncExternalStore } from 'react'
import { useServices } from '../app/services'
import { Dialog } from './Dialog'
import { IconClose, IconCopy, IconGlobe } from './icons'
import type { RelayHost, RelayView } from '../lib/relay/host'
import type { WebApprovals } from '../lib/relay/wire'

const NO_VIEW: RelayView = {
  enabled: false,
  approvals: 'off',
  signedIn: false,
  connected: false,
  error: null,
  pairings: [],
  pending: null,
  request: null
}
const noop = (): (() => void) => () => undefined

function useRelay(relay: RelayHost | undefined): RelayView {
  return useSyncExternalStore(relay?.subscribe ?? noop, relay?.getView ?? (() => NO_VIEW))
}

export function RelayAccessRow() {
  const { relay, api } = useServices()
  const view = useRelay(relay)
  const [pairing, setPairing] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [confirm, setConfirm] = useState<string | null>(null)
  if (!relay || !view.signedIn) return null

  const pair = async (): Promise<void> => {
    setBusy('pair')
    setError(null)
    const r = await relay.pair()
    setBusy(null)
    if (r.ok) setPairing(true)
    else setError(r.error)
  }
  const remove = async (id: string): Promise<void> => {
    setBusy(id)
    const r = await relay.unpair(id)
    setBusy(null)
    if (!r.ok) setError(r.error)
  }

  return (
    <div className="srow">
      <div>
        <h3 id="relay-h">Web access</h3>
        <p className="ex">
          Work on this computer’s projects from app.wraithgrid.cachewraith.com in any browser: their
          folders and chats, while Wraithgrid runs here. End to end encrypted: our server passes
          messages on but can’t read them.{' '}
          {view.approvals === 'off'
            ? 'Tool approvals stay on this computer.'
            : 'Paired browsers can answer tool approvals too.'}
        </p>
      </div>
      <div className="ctl relay" aria-labelledby="relay-h">
        <div className="swrow">
          <button
            type="button"
            className={`sw${view.enabled ? ' on' : ''}`}
            role="switch"
            aria-checked={view.enabled}
            aria-labelledby="relay-on"
            onClick={() => void relay.setEnabled(!view.enabled)}
          />
          <span id="relay-on">Allow paired browsers</span>
        </div>
        {view.enabled ? <WebApprovalsControl relay={relay} value={view.approvals} /> : null}
        {view.pairings.length ? (
          <ul className="relay-list" aria-label="Paired browsers">
            {view.pairings.map((p) => (
              <li key={p.id}>
                <span
                  className={`relay-dot${p.online && view.connected ? ' on' : ''}`}
                  aria-hidden
                />
                <span className="nm">{p.name ?? 'Browser'}</span>
                <span className="hint">
                  {!p.confirmed ? 'Confirming…' : p.online && view.connected ? 'Online' : 'Offline'}
                </span>
                {/* Its keys are revoked on the server too: a second click, no Undo. */}
                <button
                  type="button"
                  className={`btn${confirm === p.id ? ' dng' : ' gh'}`}
                  disabled={busy === p.id}
                  onClick={() => (confirm === p.id ? void remove(p.id) : setConfirm(p.id))}
                  onBlur={() => setConfirm(null)}
                >
                  {confirm === p.id ? 'Click to remove' : 'Remove'}
                </button>
              </li>
            ))}
          </ul>
        ) : null}
        <div className="relay-act">
          <button
            type="button"
            className="btn"
            disabled={!view.enabled || busy === 'pair'}
            onClick={() => void pair()}
          >
            {busy === 'pair' ? 'Getting a code…' : 'Pair a browser'}
          </button>
          {view.enabled && view.pairings.length > 0 && !view.connected ? (
            <span className="hint">Connecting to the relay…</span>
          ) : null}
        </div>
        {error || view.error ? (
          <span className="hint err" role="alert">
            {error ?? view.error}
          </span>
        ) : null}
      </div>
      {pairing ? (
        <PairDialog
          view={view}
          openLink={(url) => void api.shell.openExternal(url)}
          onClose={() => {
            relay.cancelPair()
            setPairing(false)
          }}
        />
      ) : null}
    </div>
  )
}

const APPROVAL_SCOPES: { id: Exclude<WebApprovals, 'off'>; label: string }[] = [
  { id: 'all', label: 'Every tool' },
  { id: 'files', label: 'Only file reads and edits' }
]

/** The opt-in for answering tool approvals from a paired browser, with what it means. */
function WebApprovalsControl({ relay, value }: { relay: RelayHost; value: WebApprovals }) {
  const on = value !== 'off'
  return (
    <div className="relay-approve">
      <div className="swrow">
        <button
          type="button"
          className={`sw${on ? ' on' : ''}`}
          role="switch"
          aria-checked={on}
          aria-labelledby="relay-approve-on"
          aria-describedby="relay-approve-warn"
          onClick={() => void relay.setApprovals(on ? 'off' : 'all')}
        />
        <span id="relay-approve-on">Allow tool approvals from the web</span>
      </div>
      <p id="relay-approve-warn" className={`relay-warn${on ? ' on' : ''}`}>
        Allow in a paired browser runs that command or edit on this computer, as if you pressed it
        here. Turn this on only if you trust every browser paired below. Full access and Auto can
        still be switched on only here.
      </p>
      {on ? (
        <div className="seg" role="radiogroup" aria-label="Tools the web may approve">
          {APPROVAL_SCOPES.map((o) => (
            <button
              key={o.id}
              type="button"
              role="radio"
              aria-checked={value === o.id}
              className={`seg-btn${value === o.id ? ' on' : ''}`}
              onClick={() => void relay.setApprovals(o.id)}
            >
              {o.label}
            </button>
          ))}
        </div>
      ) : null}
      {value === 'files' ? (
        <span className="hint">Commands, web fetches and agents still ask here.</span>
      ) : null}
    </div>
  )
}

function PairDialog({
  view,
  onClose,
  openLink
}: {
  view: RelayView
  onClose: () => void
  openLink: (url: string) => void
}) {
  const [copied, setCopied] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  const [shown] = useState(view.pending)
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(t)
  }, [])
  const claimed = shown && !view.pending ? view.pairings.find((p) => p.id === shown.id) : null
  const left = shown ? Math.max(0, shown.expiresAt - now) : 0

  return (
    <Dialog onClose={onClose} labelledBy="pair-t" className="pair-dlg">
      <div className="dlg-hd">
        <h2 id="pair-t">Pair a browser</h2>
        <button type="button" className="icon-btn" aria-label="Close (Esc)" onClick={onClose}>
          <IconClose />
        </button>
      </div>
      <div className="dlg-bd">
        {claimed ? (
          <p role="status">
            Paired with <b>{claimed.name ?? 'a browser'}</b>
            {claimed.confirmed ? '.' : '… confirming.'} It can chat with this computer’s projects
            now.
          </p>
        ) : shown && left > 0 ? (
          <>
            <p className="ex">
              Open this link in the browser where you’re signed in to the same Wraithgrid account,
              then press Pair there.
            </p>
            <button type="button" className="btn pri" onClick={() => openLink(shown.link)}>
              <IconGlobe /> Open in browser
            </button>
            <div className="pair-link">
              <input
                className="inpt"
                readOnly
                value={shown.link}
                aria-label="Pairing link"
                onFocus={(e) => e.target.select()}
              />
              <button
                type="button"
                className="btn"
                onClick={() => {
                  void navigator.clipboard.writeText(shown.link).then(() => setCopied(true))
                }}
              >
                <IconCopy /> {copied ? 'Copied' : 'Copy link'}
              </button>
            </div>
            <p className="hint" role="status">
              Waiting for the browser… the code works once, for {Math.floor(left / 60_000)}:
              {String(Math.floor((left % 60_000) / 1000)).padStart(2, '0')}. Anyone with it could
              pair while signed in to your account: don’t share it.
            </p>
          </>
        ) : (
          <p role="status">This code has expired. Close and pair again for a new one.</p>
        )}
      </div>
      <div className="dlg-ft">
        <button type="button" className="btn pri" onClick={onClose}>
          {claimed ? 'Done' : 'Close'}
        </button>
      </div>
    </Dialog>
  )
}

/**
 * One-click pairing, app-wide: a browser signed in to this account asks to use this computer.
 * Allow only when the browser shows the same code (then the server passed both keys unchanged).
 */
export function RelayRequestDialog() {
  const { relay } = useServices()
  const view = useRelay(relay)
  const [busy, setBusy] = useState(false)
  const req = view.request
  if (!relay || !req) return null
  const answer = async (allow: boolean): Promise<void> => {
    setBusy(true)
    await relay.answerRequest(allow)
    setBusy(false)
  }
  return (
    <Dialog onClose={() => void answer(false)} labelledBy="relay-req-t" role="alertdialog">
      <div className="dlg-hd">
        <h2 id="relay-req-t">Allow a browser to use this computer?</h2>
      </div>
      <div className="dlg-bd relay-req">
        <p>
          <b>{req.name}</b>, signed in to your Wraithgrid account, asks to work on this computer’s
          projects: read and send chats, start chats and clone repositories.
        </p>
        <p className="ex">Allow only if the browser shows this same code:</p>
        <p className="relay-code" aria-label={`Code ${req.code}`}>
          {req.code}
        </p>
        <p className="hint">
          {view.approvals === 'off'
            ? 'Tool approvals stay on this computer. '
            : 'Tool approvals from the web are on: it could answer them too. '}
          You can remove it later in Settings → General → Web access.
        </p>
      </div>
      <div className="dlg-ft">
        <button type="button" className="btn gh" disabled={busy} onClick={() => void answer(false)}>
          Deny
        </button>
        <button
          type="button"
          className="btn pri"
          disabled={busy}
          onClick={() => void answer(true)}
          data-autofocus
        >
          Allow
        </button>
      </div>
    </Dialog>
  )
}

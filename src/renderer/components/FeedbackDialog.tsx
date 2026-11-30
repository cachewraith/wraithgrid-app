// Send feedback (server#46): a bug, design note or idea, with files attached, pasted or dropped.
// What is written is kept while the dialog is closed, until it is sent.
import { useEffect, useRef, useState, type ClipboardEvent, type FormEvent } from 'react'
import { useCloud, type CloudApi } from '../app/cloud'
import { useActions, useApp } from '../app/services'
import {
  emptyDraft,
  fileName,
  fileProblem,
  isImage,
  keepDraft,
  readBase64,
  sizeText,
  takeDraft,
  type Draft,
  type FeedbackFile
} from '../lib/feedback'
import { useSegThumb } from '../lib/seg-thumb'
import { Dialog } from './Dialog'
import { ImageViewer } from './chat/ImageViewer'
import { Switch } from './settings/rows'
import { IconCheck, IconClose, IconFile, IconPaperclip, IconStar } from './icons'

const TYPES: { id: Draft['type']; label: string }[] = [
  { id: 'bug', label: 'Bug' },
  { id: 'ui', label: 'Design' },
  { id: 'idea', label: 'Idea' },
  { id: 'other', label: 'Other' }
]
let nextId = 1

function Form({
  cloud,
  report,
  onClose
}: {
  cloud: CloudApi
  report?: { title: string; log: string }
  onClose: () => void
}) {
  const info = useApp((s) => s.info)
  const user = useCloud()?.status?.user ?? null
  const [draft, setDraft] = useState<Draft>(() => {
    const d = takeDraft()
    if (!report) return d
    const log: FeedbackFile[] = d.files.some((f) => f.name === 'agent.log')
      ? []
      : [
          {
            id: nextId++,
            name: 'agent.log',
            type: 'text/plain',
            size: new Blob([report.log]).size,
            data: btoa(unescape(encodeURIComponent(report.log)))
          }
        ]
    return {
      ...d,
      type: 'bug',
      title: d.title || report.title,
      files: [...d.files, ...log].slice(0, 5)
    }
  })
  const [error, setError] = useState<{
    title?: string
    details?: string
    files?: string
    send?: string
  }>({})
  const [busy, setBusy] = useState(false)
  const [sent, setSent] = useState(false)
  const [drag, setDrag] = useState(false)
  const [uploads, setUploads] = useState(false)
  const [view, setView] = useState<number | null>(null)
  const picker = useRef<HTMLInputElement>(null)
  const seg = useRef<HTMLDivElement>(null)
  useSegThumb(seg, draft.type)
  useEffect(() => {
    let live = true
    void cloud.config().then((c) => live && setUploads(c?.uploads?.feedbackFiles === true))
    return () => {
      live = false
    }
  }, [cloud])
  // Kept on every change, so closing the dialog any way keeps it too.
  useEffect(() => keepDraft(sent ? null : draft), [draft, sent])

  const set = (next: Partial<Draft>): void => {
    setDraft((d) => ({ ...d, ...next }))
    setError((e) => ({
      ...e,
      ...('title' in next ? { title: undefined } : {}),
      ...('details' in next ? { details: undefined } : {}),
      ...('files' in next ? { files: undefined } : {})
    }))
  }
  const system = `Wraithgrid ${info.version}\n${info.platform}`
  const images = draft.files.filter((f) => isImage(f.type))

  const add = async (files: readonly File[]): Promise<void> => {
    if (!uploads) return
    const problems: string[] = []
    const have = [...draft.files]
    for (const f of files) {
      const name = fileName(
        f.name,
        f.type,
        have.map((x) => x.name)
      )
      const problem = fileProblem(name, f.size, have.length)
      if (problem) {
        problems.push(problem)
        continue
      }
      if (have.some((x) => x.name === name && x.size === f.size)) continue
      have.push({ id: nextId++, name, type: f.type, size: f.size, data: await readBase64(f) })
    }
    set({ files: have })
    setError((e) => ({ ...e, files: problems.join(' ') || undefined }))
  }
  const paste = (e: ClipboardEvent): void => {
    const files = [...e.clipboardData.files]
    if (!files.length) return
    e.preventDefault()
    void add(files)
  }
  const send = async (e: FormEvent): Promise<void> => {
    e.preventDefault()
    if (busy) return
    const title = draft.title.trim()
    const details = draft.details.trim()
    if (!title || !details) {
      setError({
        title: title ? undefined : 'Enter a short summary.',
        details: details ? undefined : 'Say what happened or what you would like.'
      })
      return
    }
    setBusy(true)
    setError({})
    const r = await cloud.feedback(
      {
        source: 'desktop',
        type: draft.type,
        title,
        details,
        ...(draft.rating ? { rating: draft.rating } : {}),
        ...(draft.system ? { version: info.version, os: info.platform } : {})
      },
      draft.files.map(({ name, type, data }) => ({ name, type, data }))
    )
    setBusy(false)
    if (!r.ok)
      return setError({ send: `${r.error}. Nothing was sent, and your text is still here.` })
    setDraft(emptyDraft())
    setSent(true)
  }

  if (sent)
    return (
      <>
        <div className="dlg-hd">
          <h2 id="fb-t">Feedback sent</h2>
        </div>
        <div className="dlg-bd">
          <p>
            <IconCheck small /> Thank you. We read every message.
          </p>
        </div>
        <div className="dlg-ft">
          <button type="button" className="btn pri" onClick={onClose} data-autofocus>
            Close
          </button>
        </div>
      </>
    )

  return (
    <form
      className="fb"
      noValidate
      onSubmit={(e) => void send(e)}
      onPaste={paste}
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes('Files')) return
        e.preventDefault()
        if (uploads) setDrag(true)
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDrag(false)
      }}
      onDrop={(e) => {
        e.preventDefault()
        setDrag(false)
        void add([...e.dataTransfer.files])
      }}
    >
      {drag ? <div className="drop-veil">Drop to attach</div> : null}
      <div className="dlg-hd">
        <h2 id="fb-t">Send feedback</h2>
        <button type="button" className="icon-btn" aria-label="Close (Esc)" onClick={onClose}>
          <IconClose />
        </button>
      </div>
      <div className="dlg-bd">
        <div className="seg thumb" role="radiogroup" aria-label="Type" ref={seg}>
          {TYPES.map((t) => (
            <button
              key={t.id}
              type="button"
              role="radio"
              aria-checked={draft.type === t.id}
              className={`seg-btn${draft.type === t.id ? ' on' : ''}`}
              onClick={() => set({ type: t.id })}
            >
              {t.label}
            </button>
          ))}
        </div>
        <label className="fld">
          <span className="lbl">Summary</span>
          <input
            className="inpt sans"
            maxLength={120}
            value={draft.title}
            disabled={busy}
            aria-invalid={!!error.title}
            data-autofocus
            onChange={(e) => set({ title: e.target.value })}
          />
          {error.title ? (
            <span className="hint err" role="alert">
              {error.title}
            </span>
          ) : null}
        </label>
        <label className="fld">
          <span className="lbl">Details</span>
          <textarea
            className="inpt sans"
            rows={5}
            maxLength={5000}
            value={draft.details}
            disabled={busy}
            aria-invalid={!!error.details}
            onChange={(e) => set({ details: e.target.value })}
          />
          {error.details ? (
            <span className="hint err" role="alert">
              {error.details}
            </span>
          ) : null}
        </label>
        {uploads ? (
          <div className="fld">
            <div className="fb-attach">
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => picker.current?.click()}
              >
                <IconPaperclip small />
                Attach files
              </button>
              <span className="hint">Or paste or drop them here. Up to 5 files, 5 MB each.</span>
            </div>
            <input
              ref={picker}
              type="file"
              hidden
              multiple
              accept=".png,.jpg,.jpeg,.webp,.gif,.pdf,.txt,.log,.md,.json,.zip"
              onChange={(e) => {
                void add([...(e.target.files ?? [])])
                e.target.value = ''
              }}
            />
            {draft.files.length ? (
              <ul className="fb-files" aria-label="Attached files">
                {draft.files.map((f) => (
                  <li key={f.id}>
                    {isImage(f.type) ? (
                      <button
                        type="button"
                        className="fb-th"
                        aria-label={`View ${f.name}`}
                        onClick={() => setView(images.indexOf(f))}
                      >
                        <img src={`data:${f.type};base64,${f.data}`} alt="" />
                      </button>
                    ) : (
                      <span className="fb-th">
                        <IconFile small />
                      </span>
                    )}
                    <span className="fb-nm">{f.name}</span>
                    <span className="fb-sz">{sizeText(f.size)}</span>
                    <button
                      type="button"
                      className="icon-btn"
                      aria-label={`Remove ${f.name}`}
                      title="Remove"
                      disabled={busy}
                      onClick={() => set({ files: draft.files.filter((x) => x !== f) })}
                    >
                      <IconClose small />
                    </button>
                  </li>
                ))}
              </ul>
            ) : null}
            {error.files ? (
              <span className="hint err" role="alert">
                {error.files}
              </span>
            ) : null}
          </div>
        ) : null}
        <div className="fld">
          <span className="lbl">
            How is Wraithgrid so far? <span className="hint">Optional</span>
          </span>
          <div className="fb-stars" role="radiogroup" aria-label="Rating">
            {[1, 2, 3, 4, 5].map((n) => (
              <button
                key={n}
                type="button"
                role="radio"
                aria-checked={draft.rating === n}
                aria-label={`${n} of 5`}
                className={n <= draft.rating ? 'on' : ''}
                disabled={busy}
                onClick={() => set({ rating: draft.rating === n ? 0 : n })}
              >
                <IconStar />
              </button>
            ))}
          </div>
        </div>
        <div className="fb-sys">
          <div>
            <div className="lbl" id="fb-sys">
              Include system details
            </div>
            <pre className="mono">{draft.system ? system : 'Not included'}</pre>
          </div>
          <Switch on={draft.system} labelledBy="fb-sys" onChange={(v) => set({ system: v })} />
        </div>
        {error.send ? (
          <span className="hint err" role="alert">
            {error.send}
          </span>
        ) : null}
      </div>
      <div className="dlg-ft">
        {user ? <span className="hint fb-as">Sent as {user.name}</span> : null}
        <button type="button" className="btn gh" disabled={busy} onClick={onClose}>
          Cancel
        </button>
        <button type="submit" className="btn pri" disabled={busy}>
          {busy ? 'Sending…' : 'Send feedback'}
        </button>
      </div>
      {view !== null && images.length ? (
        <ImageViewer
          images={images.map((f) => `data:${f.type};base64,${f.data}`)}
          at={Math.min(view, images.length - 1)}
          onMove={setView}
          onClose={() => setView(null)}
        />
      ) : null}
    </form>
  )
}

export function FeedbackDialog({ report }: { report?: { title: string; log: string } }) {
  const actions = useActions()
  const account = useCloud()
  if (!account) return null
  return (
    <Dialog onClose={actions.closeModal} labelledBy="fb-t" className="fb-dlg pinned">
      <Form cloud={account.cloud} report={report} onClose={actions.closeModal} />
    </Dialog>
  )
}

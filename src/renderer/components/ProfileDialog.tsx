// Edit profile (#174): the name and the picture of the Wraithgrid account. A picked or dropped
// image is positioned in a round frame, then sent as a 256 × 256 JPEG.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useCloud, type CloudApi } from '../app/cloud'
import { useActions } from '../app/services'
import { nameProblem } from '../lib/auth-forms'
import {
  PHOTO_SIZE,
  PHOTO_TYPES,
  ZOOM_MAX,
  clampCrop,
  drawCrop,
  photoProblem,
  type Crop
} from '../lib/photo-crop'
import { Dialog } from './Dialog'
import { UserAvatar, useUserPhoto } from './UserAvatar'
import { IconClose } from './icons'

const FRAME = 240

function Position({
  img,
  onBack,
  onUse
}: {
  img: HTMLImageElement
  onBack: () => void
  onUse: (jpeg: string) => void
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const [crop, setCrop] = useState<Crop>({ zoom: 1, x: 0, y: 0 })
  const set = (next: Partial<Crop>): void =>
    setCrop((c) => clampCrop({ ...c, ...next }, img.naturalWidth, img.naturalHeight))
  useEffect(() => {
    const ctx = canvas.current?.getContext('2d')
    if (ctx) drawCrop(ctx, img, crop, FRAME * 2)
  }, [img, crop])
  const use = (): void => {
    const out = document.createElement('canvas')
    out.width = out.height = PHOTO_SIZE
    drawCrop(out.getContext('2d')!, img, crop, PHOTO_SIZE)
    onUse(out.toDataURL('image/jpeg', 0.9))
  }
  return (
    <>
      <div className="dlg-hd">
        <h2 id="prof-t">Position photo</h2>
      </div>
      <div className="dlg-bd prof-crop">
        <div
          className="prof-frame"
          tabIndex={0}
          role="img"
          aria-label="Photo position. Drag, or use the arrow keys."
          data-autofocus
          onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
          onPointerMove={(e) => {
            if (e.buttons) set({ x: crop.x + e.movementX / FRAME, y: crop.y + e.movementY / FRAME })
          }}
          onWheel={(e) => set({ zoom: crop.zoom - e.deltaY / 500 })}
          onKeyDown={(e) => {
            const by = {
              ArrowLeft: [-1, 0],
              ArrowRight: [1, 0],
              ArrowUp: [0, -1],
              ArrowDown: [0, 1]
            }[e.key]
            if (!by) return
            e.preventDefault()
            set({ x: crop.x + by[0]! * 0.02, y: crop.y + by[1]! * 0.02 })
          }}
        >
          <canvas ref={canvas} width={FRAME * 2} height={FRAME * 2} />
        </div>
        <label className="prof-zoom">
          Zoom
          <input
            type="range"
            min={1}
            max={ZOOM_MAX}
            step={0.01}
            value={crop.zoom}
            onChange={(e) => set({ zoom: Number(e.target.value) })}
          />
        </label>
      </div>
      <div className="dlg-ft">
        <button type="button" className="btn gh" onClick={onBack}>
          Back
        </button>
        <button type="button" className="btn pri" onClick={use}>
          Use photo
        </button>
      </div>
    </>
  )
}

function Form({ cloud, onClose }: { cloud: CloudApi; onClose: () => void }) {
  const user = useCloud()!.status!.user!
  const current = useUserPhoto()
  const file = useRef<HTMLInputElement>(null)
  const [name, setName] = useState(user.name)
  /** A new picture (data URL), or null for none; undefined leaves it as it is. */
  const [photo, setPhoto] = useState<string | null | undefined>(undefined)
  const [img, setImg] = useState<HTMLImageElement | null>(null)
  const [error, setError] = useState<{ photo?: string; name?: string; save?: string }>({})
  const [busy, setBusy] = useState(false)
  const [drag, setDrag] = useState(false)
  const [uploads, setUploads] = useState(false)
  useEffect(() => {
    let live = true
    void cloud.config().then((c) => live && setUploads(c?.uploads?.photos === true))
    return () => {
      live = false
    }
  }, [cloud])
  const shown = photo === undefined ? current : photo
  const has = photo === undefined ? user.image !== null : photo !== null
  const changed = name.trim() !== user.name || photo !== undefined

  const take = (f: File | undefined): void => {
    if (!f) return
    const problem = photoProblem(f.type, f.size)
    setError({ photo: problem ?? undefined })
    if (problem) return
    const r = new FileReader()
    r.onload = () => {
      const next = new Image()
      next.onload = () => setImg(next)
      next.onerror = () => setError({ photo: 'That image could not be read. Try another.' })
      next.src = String(r.result)
    }
    r.readAsDataURL(f)
  }

  const save = async (e: FormEvent): Promise<void> => {
    e.preventDefault()
    const problem = nameProblem(name)
    setError({ name: problem ?? undefined })
    if (problem || !changed || busy) return
    setBusy(true)
    const steps = [
      name.trim() !== user.name ? () => cloud.updateName(name.trim()) : null,
      photo === null ? () => cloud.photoRemove() : null,
      typeof photo === 'string' ? () => cloud.photoSet(photo.split(',', 2)[1]!) : null
    ]
    for (const step of steps) {
      const r = step ? await step() : null
      if (r && !r.ok) {
        setBusy(false)
        setError({ save: r.error })
        return
      }
    }
    onClose()
  }

  if (img)
    return (
      <Position
        img={img}
        onBack={() => setImg(null)}
        onUse={(jpeg) => {
          setPhoto(jpeg)
          setImg(null)
        }}
      />
    )
  return (
    <form onSubmit={(e) => void save(e)} noValidate>
      <div className="dlg-hd">
        <h2 id="prof-t">Edit profile</h2>
        <button type="button" className="icon-btn" aria-label="Close (Esc)" onClick={onClose}>
          <IconClose />
        </button>
      </div>
      <div className="dlg-bd">
        {uploads || has ? (
          <div
            className={`prof-photo${drag ? ' drag' : ''}`}
            onDragOver={(e) => {
              if (!uploads || !e.dataTransfer.types.includes('Files')) return
              e.preventDefault()
              setDrag(true)
            }}
            onDragLeave={() => setDrag(false)}
            onDrop={(e) => {
              e.preventDefault()
              setDrag(false)
              if (uploads) take(e.dataTransfer.files[0])
            }}
          >
            <UserAvatar name={name} size={76} photo={shown} />
            <div>
              <div className="prof-acts">
                {uploads ? (
                  <button
                    type="button"
                    className="btn"
                    disabled={busy}
                    onClick={() => file.current?.click()}
                  >
                    {has ? 'Change photo' : 'Upload photo'}
                  </button>
                ) : null}
                {has ? (
                  <button
                    type="button"
                    className="btn gh"
                    disabled={busy}
                    onClick={() => setPhoto(user.image === null ? undefined : null)}
                  >
                    Remove
                  </button>
                ) : null}
              </div>
              {uploads ? (
                <span className="hint">Or drop an image here. PNG, JPEG or WebP, up to 5 MB.</span>
              ) : null}
            </div>
            <input
              ref={file}
              type="file"
              hidden
              accept={PHOTO_TYPES.join(',')}
              onChange={(e) => {
                take(e.target.files?.[0])
                e.target.value = ''
              }}
            />
          </div>
        ) : null}
        {error.photo ? (
          <span className="hint err" role="alert">
            {error.photo}
          </span>
        ) : null}
        <label className="fld">
          <span className="lbl">Name</span>
          <input
            className="inpt sans"
            value={name}
            maxLength={100}
            autoComplete="name"
            disabled={busy}
            aria-invalid={!!error.name}
            data-autofocus
            onChange={(e) => {
              setName(e.target.value)
              setError({})
            }}
          />
          {error.name ? (
            <span className="hint err" role="alert">
              {error.name}
            </span>
          ) : null}
        </label>
        <label className="fld">
          <span className="lbl">Email</span>
          <input className="inpt sans" value={user.email} disabled />
        </label>
        {error.save ? (
          <span className="hint err" role="alert">
            {error.save}
          </span>
        ) : null}
      </div>
      <div className="dlg-ft">
        <button type="button" className="btn gh" disabled={busy} onClick={onClose}>
          Cancel
        </button>
        <button type="submit" className="btn pri" disabled={!changed || busy}>
          {busy ? 'Saving…' : 'Save'}
        </button>
      </div>
    </form>
  )
}

export function ProfileDialog() {
  const actions = useActions()
  const account = useCloud()
  if (!account?.status?.user) return null
  return (
    <Dialog onClose={actions.closeModal} labelledBy="prof-t" className="prof-dlg">
      <Form cloud={account.cloud} onClose={actions.closeModal} />
    </Dialog>
  )
}

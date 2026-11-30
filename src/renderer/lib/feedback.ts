// Send feedback (server#46): which files may go with it, and how they are named.
export const FILES_MAX = 5
export const FILE_BYTES = 5 * 1024 * 1024
const EXT = /\.(png|jpe?g|webp|gif|pdf|txt|log|md|json|zip)$/i
const IMAGE = /^image\/(png|jpeg|webp|gif)$/

export interface FeedbackFile {
  id: number
  name: string
  type: string
  size: number
  /** Base64, without the `data:` prefix. */
  data: string
}

export const isImage = (type: string): boolean => IMAGE.test(type)

export function sizeText(n: number): string {
  return n < 1048576 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1048576).toFixed(1)} MB`
}

/** A pasted picture has no real name: `screenshot-1.png`, then -2… */
export function fileName(name: string, type: string, taken: readonly string[]): string {
  if ((name && name !== 'image.png') || !isImage(type)) return name
  const ext = type.slice(6).replace('jpeg', 'jpg')
  let i = 1
  while (taken.includes(`screenshot-${i}.${ext}`)) i++
  return `screenshot-${i}.${ext}`
}

/** Why a file can't go with feedback, or null. */
export function fileProblem(name: string, size: number, count: number): string | null {
  if (!EXT.test(name)) return `${name || 'That item'} is not a supported type.`
  if (size === 0) return `${name} is empty.`
  if (size > FILE_BYTES) return `${name} is ${sizeText(size)}. The limit is 5 MB.`
  if (count >= FILES_MAX) return `You can attach up to ${FILES_MAX} files.`
  return null
}

/** What a user is writing, kept while the dialog is closed; gone once sent. */
export interface Draft {
  type: 'bug' | 'ui' | 'idea' | 'other'
  title: string
  details: string
  rating: number
  system: boolean
  files: FeedbackFile[]
}
export const emptyDraft = (): Draft => ({
  type: 'bug',
  title: '',
  details: '',
  rating: 0,
  system: true,
  files: []
})
let kept: Draft | null = null
export const takeDraft = (): Draft => kept ?? emptyDraft()
export const keepDraft = (d: Draft | null): void => {
  kept = d && (d.title || d.details || d.files.length) ? d : null
}

export const readBase64 = (f: Blob): Promise<string> =>
  new Promise((resolve, reject) => {
    const r = new FileReader()
    r.onload = () => resolve(String(r.result).split(',', 2)[1] ?? '')
    r.onerror = () => reject(r.error ?? new Error('could not read the file'))
    r.readAsDataURL(f)
  })

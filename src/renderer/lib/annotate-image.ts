// Preview annotations (#171): the screenshot the chat gets, with each note's box and number
// drawn on it (browser canvas; where they go is `markerSpots`, unit-tested).
import { CHAT_IMAGE_MAX, type ChatImage } from '@shared/chat'
import { markerSpots, type AnnotateRect } from '@shared/annotate'

/** The marker colour, here and over the live page (ui.css `.pv-ann-*`). */
export const MARK_COLOR = '#f43f5e'

function load(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image()
    img.onload = () => resolve(img)
    img.onerror = () => reject(new Error('The screenshot could not be read.'))
    img.src = src
  })
}

/** `shot` (the page's viewport, `viewportWidth` CSS px wide) with numbered markers on it. */
export async function drawMarkers(
  shot: ChatImage,
  marks: { n: number; rect: AnnotateRect | null }[],
  viewportWidth: number
): Promise<ChatImage> {
  const img = await load(`data:${shot.mediaType};base64,${shot.data}`)
  const canvas = document.createElement('canvas')
  canvas.width = img.naturalWidth
  canvas.height = img.naturalHeight
  const ctx = canvas.getContext('2d')
  if (!ctx) return shot
  ctx.drawImage(img, 0, 0)
  const scale = viewportWidth > 0 ? img.naturalWidth / viewportWidth : 1
  const k = Math.max(1, scale)
  const radius = 12 * k
  const spots = markerSpots(marks, scale, { width: canvas.width, height: canvas.height }, radius)
  for (const s of spots) {
    ctx.fillStyle = 'rgba(244, 63, 94, 0.10)'
    ctx.fillRect(s.box.x, s.box.y, s.box.width, s.box.height)
    ctx.strokeStyle = MARK_COLOR
    ctx.lineWidth = 2 * k
    ctx.strokeRect(s.box.x, s.box.y, s.box.width, s.box.height)
  }
  for (const s of spots) {
    ctx.beginPath()
    ctx.arc(s.cx, s.cy, radius, 0, Math.PI * 2)
    ctx.fillStyle = MARK_COLOR
    ctx.shadowColor = 'rgba(0, 0, 0, 0.35)'
    ctx.shadowBlur = 4 * k
    ctx.fill()
    ctx.shadowBlur = 0
    ctx.lineWidth = 2 * k
    ctx.strokeStyle = '#ffffff'
    ctx.stroke()
    ctx.fillStyle = '#ffffff'
    ctx.font = `700 ${13 * k}px system-ui, sans-serif`
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    ctx.fillText(String(s.n), s.cx, s.cy + 0.5 * k)
  }
  const png = canvas.toDataURL('image/png').split(',')[1] ?? ''
  if (png.length < CHAT_IMAGE_MAX) return { mediaType: 'image/png', data: png }
  return { mediaType: 'image/jpeg', data: canvas.toDataURL('image/jpeg', 0.85).split(',')[1] ?? '' }
}

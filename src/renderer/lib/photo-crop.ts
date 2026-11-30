// Cropping a profile picture to a square (#174): where the picture sits in the frame, kept so it
// always covers it. Offsets are fractions of the frame.
export interface Crop {
  zoom: number
  x: number
  y: number
}
export const ZOOM_MAX = 4
export const PHOTO_SIZE = 256
export const PHOTO_FILE_MAX = 5 * 1024 * 1024
export const PHOTO_TYPES = ['image/png', 'image/jpeg', 'image/webp']

export function clampCrop(c: Crop, width: number, height: number): Crop {
  const zoom = Math.min(ZOOM_MAX, Math.max(1, c.zoom))
  const short = Math.min(width, height)
  const reach = (side: number): number => Math.max(0, ((side / short) * zoom - 1) / 2)
  const within = (v: number, max: number): number => Math.min(max, Math.max(-max, v))
  return { zoom, x: within(c.x, reach(width)), y: within(c.y, reach(height)) }
}

/** Draws the picture into an n × n canvas as the crop shows it. */
export function drawCrop(
  ctx: CanvasRenderingContext2D,
  img: HTMLImageElement,
  c: Crop,
  n: number
): void {
  const k = (n / Math.min(img.naturalWidth, img.naturalHeight)) * c.zoom
  const w = img.naturalWidth * k
  const h = img.naturalHeight * k
  ctx.fillStyle = '#ffffff'
  ctx.fillRect(0, 0, n, n)
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(img, (n - w) / 2 + c.x * n, (n - h) / 2 + c.y * n, w, h)
}

/** Why a file can't be a profile picture, or null when it can. */
export function photoProblem(type: string, size: number): string | null {
  if (!PHOTO_TYPES.includes(type)) return 'That file is not a PNG, JPEG or WebP image.'
  if (size > PHOTO_FILE_MAX)
    return `That image is ${(size / 1048576).toFixed(1)} MB. Choose one up to 5 MB.`
  return null
}

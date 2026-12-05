// Voice typing's recording state (#185), drawn over the box's input row like Claude Desktop's mic:
// a live waveform, the time, ✕ to throw it away and ✓ to write it down. The box underneath keeps
// its text and caret; it changes once, on ✓. The live words show faintly above the waveform.
import { useEffect, useRef, useState } from 'react'
import { IconCheck, IconClose } from '../icons'
import { clock, liveTail, pushLevel } from '../../lib/voice'

/** How often the waveform takes a reading: it scrolls even while the level holds. */
const WAVE_TICK_MS = 90

export function VoiceRecorder({
  since,
  level,
  live,
  transcribing,
  onCancel,
  onDone
}: {
  /** When recording started (ms). */
  since: number
  /** The mic level, 0–1. */
  level: number
  /** What Whisper has read so far. */
  live: string
  /** ✓ was pressed: the waveform settles while the words are written down. */
  transcribing: boolean
  onCancel: () => void
  onDone: () => void
}) {
  const [bars, setBars] = useState<number[]>([])
  const [now, setNow] = useState(() => Date.now())
  const latest = useRef(level)
  useEffect(() => {
    latest.current = level
  }, [level])
  useEffect(() => {
    if (transcribing) return
    const t = setInterval(() => {
      setBars((b) => pushLevel(b, latest.current))
      setNow(Date.now())
    }, WAVE_TICK_MS)
    return () => clearInterval(t)
  }, [transcribing])
  const tail = liveTail(live)
  return (
    <div
      className={`cc-rec${transcribing ? ' settling' : ''}`}
      role="group"
      aria-label="Voice typing"
    >
      <div className="cc-rec-main">
        {tail ? (
          <div className="cc-rec-live" aria-hidden="true">
            {tail}
          </div>
        ) : null}
        <div className="cc-rec-wave" aria-hidden="true">
          {bars.map((b, i) => (
            <i key={i} style={{ transform: `scaleY(${Math.max(0.08, b)})` }} />
          ))}
        </div>
      </div>
      <span className="cc-rec-status" role="status" aria-live="polite">
        {transcribing ? (
          <>
            <span className="cc-rec-spin" aria-hidden="true" />
            Transcribing…
          </>
        ) : (
          <span className="cc-rec-time">{clock(now - since)}</span>
        )}
      </span>
      <button
        className="cc-rec-btn cancel"
        aria-label="Cancel voice typing (Esc)"
        title="Cancel (Esc)"
        disabled={transcribing}
        onClick={onCancel}
      >
        <IconClose small />
      </button>
      <button
        className="cc-rec-btn done"
        aria-label="Done: write it down (Enter)"
        title="Done (Enter)"
        disabled={transcribing}
        onClick={onDone}
      >
        <IconCheck small />
      </button>
    </div>
  )
}

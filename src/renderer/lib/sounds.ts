// The notification sounds (#174): short tones made here, so no files are shipped.
import type { Prefs } from '@shared/prefs'

const TONES: Record<Exclude<Prefs['notifySound'], 'none'>, number[]> = {
  soft: [520],
  chime: [660, 990]
}

export function playSound(sound: Prefs['notifySound']): void {
  if (sound === 'none') return
  try {
    const ctx = new AudioContext()
    const gain = ctx.createGain()
    gain.connect(ctx.destination)
    TONES[sound].forEach((hz, i) => {
      const o = ctx.createOscillator()
      o.frequency.value = hz
      o.connect(gain)
      o.start(ctx.currentTime + i * 0.13)
      o.stop(ctx.currentTime + 0.3 + i * 0.13)
    })
    gain.gain.setValueAtTime(0.06, ctx.currentTime)
    gain.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + 0.6)
    setTimeout(() => void ctx.close(), 900)
  } catch {
    // No audio device: the notification itself still shows.
  }
}

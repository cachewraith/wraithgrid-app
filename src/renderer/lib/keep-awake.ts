// Keep the computer awake while agents work (settings, `keepAwake`): tells main when to hold
// sleep off. Short gaps (a terminal pausing between lines) don't let go of it.
import type { PaneStatus } from '@shared/types'

/** How long after the last work it is let go. */
export const AWAKE_GRACE_MS = 30_000

export const isWorking = (s: PaneStatus): boolean => s === 'running' || s === 'background'

export class KeepAwake {
  private until = 0
  private sent: boolean | null = null

  constructor(private readonly tell: (on: boolean) => void) {}

  update(on: boolean, working: boolean, now: number): void {
    if (working) this.until = now + AWAKE_GRACE_MS
    const want = on && now < this.until
    if (want === this.sent) return
    this.sent = want
    this.tell(want)
  }
}

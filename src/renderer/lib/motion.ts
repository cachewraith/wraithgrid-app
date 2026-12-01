/** The theme or the system asks for no motion. */
export const motionReduced = (): boolean =>
  window.matchMedia('(prefers-reduced-motion: reduce)').matches ||
  document.documentElement.dataset.motion === 'reduced' ||
  document.documentElement.dataset.motion === 'off'

/** A duration under the Animations speed (`--motion-x`); 0 with motion off. */
export function motionMs(ms: number): number {
  if (motionReduced()) return 0
  const x = Number(getComputedStyle(document.documentElement).getPropertyValue('--motion-x'))
  return ms * (Number.isFinite(x) && x > 0 ? x : 1)
}

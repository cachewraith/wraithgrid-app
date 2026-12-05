/**
 * Usage statistics (Settings → Share usage statistics): counts one event for the Wraithgrid
 * server. Main drops it when signed out or the setting is off. Names are fixed strings the app
 * picks (`cli.claude`, `feature.chat.send`, `screen.settings.data`, `error.chat.start`); never
 * put user content (titles, paths, messages) in one.
 */
const NAME = /^(cli|feature|screen|error)\.[a-z0-9][a-z0-9_.-]{0,62}$/

/** Lowercases and swaps anything outside the allowed characters for `-` (ids from config). */
export function eventName(group: 'cli' | 'feature' | 'screen' | 'error', name: string): string {
  const clean = name
    .toLowerCase()
    .replace(/[^a-z0-9_.-]+/g, '-')
    .replace(/^[^a-z0-9]+/, '')
    .slice(0, 63)
  return `${group}.${clean}`
}

export function track(name: string): void {
  if (!NAME.test(name)) return
  try {
    // Absent in unit tests and the Electron build's older preloads.
    const api = (globalThis as { wraith?: { usage?: { track?: (n: string) => void } } }).wraith
    api?.usage?.track?.(name)
  } catch {
    // Statistics never break the app.
  }
}

// Settings as a file (#174): looks, options and shortcuts. Never logins, accounts or projects,
// and never a path, binary or permission: an imported file can't make Wraithgrid run anything
// or ask less.
import { settingsSchema } from '@shared/schema'
import type { Settings } from '@shared/types'

const KEYS = [
  'fontFamily',
  'fontSize',
  'uiZoom',
  'theme',
  'themeDark',
  'themeLight',
  'accent',
  'terminalPalette',
  'checkUpdatesOnLaunch',
  'notifyPanes',
  'autoSwitchMode',
  'autoSwitchAt',
  'gpuTerminal',
  'onWindowClose',
  'chatModel',
  'chatEffort',
  'shortcuts',
  'prefs'
] as const satisfies readonly (keyof Settings)[]

/** Of `prefs`: a path, and what changes the computer's own start. */
const OWN_PREFS: readonly string[] = ['worktreeFolder', 'openAtLogin', 'startInTray']

/** `keep`: where this computer's own options come from. */
const pick = (s: Record<string, unknown>, keep?: Settings): Record<string, unknown> => {
  const out = Object.fromEntries(KEYS.filter((k) => k in s).map((k) => [k, s[k]]))
  if (typeof out.prefs !== 'object' || out.prefs === null) return out
  const prefs: Record<string, unknown> = { ...out.prefs }
  for (const k of OWN_PREFS) {
    if (keep) prefs[k] = keep.prefs[k as keyof Settings['prefs']]
    else delete prefs[k]
  }
  return { ...out, prefs }
}

export function exportSettings(s: Settings): string {
  return `${JSON.stringify({ wraithgridSettings: 1, settings: pick({ ...s }) }, null, 2)}\n`
}

/** The settings the file holds over the current ones, or what is wrong with it. */
export function importSettings(
  text: string,
  current: Settings
): { ok: true; settings: Settings } | { ok: false; error: string } {
  let raw: unknown
  try {
    raw = JSON.parse(text)
  } catch {
    return { ok: false, error: 'That file is not a settings backup.' }
  }
  const o = typeof raw === 'object' && raw !== null ? (raw as Record<string, unknown>) : {}
  const from = o.settings
  if (o.wraithgridSettings !== 1 || typeof from !== 'object' || from === null)
    return { ok: false, error: 'That file is not a settings backup.' }
  const r = settingsSchema.safeParse({
    ...current,
    ...pick(from as Record<string, unknown>, current)
  })
  return r.success
    ? { ok: true, settings: r.data as Settings }
    : { ok: false, error: 'Some settings in that file are not valid.' }
}

/** Every option back to its default; accounts, folders, projects, paths and permissions stay. */
export function resetSettings(current: Settings): Settings {
  const fresh = settingsSchema.parse({}) as Settings
  return { ...current, ...(pick({ ...fresh }, current) as Partial<Settings>) }
}

// The model picker's tabs (#160): a long list from the CLI (claude offers a dozen) splits into
// "Latest" and one tab per family, so the menu stays short at any zoom. Families come from the
// CLI's own labels (`Opus 5.5` → Opus); a short list, or one that doesn't group, stays flat. Pure.
import type { ChatModel } from '@shared/chat'

/** Fewer models than this stay one list. */
export const MODEL_TABS_MIN = 9
const FAMILIES_MAX = 6

export interface ModelTab {
  id: string
  label: string
  models: ChatModel[]
}

/** `Opus` of `Opus 5.5`; null for the CLI's default entry or a one-word label. */
export function modelFamily(m: ChatModel): string | null {
  if (m.value === 'default') return null
  const words = m.label.trim().split(/\s+/)
  return words.length > 1 ? words[0]! : null
}

/**
 * Latest (the default entry, then each family's first model: the CLI lists newest first),
 * then one tab per family in the CLI's order; null when the list should stay flat.
 */
export function modelTabs(models: ChatModel[]): ModelTab[] | null {
  if (models.length < MODEL_TABS_MIN) return null
  const families = new Map<string, ChatModel[]>()
  const other: ChatModel[] = []
  for (const m of models) {
    const f = modelFamily(m)
    if (f) families.set(f, [...(families.get(f) ?? []), m])
    else if (m.value !== 'default') other.push(m)
  }
  if (families.size < 2 || families.size > FAMILIES_MAX) return null
  const def = models.find((m) => m.value === 'default')
  const latest = [...(def ? [def] : []), ...[...families.values()].map((list) => list[0]!)]
  return [
    { id: 'latest', label: 'Latest', models: latest },
    ...[...families].map(([f, list]) => ({ id: f, label: f, models: list })),
    ...(other.length ? [{ id: 'other', label: 'Other', models: other }] : [])
  ]
}

/** The tab to open on: Latest when the chosen model is there, else its family's. */
export function tabOf(tabs: ModelTab[], value: string): string {
  return (tabs.find((t) => t.models.some((m) => m.value === value)) ?? tabs[0]!).id
}

/** Longer than this, a short model name is cut further. */
const SHORT_MAX = 12

/**
 * A model's name for a narrow message box: `Opus 4.7 (1M context)` → `Opus 4.7`,
 * `claude-sonnet-5` → `sonnet-5`, `gemini-3.8-flash-lite` → `gemini-3.8`. The chip's tooltip
 * keeps the whole name.
 */
export function shortModelLabel(label: string): string {
  const plain = label
    .replace(/\([^)]*\)/g, ' ')
    .replace(/^claude[\s-]+/i, '')
    .replace(/\s+/g, ' ')
    .trim()
  if (!plain) return label.trim()
  if (plain.length <= SHORT_MAX) return plain
  const words = plain.split(' ')
  if (words.length > 1) {
    const [first, second] = words as [string, string]
    return /^\d/.test(second) && first.length + second.length < SHORT_MAX
      ? `${first} ${second}`
      : first.slice(0, SHORT_MAX)
  }
  // One id: whole dash-separated parts while they fit.
  let out = ''
  for (const part of plain.split('-')) {
    const next = out ? `${out}-${part}` : part
    if (next.length > SHORT_MAX) break
    out = next
  }
  return out || plain.slice(0, SHORT_MAX)
}

// A proposed plan (claude's ExitPlanMode) drawn as a plan card instead of a tool line: its
// markdown, whether it is long enough to fold, and the name it downloads as. Pure, so it is
// tested without a window.
import { slugify } from '@shared/paths'
import type { ToolItem } from './chat-steps'

/** Lines of a plan shown before "Show full plan"; a plan only a little longer shows whole. */
export const PLAN_LINES = 12
const PLAN_FOLD_AT = PLAN_LINES + 4

/** claude's tool that ends plan mode with the plan it proposes. */
export function isPlanTool(name: string): boolean {
  return /^exit\s*plan\s*mode$/i.test(name.trim())
}

/** The `"plan"` string of tool input JSON, even when the JSON was clipped. */
function planFromJson(text: string): string | null {
  try {
    const v: unknown = JSON.parse(text)
    if (v && typeof v === 'object' && typeof (v as { plan?: unknown }).plan === 'string')
      return (v as { plan: string }).plan
  } catch {
    // Clipped (older views kept the input as JSON, 4000 characters at most): read what is there.
    const m = /"plan"\s*:\s*"((?:[^"\\]|\\.)*)/.exec(
      text.replace(/\n… \(\d+ more characters\)$/, '')
    )
    if (m) {
      try {
        return JSON.parse(`"${m[1]!.replace(/\\u?[0-9a-fA-F]{0,3}$|\\$/, '')}"`) as string
      } catch {
        return null
      }
    }
  }
  return null
}

/** The plan's markdown when the item is a proposed plan; null for any other tool. */
export function planOf(it: ToolItem): string | null {
  if (!isPlanTool(it.name)) return null
  const text = it.preview?.type === 'code' ? it.preview.text : ''
  // The adapters send the markdown itself; views saved before sent the input as JSON.
  const plan = text.trimStart().startsWith('{') ? (planFromJson(text) ?? text) : text
  return plan.trim() ? plan : it.subtitle.trim() ? it.subtitle : null
}

/** Long enough to fold to its first lines. */
export function planIsLong(plan: string): boolean {
  return plan.split('\n').length > PLAN_FOLD_AT || plan.length > PLAN_FOLD_AT * 100
}

/** `plan-<chat title>.md`; `plan.md` when the title leaves nothing. */
export function planFileName(title: string): string {
  const slug = slugify(title).replace(/_/g, '-').replace(/-+/g, '-').replace(/-$/, '')
  return slug ? `plan-${slug}.md` : 'plan.md'
}

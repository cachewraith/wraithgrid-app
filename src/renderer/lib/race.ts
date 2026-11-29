// Races (#168): one prompt to 2–4 agents, each on its own worktree branch `race/<slug>-<n>`
// from the same commit, compared side by side, then one kept. Pure: the store runs them,
// RaceView draws them.
import type { DiffStat } from '@shared/ipc-contract'
import { slugify } from '@shared/paths'
import type { Race, RaceRunner, Workspace } from '@shared/types'
import type { ChatThread } from './chat-thread'

/** `fix-the-login-form` from the prompt's first words (≤ 24 characters), else `race`. */
export function raceSlug(prompt: string): string {
  const words = prompt.trim().split(/\s+/).slice(0, 5).join(' ')
  const s = slugify(words).replace(/_/g, '-').slice(0, 24).replace(/-+$/, '')
  return s || 'race'
}

export function raceBranch(slug: string, n: number): string {
  return `race/${slug}-${n}`
}

/** The commit message for what a kept runner left uncommitted. */
export function keepMessage(prompt: string): string {
  const line = prompt.trim().split('\n')[0]!.trim()
  return `Race: ${line.length > 60 ? `${line.slice(0, 59)}…` : line || 'kept runner'}`
}

/** The open race a pane runs in, if any. */
export function raceOfPane(ws: Pick<Workspace, 'races'>, paneId: string): Race | null {
  return ws.races.find((r) => r.runners.some((x) => x.paneId === paneId)) ?? null
}

/** The project's race still being decided (none kept yet), newest first. */
export function openRace(ws: Pick<Workspace, 'races'>): Race | null {
  return ws.races.findLast((r) => r.keptId === null) ?? null
}

export interface RunnerStats {
  /** Summed over its turns; null when the CLI reported none. */
  costUsd: number | null
  tokens: number | null
  /** Time spent working: its finished turns plus the one running now. */
  timeMs: number | null
  turns: number
}

/** What a runner's chat reported so far (claude reports cost; codex/agy tokens only). */
export function runnerStats(
  t: Pick<ChatThread, 'items' | 'turnStartedAt'>,
  now: number
): RunnerStats {
  let costUsd: number | null = null
  let tokens: number | null = null
  let timeMs: number | null = null
  let turns = 0
  for (const it of t.items) {
    if (it.kind !== 'turn') continue
    turns++
    if (it.costUsd !== null) costUsd = (costUsd ?? 0) + it.costUsd
    if (it.tokens != null) tokens = (tokens ?? 0) + it.tokens
    if (it.durationMs !== null) timeMs = (timeMs ?? 0) + it.durationMs
  }
  if (t.turnStartedAt !== null) timeMs = (timeMs ?? 0) + Math.max(0, now - t.turnStartedAt)
  return { costUsd, tokens, timeMs, turns }
}

export interface DiffTotals {
  files: number
  added: number
  removed: number
}

/** Files changed and lines added/removed; a binary file counts as a file only. */
export function diffTotals(files: readonly DiffStat[]): DiffTotals {
  return files.reduce<DiffTotals>(
    (t, f) => ({
      files: t.files + 1,
      added: t.added + Math.max(0, f.added),
      removed: t.removed + Math.max(0, f.removed)
    }),
    { files: 0, added: 0, removed: 0 }
  )
}

/** `0:42`, `12:05`, `1:02:09`. */
export function clockTime(ms: number): string {
  const s = Math.floor(ms / 1000)
  const h = Math.floor(s / 3600)
  const m = Math.floor((s % 3600) / 60)
  const ss = String(s % 60).padStart(2, '0')
  return h ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`
}

/** `$0.42`, `12.3k tokens`, or '–' when the CLI said nothing. */
export function costLine(s: Pick<RunnerStats, 'costUsd' | 'tokens'>): string {
  if (s.costUsd !== null)
    return `$${s.costUsd < 0.01 && s.costUsd > 0 ? '<0.01' : s.costUsd.toFixed(2)}`
  if (s.tokens !== null)
    return s.tokens >= 1000 ? `${(s.tokens / 1000).toFixed(1)}k tokens` : `${s.tokens} tokens`
  return '–'
}

/** What the cleanup after a keep offers for one runner; checked when nothing would be lost. */
export interface CleanupRow {
  runner: RaceRunner
  /** The kept one: merged already, so its folder can go too. */
  kept: boolean
  changed: number | null
  checked: boolean
}

/**
 * The others always, and the kept one when its branch was merged (kept as a pane: it stays).
 * Uncommitted work is never ticked by default: it would be lost.
 */
export function cleanupRows(
  race: Race,
  keptId: string,
  how: 'merge' | 'cherry-pick' | 'pane',
  changed: Record<string, number | null>
): CleanupRow[] {
  return race.runners
    .filter((r) => r.id !== keptId || how !== 'pane')
    .map((runner) => {
      const n = changed[runner.id] ?? null
      return {
        runner,
        kept: runner.id === keptId,
        changed: n,
        checked: n === 0
      }
    })
}

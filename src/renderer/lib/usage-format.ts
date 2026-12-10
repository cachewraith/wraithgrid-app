// How usage numbers read: compact, never more precise than useful.

import { AGENT_CLI_SPECS, type AgentCli } from '@shared/agent-clis'
import type { Config } from '@shared/types'
import { clockTime } from './time'

/** `$0.14`, `$12.40`, `$1.2K`; tiny amounts read `<$0.01`. */
export function fmtCost(usd: number): string {
  if (usd <= 0) return '$0'
  if (usd < 0.01) return '<$0.01'
  if (usd < 1000) return `$${usd.toFixed(2)}`
  return `$${(usd / 1000).toFixed(usd < 10_000 ? 1 : 0)}K`
}

/** `940`, `12.9K`, `1.2M`. */
export function fmtTokens(n: number): string {
  if (n < 1000) return String(Math.round(n))
  if (n < 1_000_000) return `${(n / 1000).toFixed(n < 10_000 ? 1 : 0)}K`
  return `${(n / 1_000_000).toFixed(n < 10_000_000 ? 1 : 0)}M`
}

/** Time until `at`: `2h 14m`, `42m 10s`, `3d 4h`; `now` once it has passed. */
export function fmtUntil(at: number, now: number): string {
  const s = Math.max(0, Math.round((at - now) / 1000))
  if (s === 0) return 'now'
  const d = Math.floor(s / 86_400)
  const h = Math.floor((s % 86_400) / 3600)
  const m = Math.floor((s % 3600) / 60)
  if (d > 0) return `${d}d ${h}h`
  if (h > 0) return `${h}h ${m}m`
  return `${m}m ${s % 60}s`
}

/** The day a window resets, day first whatever the locale (#190): `06 Dec`. */
export function fmtDayMonth(at: number, locale?: string): string {
  const parts = new Intl.DateTimeFormat(locale, { day: '2-digit', month: 'short' }).formatToParts(
    new Date(at)
  )
  const part = (t: Intl.DateTimeFormatPartTypes): string =>
    parts.find((p) => p.type === t)?.value.replace(/\.$/, '') ?? ''
  return `${part('day')} ${part('month')}`
}

/** A reset more than a day away (#190): `06 Dec at 02:59 PM`, the clock as the locale writes it. */
export function fmtResetAt(at: number, locale?: string): string {
  const clock = clockTime(at, {}, undefined, locale)
  return `${fmtDayMonth(at, locale)} at ${clock}`
}

/** "resets in 2h 13m" (minutes only: the screen updates every 30s) within a day; else "resets 06 Dec at 02:59 PM" (#190). */
export function resetLabel(at: number, now: number): string {
  const ms = at - now
  if (ms < 3_600_000) return `resets in ${Math.max(1, Math.ceil(ms / 60_000))}m`
  if (ms < 86_400_000) return `resets in ${fmtUntil(at, now)}`
  return `resets ${fmtResetAt(at)}`
}

export type Severity = 'ok' | 'warn' | 'err'

/** How full a limit is: under 70% fine, under 90% a warning, then serious. */
export function severity(utilization: number): Severity {
  return utilization >= 0.9 ? 'err' : utilization >= 0.7 ? 'warn' : 'ok'
}

/** Settings → Usage shows (`usageShows`): how much of a limit is used, or how much is left. */
export type UsageShows = 'used' | 'left'

/** A used percentage as the bars and labels show it. */
export function shownPct(usedPct: number, shows: UsageShows): number {
  return shows === 'left' ? Math.max(0, 100 - usedPct) : usedPct
}

type LimitConfig = Pick<Config, 'accounts' | 'workspaces' | 'settings'>

/** Accounts whose CLI reports plan limits (claude, codex; #53). */
export const limitAccounts = <A extends { cli: AgentCli }>(accounts: A[]): A[] =>
  accounts.filter((a) => AGENT_CLI_SPECS[a.cli].reportsLimits)

/**
 * Whose limits the top-bar pill and the sidebar row show: the focused pane's account when its
 * CLI reports limits (they are per account), else the default one, else the first such.
 */
export function limitAccountId(config: LimitConfig, focusedPaneId: string | null): string | null {
  const claude = limitAccounts(config.accounts)
  const isClaude = (id: string | null | undefined): id is string =>
    !!id && claude.some((a) => a.id === id)
  const focused = focusedPaneId
    ? config.workspaces.flatMap((w) => w.panes).find((p) => p.id === focusedPaneId)
    : undefined
  if (focused && !focused.shell && isClaude(focused.accountId)) return focused.accountId
  const def = config.settings.defaultAccountId
  return isClaude(def) ? def : (claude[0]?.id ?? null)
}

/**
 * Whose usage the sidebar shows: the account of the chat under the pointer, else of the focused
 * one, whatever its CLI reports; else the one new chats use. `from` says which it was.
 */
export function sideAccount(
  config: LimitConfig,
  hoverPaneId: string | null,
  focusedPaneId: string | null
): { id: string | null; from: 'hover' | 'focus' | 'new' } {
  const of = (paneId: string | null): string | null => {
    const p = paneId
      ? config.workspaces.flatMap((w) => w.panes).find((x) => x.id === paneId)
      : undefined
    return p && !p.shell && config.accounts.some((a) => a.id === p.accountId) ? p.accountId : null
  }
  const hover = of(hoverPaneId)
  if (hover) return { id: hover, from: 'hover' }
  const focus = of(focusedPaneId)
  if (focus) return { id: focus, from: 'focus' }
  return {
    id: config.settings.defaultAccountId ?? config.accounts[0]?.id ?? null,
    from: 'new'
  }
}

/** Whether the pill shows the focused chat's account or, with none, the one new chats use. */
export function limitIsFocused(config: LimitConfig, focusedPaneId: string | null): boolean {
  const id = limitAccountId(config, focusedPaneId)
  const focused = focusedPaneId
    ? config.workspaces.flatMap((w) => w.panes).find((p) => p.id === focusedPaneId)
    : undefined
  return !!id && !!focused && !focused.shell && focused.accountId === id
}

/**
 * Open panes per account, across every project (#49): each pane runs its own account, so
 * the account menu and Usage say which ones are in use. Plain shells run no account.
 */
export function panesPerAccount(config: Pick<Config, 'workspaces'>): Record<string, number> {
  const out: Record<string, number> = {}
  for (const p of config.workspaces.flatMap((w) => w.panes))
    if (!p.shell && p.accountId) out[p.accountId] = (out[p.accountId] ?? 0) + 1
  return out
}

/** `1 pane open`, `3 panes open`. */
export const panesOpen = (n: number): string => `${n} pane${n === 1 ? '' : 's'} open`

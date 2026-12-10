// Usage: what chat turns used (from the CLI's own reports), kept per day, account, project
// and chat in userData/usage.json; and each account's plan limits as the CLI last reported
// them (claude's `rate_limit_event`, codex's `account/rateLimits`). claude reports a cost;
// codex and agy only tokens (#53). Terminal panes are not measured: their output is a
// screen, not data. Pure functions, so main records and the renderer summarizes the same way.
import { z } from 'zod'

/** One limit window: how much of it is used (0–1) and when it starts over (ms). */
export interface UsageWindow {
  utilization: number
  resetsAt: number
}

export interface AccountLimits {
  fiveHour: UsageWindow | null
  sevenDay: UsageWindow | null
  /** When the CLI said so (ms). */
  at: number
}

/** What one turn used, from the CLI's `result`. */
export interface TurnUsage {
  model: string | null
  /** null: the CLI reports no cost (codex, agy); never guessed. */
  costUsd: number | null
  input: number
  output: number
  cacheRead: number
  cacheWrite: number
}

export interface UsageBucket {
  /** Local day, `YYYY-MM-DD`. */
  day: string
  accountId: string | null
  workspaceId: string | null
  paneId: string
  /** The chat's title when it last ran. */
  title: string
  /** The model the CLI said it ran; null in buckets written before it was kept. */
  model: string | null
  costUsd: number
  input: number
  output: number
  cacheRead: number
  cacheWrite: number
  turns: number
  /** Turns whose CLI reported no cost: their cost is unknown, not $0. */
  unpriced: number
}

export interface UsageData {
  buckets: UsageBucket[]
  limits: Record<string, AccountLimits>
}

export const USAGE_DAYS = 90
/** More than this in usage.json and it isn't read at all. */
export const USAGE_BUCKETS_MAX = 50_000
export const EMPTY_USAGE: UsageData = { buckets: [], limits: {} }
/** A model id longer than this is kept as null (unknown). */
export const USAGE_MODEL_MAX = 100

const num = z.number().finite().min(0).catch(0)
const windowSchema = z
  .object({ utilization: z.number().finite(), resetsAt: z.number().finite() })
  .nullable()
  .catch(null)
export const usageDataSchema = z.object({
  buckets: z
    .array(
      z.object({
        day: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
        accountId: z.string().max(64).nullable(),
        workspaceId: z.string().max(64).nullable(),
        paneId: z.string().min(1).max(64),
        title: z.string().max(200).catch(''),
        model: z.string().min(1).max(USAGE_MODEL_MAX).nullable().catch(null),
        costUsd: num,
        input: num,
        output: num,
        cacheRead: num,
        cacheWrite: num,
        turns: num,
        unpriced: num
      })
    )
    .max(USAGE_BUCKETS_MAX)
    .catch([]),
  limits: z
    .record(
      z.string().max(64),
      z.object({ fiveHour: windowSchema, sevenDay: windowSchema, at: z.number().finite() })
    )
    .catch({})
})

/** Local calendar day of `ms`, `YYYY-MM-DD`. */
export function dayKey(ms: number): string {
  const d = new Date(ms)
  const p = (n: number): string => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
}

/**
 * The local day `n` calendar days before `now`'s. By the calendar, not n × 24 h: across a
 * clock change that skips or repeats a day (#140). From noon, which every day has.
 */
export function dayKeyBefore(now: number, n: number): string {
  const d = new Date(now)
  d.setHours(12, 0, 0, 0)
  d.setDate(d.getDate() - n)
  return dayKey(d.getTime())
}

/** A turn's model as a bucket keeps it: the CLI's id, or null when missing or too long. */
export const bucketModel = (m: string | null): string | null =>
  m && m.length <= USAGE_MODEL_MAX ? m : null

/** Adds one turn to its day/account/project/chat/model bucket. */
export function addTurn(
  data: UsageData,
  t: {
    at: number
    accountId: string | null
    workspaceId: string | null
    paneId: string
    title: string
    usage: TurnUsage
  }
): UsageData {
  const day = dayKey(t.at)
  const u = t.usage
  const model = bucketModel(u.model)
  let found = false
  const buckets = data.buckets.map((b) => {
    if (
      b.day !== day ||
      b.paneId !== t.paneId ||
      b.accountId !== t.accountId ||
      b.workspaceId !== t.workspaceId ||
      b.model !== model
    )
      return b
    found = true
    return {
      ...b,
      title: t.title || b.title,
      costUsd: b.costUsd + (u.costUsd ?? 0),
      input: b.input + u.input,
      output: b.output + u.output,
      cacheRead: b.cacheRead + u.cacheRead,
      cacheWrite: b.cacheWrite + u.cacheWrite,
      turns: b.turns + 1,
      unpriced: b.unpriced + (u.costUsd === null ? 1 : 0)
    }
  })
  if (!found)
    buckets.push({
      day,
      accountId: t.accountId,
      workspaceId: t.workspaceId,
      paneId: t.paneId,
      title: t.title,
      model,
      costUsd: u.costUsd ?? 0,
      input: u.input,
      output: u.output,
      cacheRead: u.cacheRead,
      cacheWrite: u.cacheWrite,
      turns: 1,
      unpriced: u.costUsd === null ? 1 : 0
    })
  return { ...data, buckets }
}

/** Drops days older than `keepDays` (0: none), and the oldest past what a file may hold. */
export function pruneUsage(data: UsageData, now: number, keepDays = USAGE_DAYS): UsageData {
  const oldest = keepDays > 0 ? dayKeyBefore(now, keepDays - 1) : ''
  const buckets = data.buckets.filter((b) => b.day >= oldest).slice(-USAGE_BUCKETS_MAX)
  return { ...data, buckets }
}

/** Buckets are per local day: "24h" is today's, the others that many days up to today. */
export type UsageRange = '24h' | '7d' | '30d' | '90d'
export const RANGE_DAYS: Record<UsageRange, number> = { '24h': 1, '7d': 7, '30d': 30, '90d': 90 }

export interface UsageTotals {
  costUsd: number
  /** Everything sent and received, cache included. */
  tokens: number
  turns: number
  /** Of `turns`, those with no cost reported (codex, agy). */
  unpriced: number
}

/** Some of it has a known cost: else the cost reads "–", not $0. */
export const hasCost = (t: { turns: number; unpriced: number }): boolean => t.unpriced < t.turns

export interface UsageSummary {
  total: UsageTotals
  /** Per account: totals in the range, and cost per day (oldest first). */
  accounts: Record<string, UsageTotals & { daily: { day: string; costUsd: number }[] }>
  projects: (UsageTotals & { workspaceId: string | null })[]
  chats: {
    paneId: string
    title: string
    workspaceId: string | null
    costUsd: number
    turns: number
    unpriced: number
  }[]
}

const tokensOf = (b: UsageBucket): number => b.input + b.output + b.cacheRead + b.cacheWrite

/**
 * Totals for the range ending today. The per-day series always covers at least 7 days, so
 * "Today" still shows a week of trend.
 */
export function summarizeUsage(data: UsageData, range: UsageRange, now: number): UsageSummary {
  const days = RANGE_DAYS[range]
  const seriesDays = Math.max(days, 7)
  const series = Array.from({ length: seriesDays }, (_, i) => dayKeyBefore(now, seriesDays - 1 - i))
  const from = series[seriesDays - days]!
  const dayIndex = new Map(series.map((day, i) => [day, i]))
  const total: UsageTotals = { costUsd: 0, tokens: 0, turns: 0, unpriced: 0 }
  const accounts: UsageSummary['accounts'] = {}
  const projects = new Map<string | null, UsageTotals>()
  const chats = new Map<string, UsageSummary['chats'][number]>()
  for (const b of data.buckets) {
    if (b.day < series[0]!) continue
    const key = b.accountId ?? ''
    const a = (accounts[key] ??= {
      costUsd: 0,
      tokens: 0,
      turns: 0,
      unpriced: 0,
      daily: series.map((day) => ({ day, costUsd: 0 }))
    })
    const i = dayIndex.get(b.day)
    if (i !== undefined) a.daily[i]!.costUsd += b.costUsd
    if (b.day < from) continue
    a.costUsd += b.costUsd
    a.tokens += tokensOf(b)
    a.turns += b.turns
    a.unpriced += b.unpriced
    total.costUsd += b.costUsd
    total.tokens += tokensOf(b)
    total.turns += b.turns
    total.unpriced += b.unpriced
    const p = projects.get(b.workspaceId) ?? { costUsd: 0, turns: 0, tokens: 0, unpriced: 0 }
    projects.set(b.workspaceId, {
      costUsd: p.costUsd + b.costUsd,
      turns: p.turns + b.turns,
      tokens: p.tokens + tokensOf(b),
      unpriced: p.unpriced + b.unpriced
    })
    const c = chats.get(b.paneId) ?? {
      paneId: b.paneId,
      title: b.title,
      workspaceId: b.workspaceId,
      costUsd: 0,
      turns: 0,
      unpriced: 0
    }
    chats.set(b.paneId, {
      ...c,
      title: b.title || c.title,
      costUsd: c.costUsd + b.costUsd,
      turns: c.turns + b.turns,
      unpriced: c.unpriced + b.unpriced
    })
  }
  return {
    total,
    accounts,
    projects: [...projects]
      .map(([workspaceId, v]) => ({ workspaceId, ...v }))
      .sort((x, y) => y.costUsd - x.costUsd),
    chats: [...chats.values()].sort((x, y) => y.costUsd - x.costUsd).slice(0, 5)
  }
}

/** A window that has passed its reset time reads as empty: the CLI has not said more yet. */
export function liveWindow(w: UsageWindow | null, now: number): UsageWindow | null {
  if (!w) return null
  return w.resetsAt <= now ? { utilization: 0, resetsAt: w.resetsAt } : w
}

/** One row of a range's breakdown: an account, a model, or everything. */
export interface UsageRow {
  /** The account id or model; null: none recorded (an old bucket, a shell). */
  key: string | null
  input: number
  output: number
  cacheRead: number
  cacheWrite: number
  /** All four added up. */
  tokens: number
  costUsd: number
  turns: number
  unpriced: number
}

export interface UsageBreakdown {
  total: UsageRow
  /** Most expensive first, then most tokens. */
  accounts: UsageRow[]
  models: UsageRow[]
}

const emptyRow = (key: string | null): UsageRow => ({
  key,
  input: 0,
  output: 0,
  cacheRead: 0,
  cacheWrite: 0,
  tokens: 0,
  costUsd: 0,
  turns: 0,
  unpriced: 0
})

function addBucket(r: UsageRow, b: UsageBucket): void {
  r.input += b.input
  r.output += b.output
  r.cacheRead += b.cacheRead
  r.cacheWrite += b.cacheWrite
  r.tokens += tokensOf(b)
  r.costUsd += b.costUsd
  r.turns += b.turns
  r.unpriced += b.unpriced
}

/**
 * How much of the prompt came from the cache: read / (fresh input + read + written), 0–1.
 * Every CLI reports input without the cached part (codex's is taken apart in its adapter).
 * null with no prompt tokens at all.
 */
export function cacheHitRate(
  t: Pick<UsageRow, 'input' | 'cacheRead' | 'cacheWrite'>
): number | null {
  const prompt = t.input + t.cacheRead + t.cacheWrite
  return prompt > 0 ? t.cacheRead / prompt : null
}

/** The range's totals with the token kinds apart, per account and per model. */
export function usageBreakdown(data: UsageData, range: UsageRange, now: number): UsageBreakdown {
  const from = dayKeyBefore(now, RANGE_DAYS[range] - 1)
  const total = emptyRow(null)
  const accounts = new Map<string | null, UsageRow>()
  const models = new Map<string | null, UsageRow>()
  const into = (m: Map<string | null, UsageRow>, key: string | null): UsageRow => {
    let r = m.get(key)
    if (!r) m.set(key, (r = emptyRow(key)))
    return r
  }
  for (const b of data.buckets) {
    if (b.day < from) continue
    addBucket(total, b)
    addBucket(into(accounts, b.accountId), b)
    addBucket(into(models, b.model), b)
  }
  const order = (x: UsageRow, y: UsageRow): number => y.costUsd - x.costUsd || y.tokens - x.tokens
  return {
    total,
    accounts: [...accounts.values()].sort(order),
    models: [...models.values()].sort(order)
  }
}

// Records chat-turn usage and plan limits as the chat events pass through main, into
// userData/usage.json (as long as Settings says, written a moment after the last change). Nothing is sent
// anywhere: the CLI reported these numbers, or main polled the limits (usage-poll.ts).
import { readFile } from 'node:fs/promises'
import type { ChatEvent } from '@shared/chat'
import {
  EMPTY_USAGE,
  addTurn,
  pruneUsage,
  usageDataSchema,
  type AccountLimits,
  type UsageData
} from '@shared/usage'
import { writeFileAtomic } from './config-store'

export interface PaneOwner {
  accountId: string | null
  workspaceId: string | null
  title: string
}

export interface UsageStoreDeps {
  file: string
  /** Who a pane belongs to right now, from main's config copy. */
  owner(paneId: string): PaneOwner | null
  /** `usageKeepDays`; 0: everything. Not set: USAGE_DAYS. */
  keepDays?: () => number
  now?: () => number
  saveDelayMs?: number
  write?: (file: string, text: string) => Promise<void>
}

export class UsageStore {
  private data: UsageData = EMPTY_USAGE
  private timer: ReturnType<typeof setTimeout> | null = null
  private readonly now: () => number

  constructor(private readonly deps: UsageStoreDeps) {
    this.now = deps.now ?? Date.now
  }

  async load(): Promise<void> {
    try {
      const raw: unknown = JSON.parse(await readFile(this.deps.file, 'utf8'))
      const r = usageDataSchema.safeParse(raw)
      // Pruned as it is read and saved, not here: the config may not be loaded yet.
      if (r.success) this.data = r.data
    } catch {
      // No file yet, or a broken one: start empty (the next save replaces it).
    }
  }

  get(): UsageData {
    return pruneUsage(this.data, this.now(), this.deps.keepDays?.())
  }

  /** An account's limits from elsewhere than a chat turn (main's poll). */
  setLimits(accountId: string, limits: AccountLimits): void {
    this.data = { ...this.data, limits: { ...this.data.limits, [accountId]: limits } }
    this.scheduleSave()
  }

  onChatEvent(paneId: string, e: ChatEvent): void {
    if (e.t === 'limits') {
      const owner = this.deps.owner(paneId)
      if (!owner?.accountId) return
      this.data = { ...this.data, limits: { ...this.data.limits, [owner.accountId]: e.limits } }
      this.scheduleSave()
    } else if (e.t === 'turnEnd' && e.usage) {
      const owner = this.deps.owner(paneId)
      this.data = addTurn(this.data, {
        at: this.now(),
        accountId: owner?.accountId ?? null,
        workspaceId: owner?.workspaceId ?? null,
        paneId,
        title: owner?.title ?? '',
        usage: e.usage
      })
      this.scheduleSave()
    }
  }

  /** Writes now if a save is pending (quit). */
  async flush(): Promise<void> {
    if (!this.timer) return
    clearTimeout(this.timer)
    this.timer = null
    await this.save()
  }

  private scheduleSave(): void {
    if (this.timer) return
    this.timer = setTimeout(() => {
      this.timer = null
      void this.save()
    }, this.deps.saveDelayMs ?? 1500)
  }

  private async save(): Promise<void> {
    const text = JSON.stringify(this.get())
    await (this.deps.write ?? writeFileAtomic)(this.deps.file, text).catch(() => {})
  }
}

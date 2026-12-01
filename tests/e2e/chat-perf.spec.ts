import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test, type Page } from '@playwright/test'

// Long conversations (#178): what a switch, a first opening, scrolling and typing cost with 50,
// 400 and 1000 items. `WG_PERF=1` prints the numbers; the limits here are loose, for CI.
const ROOT = path.resolve(__dirname, '../..')
const MAIN = path.join(ROOT, 'out/main/index.js')
const FAKE_CLAUDE = path.join(ROOT, 'tests/fixtures/fake-claude.sh')

test.skip(process.platform === 'win32', 'POSIX-only fixture')

const LINE = 'Reading earlier output must stay possible, so every block of it is kept as it was. '
const PIXEL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='

/** Prose, code, tables, tool output and images, in the mix a working chat has. */
function items(n: number, tag: string): Record<string, unknown>[] {
  return Array.from({ length: n }, (_, i) => {
    const id = `${tag}-${i}`
    switch (i % 8) {
      case 0:
        return {
          kind: 'user',
          id,
          text: `Question ${i}: ${LINE}`,
          images: i % 16 ? 0 : 1,
          ...(i % 16 ? {} : { thumbs: [PIXEL] })
        }
      case 1:
      case 4:
        return {
          kind: 'assistant',
          id,
          text: `### Step ${i}\n\n${LINE.repeat(4)}\n\n- **one** \`${id}\`\n- two\n- three\n\n${LINE.repeat(2)}`
        }
      case 2:
      case 5:
      case 6:
        return {
          kind: 'tool',
          id,
          name: 'Bash',
          toolKind: i % 3 ? 'shell' : 'edit',
          subtitle: `run ${i}`,
          preview:
            i % 3
              ? { type: 'code', text: `command --with ${i}` }
              : {
                  type: 'diff',
                  path: 'a.ts',
                  before: `${LINE}\n`.repeat(12),
                  after: `${LINE}\n`.repeat(14)
                },
          output: `line of output ${i}\n`.repeat(60),
          isError: false,
          approval: null
        }
      case 3:
        return {
          kind: 'assistant',
          id,
          text: `\`\`\`ts\n${`const value${i} = compute(${i}) // ${LINE}\n`.repeat(24)}\`\`\`\n\n| a | b | c |\n|---|---|---|\n${`| ${i} | ${LINE} | x |\n`.repeat(8)}`
        }
      default:
        return { kind: 'turn', id, costUsd: 0.01, durationMs: 4000, error: null }
    }
  })
}

const SIZES = { short: 50, mid: 400, long: 1000 } as const
type Name = keyof typeof SIZES

interface Cost {
  paint: number
  longest: number
}

const median = (xs: number[]): number => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)]!

test('a switch to a long chat costs about what a short one does', async () => {
  test.setTimeout(180_000)
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-perf-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  fs.mkdirSync(path.join(home, 'proj'), { recursive: true })
  fs.mkdirSync(path.join(userData, 'chats'), { recursive: true })
  for (const [name, n] of Object.entries(SIZES))
    fs.writeFileSync(
      path.join(userData, 'chats', `p-${name}.json`),
      JSON.stringify({
        v: 1,
        sessionId: null,
        model: null,
        seq: n,
        models: [],
        items: items(n, name)
      })
    )
  fs.writeFileSync(
    path.join(userData, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: FAKE_CLAUDE,
      accounts: [
        {
          id: 'a-work',
          name: 'work',
          configDir: '~/.wraithgrid/accounts/work',
          color: '#7c5cff',
          signedIn: true,
          imported: false
        }
      ],
      workspaces: ['base', ...Object.keys(SIZES)].map((name) => ({
        id: `ws-${name}`,
        name,
        panes: [
          {
            id: `p-${name}`,
            accountId: 'a-work',
            cwd: '~/proj',
            args: [],
            shell: false,
            title: `chat ${name}`,
            view: 'chat'
          }
        ],
        layout: null
      })),
      activeWorkspace: 'ws-base',
      recentFolders: [],
      settings: { sidebarOpenProjects: ['base', ...Object.keys(SIZES)].map((n) => `ws-${n}`) }
    })
  )
  const app = await electron.launch({
    args: [MAIN],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: userData }
  })
  try {
    const win: Page = await app.firstWindow()
    await win.waitForSelector('.app .tb')
    await expect(win.locator('.side-chat', { hasText: 'chat long' })).toBeVisible()
    /** Click to the frame after the one it is painted in, and the longest task until then. */
    const go = (name: string): Promise<Cost> =>
      win.evaluate(async (title) => {
        const row = [...document.querySelectorAll<HTMLElement>('.side-chat')].find((r) =>
          r.textContent!.includes(title)
        )!
        const tasks: number[] = []
        const seen = new PerformanceObserver((l) =>
          l.getEntries().forEach((e) => tasks.push(e.duration))
        )
        seen.observe({ entryTypes: ['longtask'] })
        const t0 = performance.now()
        row.click()
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
        const paint = performance.now() - t0
        await new Promise((r) => setTimeout(r, 350))
        seen.disconnect()
        return { paint, longest: Math.max(0, ...tasks) }
      }, `chat ${name}`)

    // ---- First opening of each, from disk.
    const first = {} as Record<Name, Cost>
    for (const name of Object.keys(SIZES) as Name[]) {
      first[name] = await go(name)
      await expect(win.locator('section.pane:not(.hidden) .chat-it').last()).toBeVisible()
      await win.waitForTimeout(900)
      await go('base')
    }
    // ---- Back and forth.
    const again = {} as Record<Name, Cost>
    for (const name of Object.keys(SIZES) as Name[]) {
      const runs: Cost[] = []
      for (let i = 0; i < 7; i++) {
        runs.push(await go(name))
        await go('base')
      }
      again[name] = {
        paint: median(runs.map((r) => r.paint)),
        longest: median(runs.map((r) => r.longest))
      }
    }
    // ---- At its end when it shows, and it doesn't move after.
    await go('long')
    const scroll = win.locator('section.pane:not(.hidden) .chat-scroll')
    const gap = (): Promise<number> =>
      scroll.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop)
    expect(await gap()).toBeLessThan(2)
    // ---- Scrolling up through it, a frame at a time.
    const scrolling = await scroll.evaluate(async (el) => {
      const gaps: number[] = []
      const tasks: number[] = []
      const seen = new PerformanceObserver((l) =>
        l.getEntries().forEach((e) => tasks.push(e.duration))
      )
      seen.observe({ entryTypes: ['longtask'] })
      let last = performance.now()
      for (let i = 0; i < 90; i++) {
        el.scrollTop -= 240
        await new Promise((r) => requestAnimationFrame(r))
        const now = performance.now()
        gaps.push(now - last)
        last = now
      }
      await new Promise((r) => setTimeout(r, 100))
      seen.disconnect()
      gaps.sort((a, b) => a - b)
      // Frames depend on the machine's other work; the longest task is this window's own.
      return {
        median: gaps[45],
        p95: gaps[85],
        longest: Math.max(0, ...tasks)
      }
    })
    // ---- Typing.
    const typing = await win
      .locator('section.pane:not(.hidden) .cc-box textarea')
      .evaluate(async (box: HTMLTextAreaElement) => {
        const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!
        const took: number[] = []
        for (let i = 1; i <= 30; i++) {
          const t0 = performance.now()
          set.call(box, 'x'.repeat(i))
          box.dispatchEvent(new Event('input', { bubbles: true }))
          void box.offsetHeight
          took.push(performance.now() - t0)
          await new Promise((r) => requestAnimationFrame(r))
        }
        set.call(box, '')
        box.dispatchEvent(new Event('input', { bubbles: true }))
        return Math.max(...took)
      })
    const heap = await win.evaluate(
      () => (performance as unknown as { memory: { usedJSHeapSize: number } }).memory.usedJSHeapSize
    )
    const nodes = await win.evaluate(() => document.querySelectorAll('*').length)
    if (process.env.WG_PERF)
      console.log(
        JSON.stringify(
          { first, again, scrolling, typing, heapMb: Math.round(heap / 1e6), nodes },
          (_, v: unknown) => (typeof v === 'number' ? Math.round(v * 10) / 10 : v),
          1
        )
      )
    expect(again.long.paint).toBeLessThan(400)
    expect(again.long.paint).toBeLessThan(again.short.paint * 4 + 60)
    expect(scrolling.longest).toBeLessThan(120)
    expect(typing).toBeLessThan(120)
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

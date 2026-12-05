import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  _electron as electron,
  expect,
  test,
  type ElectronApplication,
  type Page
} from '@playwright/test'

// Long conversations (#178): what a switch, a first opening, scrolling and typing cost with 50,
// 400 and 1000 items, with six panes and two of them streaming, and the memory 20 long chats
// take. `WG_PERF=1` prints the numbers; the limits here are loose, for CI.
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
  /** Longest task (Chromium's longtask entries). */
  longest: number
  /** Longest gap between two frames, the same measure as in WebKit (no longtask there). */
  frame: number
}

const median = (xs: number[]): number => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)]!
const round = (_: string, v: unknown): unknown =>
  typeof v === 'number' ? Math.round(v * 10) / 10 : v

/** Projects of chat panes; `n` saved items per pane (0 = a new chat). */
type Projects = Record<string, { title: string; n: number }[]>

async function launch(projects: Projects): Promise<{ app: ElectronApplication; tmp: string }> {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-perf-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  fs.mkdirSync(path.join(home, 'proj'), { recursive: true })
  fs.mkdirSync(path.join(userData, 'chats'), { recursive: true })
  const id = (title: string): string => `p-${title.replace(/\W+/g, '-')}`
  for (const panes of Object.values(projects))
    for (const { title, n } of panes)
      if (n)
        fs.writeFileSync(
          path.join(userData, 'chats', `${id(title)}.json`),
          JSON.stringify({
            v: 1,
            sessionId: null,
            model: null,
            seq: n,
            models: [],
            items: items(n, id(title))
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
      workspaces: Object.entries(projects).map(([name, panes]) => ({
        id: `ws-${name}`,
        name,
        panes: panes.map(({ title }) => ({
          id: id(title),
          accountId: 'a-work',
          cwd: '~/proj',
          args: [],
          shell: false,
          title,
          view: 'chat'
        })),
        layout: null
      })),
      activeWorkspace: `ws-${Object.keys(projects)[0]}`,
      recentFolders: [],
      settings: { sidebarOpenProjects: Object.keys(projects).map((n) => `ws-${n}`) }
    })
  )
  const app = await electron.launch({
    args: [MAIN],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: userData }
  })
  return { app, tmp }
}

/** Click a chat in the sidebar: to the frame after the one it is painted in, the longest task. */
const go = (win: Page, title: string): Promise<Cost> =>
  win.evaluate(async (title) => {
    const row = [...document.querySelectorAll<HTMLElement>('.side-chat')].find((r) =>
      r.textContent!.includes(title)
    )!
    const tasks: number[] = []
    const seen = new PerformanceObserver((l) =>
      l.getEntries().forEach((e) => tasks.push(e.duration))
    )
    seen.observe({ entryTypes: ['longtask'] })
    const frame = (): Promise<number> => new Promise((r) => requestAnimationFrame(r))
    const t0 = performance.now()
    row.click()
    await frame()
    await frame()
    const paint = performance.now() - t0
    let last = performance.now()
    let gap = 0
    while (last - t0 < paint + 350) {
      await frame()
      const now = performance.now()
      gap = Math.max(gap, now - last)
      last = now
    }
    seen.disconnect()
    return { paint, longest: Math.max(0, ...tasks), frame: gap }
  }, title)

const medians = (runs: Cost[]): Cost => ({
  paint: median(runs.map((r) => r.paint)),
  longest: median(runs.map((r) => r.longest)),
  frame: median(runs.map((r) => r.frame))
})

/** The window's JS heap after a full garbage collection, in bytes. */
async function usedHeap(win: Page): Promise<number> {
  const cdp = await win.context().newCDPSession(win)
  await cdp.send('HeapProfiler.collectGarbage')
  const { usedSize } = await cdp.send('Runtime.getHeapUsage')
  await cdp.detach()
  return usedSize
}

/** Frame gaps while nothing is done: what this machine's display gives at best. */
const idle = (win: Page) =>
  win.evaluate(async () => {
    const gaps: number[] = []
    let last = performance.now()
    for (let i = 0; i < 60; i++) {
      await new Promise((r) => requestAnimationFrame(r))
      const now = performance.now()
      gaps.push(now - last)
      last = now
    }
    gaps.sort((a, b) => a - b)
    return { median: gaps[30], p95: gaps[57] }
  })

/** Scrolling up a frame at a time: frame gaps and the longest task. */
const scrollUp = (scroll: ReturnType<Page['locator']>) =>
  scroll.evaluate(async (el) => {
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
      over20: gaps.filter((g) => g > 20).length,
      longest: Math.max(0, ...tasks)
    }
  })

/** Typing 30 characters: the longest input-to-layout time. */
const typeIn = (box: ReturnType<Page['locator']>) =>
  box.evaluate(async (box: HTMLTextAreaElement) => {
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

test('a switch to a long chat costs about what a short one does', async () => {
  test.setTimeout(180_000)
  const { app, tmp } = await launch(
    Object.fromEntries(
      [['base', 0] as const, ['warm', 20] as const, ...Object.entries(SIZES)].map(([name, n]) => [
        name,
        [{ title: `chat ${name}`, n }]
      ])
    )
  )
  try {
    const win: Page = await app.firstWindow()
    await win.waitForSelector('.app .tb')
    await expect(win.locator('.side-chat', { hasText: 'chat long' })).toBeVisible()
    await win.waitForTimeout(1000)
    const still = await idle(win)
    // The session's first chat drawn pays for the code's first run: not what is measured.
    await go(win, 'chat warm')
    await expect(win.locator('section.pane:not(.hidden) .chat-it').last()).toBeVisible()
    await go(win, 'chat base')

    // ---- First opening of each, from disk.
    const first = {} as Record<Name, Cost>
    for (const name of Object.keys(SIZES) as Name[]) {
      first[name] = await go(win, `chat ${name}`)
      await expect(win.locator('section.pane:not(.hidden) .chat-it').last()).toBeVisible()
      await win.waitForTimeout(900)
      await go(win, 'chat base')
    }
    // ---- Back and forth.
    const again = {} as Record<Name, Cost>
    for (const name of Object.keys(SIZES) as Name[]) {
      const runs: Cost[] = []
      for (let i = 0; i < 7; i++) {
        runs.push(await go(win, `chat ${name}`))
        await go(win, 'chat base')
      }
      again[name] = medians(runs)
    }
    // ---- At its end when it shows, and it doesn't move after.
    await go(win, 'chat long')
    const scroll = win.locator('section.pane:not(.hidden) .chat-scroll')
    const gap = (): Promise<number> =>
      scroll.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop)
    expect(await gap()).toBeLessThan(2)
    // ---- A row answers on press, before its chat is drawn: in the same task, no render.
    const press = await win.evaluate(() => {
      const row = [...document.querySelectorAll<HTMLElement>('.side-chat')].find((r) =>
        r.textContent!.includes('chat mid')
      )!
      const before = getComputedStyle(row).backgroundColor
      row.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, button: 0 }))
      const pressed = getComputedStyle(row).backgroundColor
      window.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, button: 0 }))
      // Let go without a click (dragged off), it fades back: the class is gone at once.
      return { before, pressed, held: row.classList.contains('press') }
    })
    expect(press.pressed).not.toBe(press.before)
    expect(press.held).toBe(false)
    // ---- Scrolling up through it, a frame at a time.
    const scrolling = await scrollUp(scroll)
    // ---- Typing.
    const typing = await typeIn(win.locator('section.pane:not(.hidden) .cc-box textarea'))
    const heap = await usedHeap(win)
    const nodes = await win.evaluate(() => document.querySelectorAll('*').length)
    if (process.env.WG_PERF)
      console.log(
        JSON.stringify(
          { idle: still, first, again, scrolling, typing, heapMb: heap / 1e6, nodes },
          round,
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

// Heavy measurements (minutes each, six panes streaming): run with WG_PERF=1, not in every CI
// run, where a busy runner times out clicks rather than measuring anything (#178).
const heavy = process.env.WG_PERF ? test : test.skip

heavy('six long panes, two of them streaming, stay smooth', async () => {
  test.setTimeout(240_000)
  const six = Array.from({ length: 6 }, (_, i) => ({ title: `chat s${i + 1}`, n: 1000 }))
  const { app, tmp } = await launch({
    base: [{ title: 'chat base', n: 0 }],
    six,
    long: [{ title: 'chat long', n: 1000 }]
  })
  try {
    const win: Page = await app.firstWindow()
    await win.waitForSelector('.app .tb')
    const pane = (title: string) => win.locator(`section.pane[aria-label^="${title} pane,"]`)
    // Six panes fold the sidebar each time they show (useDenseSidebar): open it, then click.
    const to = async (title: string): Promise<Cost> => {
      await win.waitForTimeout(400)
      const row = win.locator('.side-chat', { hasText: title })
      if (!(await row.isVisible())) {
        await win.getByRole('button', { name: 'Expand sidebar' }).click()
        await expect(row).toBeVisible()
        await win.waitForTimeout(400)
      }
      return go(win, title)
    }
    await expect(win.locator('.side-chat', { hasText: 'chat long' })).toBeVisible()
    await to('chat s1')
    for (const { title } of six)
      await expect(pane(title).locator('.chat-it').last()).toBeVisible({ timeout: 20_000 })
    await to('chat long')
    await expect(win.locator('section.pane:not(.hidden) .chat-it').last()).toBeVisible()
    await to('chat s1')
    // Two of them answer for a minute or more, a word every 50 ms.
    for (const title of ['chat s1', 'chat s2']) {
      const box = pane(title).getByLabel('Message', { exact: true })
      await expect(box).toBeEditable({ timeout: 20_000 })
      await box.fill('long stream')
      await box.press('Enter')
    }
    for (const title of ['chat s1', 'chat s2'])
      await expect(pane(title).locator('.cmsg.agent.streaming')).toBeVisible({ timeout: 20_000 })
    await win.waitForTimeout(1500)
    // ---- Streaming alone, nothing touched: frames and tasks for three seconds.
    const streaming = await win.evaluate(async () => {
      const gaps: number[] = []
      const tasks: number[] = []
      const seen = new PerformanceObserver((l) =>
        l.getEntries().forEach((e) => tasks.push(e.duration))
      )
      seen.observe({ entryTypes: ['longtask'] })
      let last = performance.now()
      const end = last + 3000
      while (performance.now() < end) {
        await new Promise((r) => requestAnimationFrame(r))
        const now = performance.now()
        gaps.push(now - last)
        last = now
      }
      seen.disconnect()
      gaps.sort((a, b) => a - b)
      return {
        frames: gaps.length,
        p95: gaps[Math.floor(gaps.length * 0.95)],
        over20: gaps.filter((g) => g > 20).length,
        longest: Math.max(0, ...tasks)
      }
    })
    if (process.env.WG_PERF) console.log(JSON.stringify({ six: { streaming } }, round, 1))
    // ---- Switching away and back while both stream.
    const toLong: Cost[] = []
    const toSix: Cost[] = []
    for (let i = 0; i < 5; i++) {
      toLong.push(await to('chat long'))
      toSix.push(await to('chat s3'))
    }
    const switches = { toLong: medians(toLong), toSix: medians(toSix) }
    // ---- Scrolling and typing in a pane beside them.
    const scrolling = await scrollUp(pane('chat s3').locator('.chat-scroll'))
    const typing = await typeIn(pane('chat s4').locator('.cc-box textarea'))
    for (const title of ['chat s1', 'chat s2'])
      await expect(pane(title).locator('.cmsg.agent.streaming')).toBeVisible()
    if (process.env.WG_PERF)
      console.log(JSON.stringify({ six: { switches, scrolling, typing } }, round, 1))
    expect(switches.toLong.paint).toBeLessThan(400)
    expect(switches.toSix.paint).toBeLessThan(800)
    expect(streaming.longest).toBeLessThan(200)
    expect(typing).toBeLessThan(200)
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

heavy('memory after opening 20 long chats', async () => {
  test.setTimeout(240_000)
  const projects: Projects = { base: [{ title: 'chat base', n: 0 }] }
  for (let i = 1; i <= 20; i++) projects[`p${i}`] = [{ title: `chat m${i}.`, n: 400 }]
  const { app, tmp } = await launch(projects)
  try {
    const win: Page = await app.firstWindow()
    await win.waitForSelector('.app .tb')
    await expect(win.locator('.side-chat', { hasText: 'chat m20.' })).toBeVisible()
    const measure = async () => {
      const heap = await usedHeap(win)
      // The window's renderer process, as the OS counts it (KB).
      const metrics = await app.evaluate(({ app }) =>
        app.getAppMetrics().map((m) => ({ type: m.type, kb: m.memory.workingSetSize }))
      )
      const nodes = await win.evaluate(() => document.querySelectorAll('*').length)
      return {
        heapMb: heap / 1e6,
        rendererMb: Math.max(0, ...metrics.filter((m) => m.type === 'Tab').map((m) => m.kb)) / 1e3,
        allMb: metrics.reduce((a, m) => a + m.kb, 0) / 1e3,
        nodes
      }
    }
    await win.waitForTimeout(1500)
    const before = await measure()
    for (let i = 1; i <= 20; i++) {
      await go(win, `chat m${i}.`)
      await expect(win.locator('section.pane:not(.hidden) .chat-it').last()).toBeVisible()
      // Its older messages come in pieces while idle: let them all arrive.
      await win.waitForTimeout(1200)
    }
    await go(win, 'chat base')
    await win.waitForTimeout(1000)
    const after = await measure()
    if (process.env.WG_PERF) console.log(JSON.stringify({ memory: { before, after } }, round, 1))
    expect(after.heapMb).toBeLessThan(600)
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

/** Frames for three seconds while nothing is touched. */
const frames = (win: Page) =>
  win.evaluate(async () => {
    const gaps: number[] = []
    const tasks: number[] = []
    const seen = new PerformanceObserver((l) =>
      l.getEntries().forEach((e) => tasks.push(e.duration))
    )
    seen.observe({ entryTypes: ['longtask'] })
    let last = performance.now()
    const end = last + 3000
    while (performance.now() < end) {
      await new Promise((r) => requestAnimationFrame(r))
      const now = performance.now()
      gaps.push(now - last)
      last = now
    }
    seen.disconnect()
    gaps.sort((a, b) => a - b)
    return {
      frames: gaps.length,
      median: gaps[Math.floor(gaps.length / 2)],
      p95: gaps[Math.floor(gaps.length * 0.95)],
      longest: Math.max(0, ...tasks)
    }
  })

// The everyday case: one chat answering, with other projects' long chats opened earlier.
for (const others of [0, 20]) {
  heavy(`one long chat streaming, ${others} other long chats opened before`, async () => {
    test.setTimeout(240_000)
    const projects: Projects = { base: [{ title: 'chat base', n: 0 }] }
    for (let i = 1; i <= others; i++) projects[`p${i}`] = [{ title: `chat m${i}.`, n: 400 }]
    projects.live = [{ title: 'chat live', n: 400 }]
    const { app, tmp } = await launch(projects)
    try {
      const win: Page = await app.firstWindow()
      await win.waitForSelector('.app .tb')
      await expect(win.locator('.side-chat', { hasText: 'chat live' })).toBeVisible()
      for (let i = 1; i <= others; i++) {
        await go(win, `chat m${i}.`)
        await expect(win.locator('section.pane:not(.hidden) .chat-it').last()).toBeVisible()
        await win.waitForTimeout(1200)
      }
      await go(win, 'chat live')
      // Long enough for the others to give up their older messages (useDrawn's AWAY_MS).
      await win.waitForTimeout(others ? 33_000 : 3000)
      const pane = win.locator('section.pane[aria-label^="chat live pane,"]')
      const box = pane.getByLabel('Message', { exact: true })
      await expect(box).toBeEditable({ timeout: 20_000 })
      await box.fill('long stream')
      await box.press('Enter')
      await expect(pane.locator('.cmsg.agent.streaming')).toBeVisible({ timeout: 20_000 })
      await win.waitForTimeout(1500)
      const streaming = await frames(win)
      const nodes = await win.evaluate(() => document.querySelectorAll('*').length)
      if (process.env.WG_PROFILE) {
        const running = await win.evaluate(() => {
          const by = new Map<string, number>()
          for (const a of document.getAnimations()) {
            const t = (a.effect as KeyframeEffect | null)?.target as HTMLElement | null
            const name =
              (a as CSSAnimation).animationName ??
              (a as CSSTransition).transitionProperty ??
              a.constructor.name
            const k = `${a.constructor.name} ${name} on ${t?.tagName.toLowerCase()}.${[...(t?.classList ?? [])].join('.')}`
            by.set(k, (by.get(k) ?? 0) + 1)
          }
          return [...by].map(([k, n]) => `${n}x ${k}`)
        })
        console.log('ANIMATIONS\n' + running.join('\n'))
        await profile(win)
      }
      if (process.env.WG_PERF) console.log(JSON.stringify({ others, streaming, nodes }, round, 1))
      expect(streaming.longest).toBeLessThan(200)
    } finally {
      await app.close()
      fs.rmSync(tmp, { recursive: true, force: true })
    }
  })
}

/** WG_PROFILE=1: where three seconds of the page's main thread go (JS by function, then the
 *  browser's own steps), printed. Not an assertion: for finding what to fix. */
async function profile(win: Page): Promise<void> {
  const cdp = await win.context().newCDPSession(win)
  await cdp.send('Profiler.enable')
  await cdp.send('Profiler.setSamplingInterval', { interval: 200 })
  await cdp.send('Profiler.start')
  await win.waitForTimeout(3000)
  type Node = { id: number; callFrame: { functionName: string; url: string; lineNumber: number } }
  const { profile: p } = (await cdp.send('Profiler.stop')) as unknown as {
    profile: { nodes: Node[]; samples: number[]; timeDeltas: number[] }
  }
  const byId = new Map(p.nodes.map((n) => [n.id, n]))
  const self = new Map<string, number>()
  p.samples.forEach((id, i) => {
    const f = byId.get(id)!.callFrame
    const k = `${f.functionName || '(anon)'} ${f.url.split('/').pop()}:${f.lineNumber}`
    self.set(k, (self.get(k) ?? 0) + (p.timeDeltas[i] ?? 0) / 1000)
  })
  console.log(
    'JS SELF\n' +
      [...self]
        .sort((a, b) => b[1] - a[1])
        .slice(0, 30)
        .map(([k, v]) => `${v.toFixed(0)}ms ${k}`)
        .join('\n')
  )
  type Ev = { name: string; ph: string; tid: number; dur?: number; args?: { name?: string } }
  const events: Ev[] = []
  cdp.on('Tracing.dataCollected', (e) => events.push(...(e.value as unknown as Ev[])))
  const ended = new Promise((r) => cdp.once('Tracing.tracingComplete', r))
  await cdp.send('Tracing.start', {
    categories: 'devtools.timeline,disabled-by-default-devtools.timeline,v8',
    transferMode: 'ReportEvents'
  })
  await win.waitForTimeout(3000)
  await cdp.send('Tracing.end')
  await ended
  const main = events.find(
    (e) => e.name === 'thread_name' && e.args?.name === 'CrRendererMain'
  )?.tid
  const agg = new Map<string, number>()
  for (const e of events) {
    if (e.tid !== main || !e.dur || e.ph !== 'X') continue
    agg.set(e.name, (agg.get(e.name) ?? 0) + e.dur / 1000)
  }
  console.log(
    'MAIN THREAD (inclusive ms in 3 s)\n' +
      [...agg]
        .sort((a, b) => b[1] - a[1])
        .slice(0, 22)
        .map(([k, v]) => `${v.toFixed(0)}ms ${k}`)
        .join('\n')
  )
  await cdp.detach()
}

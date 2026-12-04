import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test, type Page } from '@playwright/test'

// Tool steps in a chat (#181) over the scripted stand-in for `claude -p`. `WG_STEP_SHOTS=<dir>`
// saves what each state looks like.
const ROOT = path.resolve(__dirname, '../..')
const MAIN = path.join(ROOT, 'out/main/index.js')
const FAKE_CLAUDE = path.join(ROOT, 'tests/fixtures/fake-claude.sh')
const SHOTS = process.env.WG_STEP_SHOTS

test.skip(process.platform === 'win32', 'POSIX-only fixture')

async function start(prefs: Record<string, unknown> = {}, saved?: unknown[]) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-steps-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  fs.mkdirSync(path.join(home, 'proj'), { recursive: true })
  fs.mkdirSync(path.join(userData, 'chats'), { recursive: true })
  if (saved)
    fs.writeFileSync(
      path.join(userData, 'chats', 'p-1.json'),
      JSON.stringify({ v: 1, sessionId: null, model: null, seq: 9, models: [], items: saved })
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
      workspaces: [
        {
          id: 'ws-main',
          name: 'main',
          panes: [
            {
              id: 'p-1',
              accountId: 'a-work',
              cwd: '~/proj',
              args: [],
              shell: false,
              title: 'steps',
              view: 'chat'
            }
          ],
          layout: { type: 'pane', paneId: 'p-1' }
        }
      ],
      activeWorkspace: 'ws-main',
      recentFolders: [],
      settings: { checkUpdatesOnLaunch: false, prefs }
    })
  )
  const app = await electron.launch({
    args: [MAIN],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: userData }
  })
  const win = await app.firstWindow()
  await win.waitForSelector('.app .tb')
  return { app, win, tmp, pane: win.locator('section.pane') }
}

const send = async (win: Page, text: string): Promise<void> => {
  const box = win.getByLabel('Message', { exact: true })
  await box.fill(text)
  await box.press('Enter')
}
const shot = async (win: Page, name: string): Promise<void> => {
  if (SHOTS) await win.screenshot({ path: path.join(SHOTS, `${name}.png`) })
}

test('steps: the last three while working, one line once done, opened again', async () => {
  const { app, win, pane, tmp } = await start()
  try {
    await send(win, 'many steps')
    // ---- Working: the last three stay; the running one counts from two seconds.
    const line = pane.getByRole('button', { name: /earlier steps/ })
    await expect(line).toHaveText('4 earlier steps')
    await expect(line).toHaveAttribute('aria-expanded', 'false')
    const running = pane.locator('.ct-running')
    await expect(running).toContainText('Running')
    await expect(running.locator('.ct-sub')).toHaveText('bun test --again')
    await expect(pane.locator('.chat-it.cstep:not(.folded)')).toHaveCount(3)
    await expect(running.locator('.ct-time')).toHaveText(/^[2-9]s$/, { timeout: 5000 })
    await expect(pane.locator('.chat-working')).toContainText('Working')
    // A failed step: its code and why. An edit: its lines.
    const failed = pane.locator('.ct-error')
    await expect(failed.locator('.ct-state')).toHaveText('exit 1')
    await expect(failed.locator('.ct-why')).toHaveText('error: expected 200, got 500')
    const edit = pane.locator('.ct', { hasText: 'Edited' })
    await expect(edit.locator('.ct-sub')).toHaveText('src/app.ts')
    await expect(edit.locator('.ct-dif')).toHaveText('+2−1')
    await shot(win, 'working')

    // ---- Done: one line, and the edited file under it.
    await expect(pane.locator('.cmsg.agent').last()).toContainText('All seven are done.')
    const done = pane.locator('.ct-run')
    await expect(done.locator('.ct-sum')).toHaveText('Ran 5 commands, read 1 file, 1 failed')
    await expect(done.locator('.ct-time')).toHaveText(/^\ds$/)
    await expect(pane.locator('.chat-it.cstep:not(.folded)')).toHaveCount(1)
    await expect(edit).toBeVisible()
    await expect(pane.locator('.folded .cstep-in[hidden="until-found"]')).toHaveCount(6)
    await shot(win, 'done')
    // Folded rows are out of the tab order: the line, then the edit.
    await done.focus()
    await win.keyboard.press('Tab')
    await expect(edit.locator('.ct-h')).toBeFocused()

    // ---- Opened from the keyboard: the rows, without the folder and without ticks.
    await done.focus()
    await win.keyboard.press('Enter')
    await expect(done).toHaveAttribute('aria-expanded', 'true')
    await expect(pane.locator('.chat-it.cstep:not(.folded)')).toHaveCount(7)
    await expect(pane.locator('.cstep-in[hidden]')).toHaveCount(0)
    await expect(pane.locator('.ct-sub')).toHaveText([
      'head -40 CHANGELOG.md',
      'git log --oneline -8',
      'src/app.ts',
      'psql -c x',
      'bun test',
      'src/app.ts',
      'bun test --again'
    ])
    await expect(pane.locator('.ct-dir')).toHaveText(['in backend/database'])
    await expect(pane.locator('.ct-done .ct-state')).toHaveCount(0)
    const heads = await pane
      .locator('.ct-h')
      .evaluateAll((els) =>
        els.map((e) => [(e as HTMLElement).offsetHeight, e.getBoundingClientRect().left])
      )
    expect(new Set(heads.map(String)).size).toBe(1)
    // Rows span the column, and their words line up.
    const [col, row, subs] = await pane.evaluate((el) => [
      el.querySelector<HTMLElement>('.chat-it.run-line')!.offsetWidth,
      el.querySelector<HTMLElement>('.chat-it.cstep')!.offsetWidth,
      [...el.querySelectorAll('.ct-sub')].map((x) => Math.round(x.getBoundingClientRect().left))
    ])
    expect(row).toBe(col)
    expect(new Set(subs).size).toBe(1)
    await shot(win, 'opened')
    // A step opens to its whole command and output, on one surface with Copy.
    const last = pane.locator('.ct', { hasText: 'bun test --again' })
    await expect(last.locator('.ct-h')).toHaveAttribute('title', /^cd \/.*&& bun test --again$/)
    await last.locator('.ct-h').click()
    await expect(last.locator('.ct-det .ct-code')).toContainText('cd /')
    await expect(last.locator('.ct-det .ct-out')).toHaveText('needle in the output')
    await expect(last.getByRole('button', { name: 'Copy step' })).toHaveCount(1)
    await win.waitForTimeout(250)
    await shot(win, 'step-open')

    // ---- In a narrow pane nothing is cut off or runs past the edge.
    const size = win.viewportSize()
    await win.setViewportSize({ width: 420, height: 800 })
    await win.waitForTimeout(400)
    expect(
      await pane.locator('.chat-col').evaluate((el) => {
        const edge = el.getBoundingClientRect().right
        return [...el.querySelectorAll('.ct-h, .ct-run, .ct-det')].every(
          (x) => x.getBoundingClientRect().right <= edge
        )
      })
    ).toBe(true)
    await shot(win, 'narrow')
    if (size) await win.setViewportSize(size)

    // ---- Closed, then found by the browser: it opens.
    await done.click()
    await expect(pane.locator('.folded .cstep-in[hidden]')).toHaveCount(6)
    await pane
      .locator('.folded .cstep-in')
      .first()
      .evaluate((el) => el.dispatchEvent(new Event('beforematch', { bubbles: true })))
    await expect(done).toHaveAttribute('aria-expanded', 'true')
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

test('steps: nothing folds while the reader is up in the chat, and settled ones stay', async () => {
  const prose = (id: string) => ({
    kind: 'assistant',
    id,
    text: 'Earlier output to read again. '.repeat(120)
  })
  const { app, win, pane, tmp } = await start({}, [prose('a-1'), prose('a-2'), prose('a-3')])
  try {
    await send(win, 'many steps')
    await expect(pane.locator('.ct-h').first()).toBeVisible()
    const scroll = pane.locator('.chat-scroll')
    await scroll.hover()
    await win.mouse.wheel(0, -700)
    await expect(pane.getByRole('button', { name: /Jump to latest|New messages/ })).toBeVisible()
    // The button can show before the wheel's own scroll lands: read where it came to rest.
    const rest = () =>
      scroll.evaluate(async (el) => {
        const frame = () => new Promise((r) => requestAnimationFrame(r))
        let last = -1
        while (last !== el.scrollTop) {
          last = el.scrollTop
          await frame()
          await frame()
        }
        return last
      })
    const top = await rest()
    const before = await pane.locator('.chat-it.folded').count()
    await expect(pane.locator('.cmsg.agent').last()).toContainText('All seven are done.', {
      timeout: 10_000
    })
    await win.waitForTimeout(400)
    expect(await pane.locator('.chat-it.folded').count()).toBe(before)
    expect(Math.abs((await scroll.evaluate((el) => el.scrollTop)) - top)).toBeLessThan(2)
    await pane.getByRole('button', { name: /Jump to latest|New messages/ }).click()
    await expect(pane.locator('.chat-it.folded')).toHaveCount(6)
    // Still at the end once it has folded.
    await win.waitForTimeout(400)
    expect(
      await scroll.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop)
    ).toBeLessThan(2)
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

test('steps: Tool calls: Open keeps every step; saved views without times show none', async () => {
  const tool = (id: string, over: object = {}) => ({
    kind: 'tool',
    id,
    name: 'Bash',
    toolKind: 'shell',
    subtitle: `run ${id}`,
    preview: { type: 'code', text: `run ${id}` },
    output: 'out',
    isError: false,
    approval: null,
    ...over
  })
  const items = [
    tool('1'),
    { kind: 'thinking', id: 'k', text: '' },
    tool('2'),
    tool('3', { approval: { reqId: 'r', canAlways: false, decided: 'deny' } }),
    tool('4', { output: null }),
    { kind: 'assistant', id: 'a', text: 'Done.' }
  ]
  for (const open of [false, true]) {
    const { app, win, pane, tmp } = await start(open ? { toolView: 'open' } : {}, items)
    try {
      await expect(pane.locator('.cmsg.agent')).toContainText('Done.')
      if (open) {
        await expect(pane.locator('.ct-run')).toHaveCount(0)
        await expect(pane.locator('.ct-h')).toHaveCount(4)
        await expect(pane.locator('.ct-denied .ct-state')).toHaveText('denied')
        await expect(pane.locator('.ct-stopped .ct-state')).toHaveText('stopped')
      } else {
        await expect(pane.locator('.ct-sum')).toHaveText('Ran 4 commands, 1 denied, 1 stopped')
        await expect(pane.locator('.ct-time')).toHaveCount(0)
        // Blank thinking between steps leaves no row and no gap.
        await pane.locator('.ct-run').click()
        await win.waitForTimeout(300)
        const tops = await pane
          .locator('.chat-it.cstep')
          .evaluateAll((els) => els.map((e) => e.getBoundingClientRect().top))
        expect(tops).toHaveLength(4)
        expect(new Set(tops.slice(1).map((t, i) => Math.round(t - tops[i]!))).size).toBe(1)
      }
    } finally {
      await app.close()
      fs.rmSync(tmp, { recursive: true, force: true })
    }
  }
})

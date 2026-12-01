import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test, type Locator, type Page } from '@playwright/test'

// Arranging projects by hand (#179): drag, menu, keyboard, rail, order kept over a restart.
const ROOT = path.resolve(__dirname, '../..')
const MAIN = path.join(ROOT, 'out/main/index.js')
const FAKE_CLAUDE = path.join(ROOT, 'tests/fixtures/fake-claude.sh')

test.skip(process.platform === 'win32', 'POSIX-only fixture')

const NAMES = ['alpha', 'beta', 'gamma', 'delta', 'omega']

test('projects are reordered by dragging, the menu and the keyboard', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-order-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  fs.mkdirSync(path.join(home, 'proj'), { recursive: true })
  fs.mkdirSync(userData, { recursive: true })
  const configFile = path.join(userData, 'config.json')
  fs.writeFileSync(
    configFile,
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
      workspaces: NAMES.map((name) => ({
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
      activeWorkspace: 'ws-alpha',
      recentFolders: [],
      settings: { sidebarOpenProjects: ['ws-gamma'] }
    })
  )
  const launch = async (): Promise<{
    win: Page
    close: () => Promise<void>
  }> => {
    const app = await electron.launch({
      args: [MAIN],
      env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: userData }
    })
    const win = await app.firstWindow()
    await win.waitForSelector('.app .tb')
    return { win, close: () => app.close() }
  }
  let { win, close } = await launch()
  const names = (): Promise<string[]> => win.locator('.side-list .ws-name').allTextContents()
  const row = (name: string): Locator => win.locator('.side-list .ws-row', { hasText: name })
  const settled = async (): Promise<void> => {
    await expect(win.locator('[data-sorting], [data-drag]')).toHaveCount(0)
  }
  /** Presses on `from`, moves in steps to `y`, and leaves the button down. */
  const pick = async (from: Locator, y: number, x?: number): Promise<void> => {
    const b = (await from.boundingBox())!
    const cx = b.x + b.width / 2
    await win.mouse.move(cx, b.y + b.height / 2)
    await win.mouse.down()
    await win.mouse.move(cx, b.y + b.height / 2 + (y > b.y ? 8 : -8), { steps: 2 })
    await win.mouse.move(x ?? cx, y, { steps: 8 })
    await win.waitForTimeout(60)
  }
  try {
    await expect(row('omega')).toBeVisible()
    expect(await names()).toEqual(NAMES)

    // ---- Opened projects: their panes stay mounted, and arranging never moves one in the page.
    for (const name of ['omega', 'beta', 'alpha']) {
      await row(name).click()
      await win.locator('.side-chat', { hasText: `chat ${name}` }).click()
      await expect(win.locator('section.pane:not(.hidden) .ph-title')).toHaveText(`chat ${name}`)
    }
    await win.evaluate(() => {
      const layer = document.querySelector('.pane-layer')!
      const w = window as unknown as { moved: number }
      w.moved = 0
      new MutationObserver((l) => l.forEach((m) => (w.moved += m.removedNodes.length))).observe(
        layer,
        { childList: true }
      )
    })
    await win.mouse.move(700, 600)

    // ---- To the top: follows the pointer, the others make room, its place is kept.
    let top = (await row('alpha').boundingBox())!
    await pick(row('delta'), top.y - 4)
    const held = win.locator('[data-drag="on"]')
    await expect(held).toHaveCount(1)
    await win.waitForTimeout(250)
    expect(Math.abs((await row('delta').boundingBox())!.y - top.y)).toBeLessThan(3)
    expect((await row('alpha').boundingBox())!.y).toBeGreaterThan(top.y + 20)
    await win.mouse.up()
    expect(await names()).toEqual(['delta', 'alpha', 'beta', 'gamma', 'omega'])
    await settled()
    await expect(win.getByRole('status', { name: 'Project order' })).toHaveText(
      'Moved delta to 1 of 5'
    )
    // The drag's click opened nothing: the active project is still alpha.
    await expect(win.locator('section.pane:not(.hidden) .ph-title')).toHaveText('chat alpha')

    // ---- An open project moves with its chats, which fold away meanwhile.
    await expect(win.locator('.side-chat', { hasText: 'chat gamma' })).toBeVisible()
    const bottom = (await row('omega').boundingBox())!
    await pick(row('gamma'), bottom.y + bottom.height + 20)
    await expect(win.locator('.side-chat', { hasText: 'chat gamma' })).toBeHidden()
    await win.mouse.up()
    expect(await names()).toEqual(['delta', 'alpha', 'beta', 'omega', 'gamma'])
    await settled()
    await expect(win.locator('.side-chat', { hasText: 'chat gamma' })).toBeVisible()

    // ---- To the middle.
    const beta = (await row('beta').boundingBox())!
    await pick(row('delta'), beta.y + beta.height / 2 + 4)
    await win.mouse.up()
    expect(await names()).toEqual(['alpha', 'beta', 'delta', 'omega', 'gamma'])
    await settled()

    // ---- Esc, and a release outside the sidebar, put it back.
    top = (await row('alpha').boundingBox())!
    await pick(row('omega'), top.y)
    await win.keyboard.press('Escape')
    await win.mouse.up()
    await settled()
    expect(await names()).toEqual(['alpha', 'beta', 'delta', 'omega', 'gamma'])
    await pick(row('omega'), top.y, 900)
    await win.mouse.up()
    await settled()
    expect(await names()).toEqual(['alpha', 'beta', 'delta', 'omega', 'gamma'])

    // ---- A plain click still opens; under 6px is a click; the right button is the menu.
    await row('beta').click()
    await expect(row('beta')).toHaveAttribute('aria-current', 'true')
    await row('alpha').hover()
    await win.mouse.down()
    await win.mouse.move(top.x + top.width / 2, top.y + top.height / 2 + 3)
    await win.mouse.up()
    await expect(row('alpha')).toHaveAttribute('aria-current', 'true')

    // ---- The menu, with the marker at its project once it is at rest.
    await row('alpha').click({ button: 'right' })
    await expect(win.getByRole('menuitem', { name: 'Move to top' })).toBeDisabled()
    await win.getByRole('menuitem', { name: 'Move down' }).click()
    expect(await names()).toEqual(['beta', 'alpha', 'delta', 'omega', 'gamma'])
    await settled()
    const at = async (): Promise<number> =>
      (await win.locator('.side-ind').boundingBox())!.y - (await row('alpha').boundingBox())!.y
    expect(Math.abs(await at())).toBeLessThan(2)

    // ---- The keyboard: focus stays on the moved project.
    await row('omega').focus()
    await win.keyboard.press('Alt+ArrowUp')
    await win.keyboard.press('Alt+ArrowUp')
    expect(await names()).toEqual(['beta', 'omega', 'alpha', 'delta', 'gamma'])
    await expect(row('omega')).toBeFocused()
    await settled()
    await win.keyboard.press('Alt+ArrowUp')
    await win.keyboard.press('Alt+ArrowUp')
    expect(await names()).toEqual(['omega', 'beta', 'alpha', 'delta', 'gamma'])
    await settled()

    expect(await win.evaluate(() => (window as unknown as { moved: number }).moved)).toBe(0)

    // ---- Ctrl/⌘+Shift+1 opens the new first.
    await win.keyboard.press('ControlOrMeta+Shift+1')
    await expect(win.locator('section.pane:not(.hidden) .ph-title')).toHaveText('chat omega')

    // ---- Nothing is dragged while a name is edited.
    await row('delta').click({ button: 'right' })
    await win.getByRole('menuitem', { name: 'Rename' }).click()
    await expect(win.getByLabel('Project name')).toBeFocused()
    await pick(row('gamma'), top.y)
    await expect(win.locator('[data-drag]')).toHaveCount(0)
    await win.mouse.up()
    await win.keyboard.press('Escape')

    // ---- The rail.
    await win.getByRole('button', { name: 'Collapse sidebar' }).click()
    const icon = (name: string): Locator =>
      win.getByRole('button', { name: new RegExp(`^Open project ${name}`) })
    await expect(icon('gamma')).toBeVisible()
    await win.waitForTimeout(400)
    const first = (await icon('omega').boundingBox())!
    await pick(icon('gamma'), first.y)
    await win.mouse.up()
    await settled()
    const rail = await win
      .locator('.rail-ws')
      .evaluateAll((els) => els.map((e) => e.getAttribute('data-ws')))
    expect(rail).toEqual(['ws-gamma', 'ws-omega', 'ws-beta', 'ws-alpha', 'ws-delta'])
    await win.getByRole('button', { name: 'Expand sidebar' }).click()

    // ---- Kept over a restart.
    await expect
      .poll(() =>
        (
          JSON.parse(fs.readFileSync(configFile, 'utf8')) as { workspaces: { name: string }[] }
        ).workspaces
          .map((w) => w.name)
          .join()
      )
      .toBe('gamma,omega,beta,alpha,delta')
    await close()
    ;({ win, close } = await launch())
    await expect(row('omega')).toBeVisible()
    expect(await names()).toEqual(['gamma', 'omega', 'beta', 'alpha', 'delta'])
  } finally {
    await close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

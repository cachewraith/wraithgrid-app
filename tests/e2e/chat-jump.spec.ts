import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test, type Locator, type Page } from '@playwright/test'

// Jump to latest (#177) over the scripted stand-in for `claude -p`.
const ROOT = path.resolve(__dirname, '../..')
const MAIN = path.join(ROOT, 'out/main/index.js')
const FAKE_CLAUDE = path.join(ROOT, 'tests/fixtures/fake-claude.sh')

test.skip(process.platform === 'win32', 'POSIX-only fixture')

const chat = (id: string, title: string) => ({
  id,
  accountId: 'a-work',
  cwd: '~/proj',
  args: [],
  shell: false,
  title,
  view: 'chat'
})

const gap = (scroll: Locator): Promise<number> =>
  scroll.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop)
/** The gap as the last frame painted it: following happens in the frame's ResizeObserver
 *  pass (#178), so a read between frames can see text that is not placed yet. */
const painted = (scroll: Locator): Promise<number> =>
  scroll.evaluate(
    (el) =>
      new Promise<number>((r) =>
        requestAnimationFrame(() =>
          setTimeout(() => r(el.scrollHeight - el.clientHeight - el.scrollTop))
        )
      )
  )

test('Jump to latest: only with something to jump to, its words, its place, per pane', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-jump-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  fs.mkdirSync(path.join(home, 'proj'), { recursive: true })
  fs.mkdirSync(userData, { recursive: true })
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
          panes: [chat('p-1', 'one'), chat('p-2', 'two')],
          layout: {
            type: 'split',
            dir: 'row',
            sizes: [50, 50],
            children: [
              { type: 'pane', paneId: 'p-1' },
              { type: 'pane', paneId: 'p-2' }
            ]
          }
        }
      ],
      activeWorkspace: 'ws-main',
      recentFolders: [],
      settings: {}
    })
  )
  const app = await electron.launch({
    args: [MAIN],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: userData }
  })
  try {
    const win: Page = await app.firstWindow()
    await win.waitForSelector('.app .tb')
    const pane = (i: number): Locator => win.locator('section.pane').nth(i)
    const box = (i: number): Locator => pane(i).getByLabel('Message', { exact: true })
    const scroll = (i: number): Locator => pane(i).locator('.chat-scroll')
    const jump = (i: number): Locator => pane(i).locator('.chat-jump')
    const say = async (i: number, text: string): Promise<void> => {
      await box(i).fill(text)
      await box(i).press('Enter')
    }
    await expect(box(0)).toBeVisible()

    // ---- Empty and short chats: the wheel up shows no button and following stays on.
    await pane(0).locator('.fs-rows').hover()
    await win.mouse.wheel(0, -200)
    await win.waitForTimeout(400)
    await expect(jump(0)).toBeHidden()
    await say(0, 'hello')
    await expect(pane(0).locator('.cmsg.agent').last()).toContainText('Hello from fake')
    await scroll(0).hover()
    await win.mouse.wheel(0, -200)
    await win.waitForTimeout(400)
    await expect(jump(0)).toBeHidden()
    await say(0, 'scroll stream')
    await expect
      .poll(() => scroll(0).evaluate((el) => el.scrollHeight - el.clientHeight))
      .toBeGreaterThan(900)
    expect(await painted(scroll(0))).toBeLessThan(60)

    // ---- Up while it streams: the button, and it stays "Jump to latest" for more text.
    await scroll(0).hover()
    await win.mouse.wheel(0, -300)
    await expect(jump(0)).toBeVisible()
    await expect(jump(0)).toHaveAccessibleName('Jump to latest')
    const h = await scroll(0).evaluate((el) => el.scrollHeight)
    await expect.poll(() => scroll(0).evaluate((el) => el.scrollHeight)).toBeGreaterThan(h + 60)
    await expect(jump(0)).toHaveAccessibleName('Jump to latest')
    // Centered, 10px over the message box.
    const place = async (under: Locator): Promise<{ dx: number; dy: number }> => {
      const b = (await jump(0).boundingBox())!
      const u = (await under.boundingBox())!
      return {
        dx: Math.abs(b.x + b.width / 2 - (u.x + u.width / 2)),
        dy: u.y - (b.y + b.height)
      }
    }
    let at = await place(pane(0).locator('.cc'))
    expect(at.dx).toBeLessThan(2)
    expect(at.dy).toBeGreaterThan(8)
    expect(at.dy).toBeLessThan(12)

    // ---- Jump during the stream, with the keyboard: at the end at once, and following.
    await jump(0).focus()
    await win.keyboard.press('Enter')
    await expect(jump(0)).toBeHidden()
    await expect(box(0)).toBeFocused()
    await expect.poll(() => gap(scroll(0))).toBeLessThan(2)
    await expect(pane(0).getByRole('button', { name: 'Stop (Esc)' })).toBeHidden({
      timeout: 15_000
    })
    expect(await gap(scroll(0))).toBeLessThan(2)

    // ---- A tall draft moves it up; a tap (no movement) is not a scroll.
    await scroll(0).dispatchEvent('touchstart', { touches: [] })
    await win.waitForTimeout(300)
    await expect(jump(0)).toBeHidden()
    await box(0).fill('one\ntwo\nthree\nfour\nfive\nsix')
    await scroll(0).hover()
    await win.mouse.wheel(0, -400)
    await expect(jump(0)).toBeVisible()
    at = await place(pane(0).locator('.cc'))
    expect(at.dy).toBeGreaterThan(8)
    expect(at.dy).toBeLessThan(12)
    await box(0).fill('')

    // ---- A key that scrolls nothing doesn't stop following.
    await jump(0).click()
    await expect.poll(() => gap(scroll(0))).toBeLessThan(2)

    // ---- New items: the words change, once. The approval is what it sits over then.
    await say(0, 'run it')
    await expect(pane(0).getByRole('alertdialog', { name: 'Allow Bash?' })).toBeVisible()
    await scroll(0).hover()
    await win.mouse.wheel(0, -400)
    await expect(jump(0)).toHaveAccessibleName('Jump to latest')
    at = await place(pane(0).getByRole('alertdialog', { name: 'Allow Bash?' }))
    expect(at.dy).toBeGreaterThan(8)
    expect(at.dy).toBeLessThan(12)
    await pane(0).getByRole('button', { name: 'Allow', exact: true }).click()
    await expect(pane(0).locator('.cmsg.agent').last()).toContainText('Ran it.')
    await expect(jump(0)).toHaveAccessibleName('New messages')
    await expect(pane(0).locator('.chat-jump-at [role=status]')).toHaveText('New messages')

    // ---- Each pane its own; by hand to the end hides it.
    await expect(jump(1)).toBeHidden()
    await scroll(0).hover()
    await win.mouse.wheel(0, 20_000)
    await expect(jump(0)).toBeHidden()
    await expect.poll(() => gap(scroll(0))).toBeLessThan(2)
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

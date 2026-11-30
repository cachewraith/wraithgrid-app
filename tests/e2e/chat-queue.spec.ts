import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test, type Page } from '@playwright/test'

// A message sent while the chat works (#174): waits for the turn's end, or joins the turn.
const ROOT = path.resolve(__dirname, '../..')
const MAIN = path.join(ROOT, 'out/main/index.js')
const FAKE_CLAUDE = path.join(ROOT, 'tests/fixtures/fake-claude.sh')

test.skip(process.platform === 'win32', 'POSIX-only fixture')

async function start(prefs: Record<string, unknown>) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-queue-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  fs.mkdirSync(path.join(home, 'proj'), { recursive: true })
  fs.mkdirSync(userData, { recursive: true })
  const account = {
    id: 'a-work',
    name: 'work',
    configDir: '~/.wraithgrid/accounts/work',
    color: '#7c5cff',
    signedIn: true,
    imported: false
  }
  const pane = {
    id: 'p-chat',
    accountId: 'a-work',
    cwd: '~/proj',
    args: [],
    shell: false,
    title: 'proj',
    view: 'chat'
  }
  fs.writeFileSync(
    path.join(userData, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: FAKE_CLAUDE,
      accounts: [account],
      workspaces: [{ id: 'ws-main', name: 'main', panes: [pane], layout: null }],
      activeWorkspace: 'ws-main',
      recentFolders: [],
      settings: { prefs }
    })
  )
  const app = await electron.launch({
    args: [MAIN],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: userData }
  })
  const win = await app.firstWindow()
  await win.waitForSelector('.app .tb')
  await expect(composer(win)).toHaveAttribute('placeholder', /Message Claude Code/)
  const close = async (): Promise<void> => {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
  return { win, close }
}

const pane = (win: Page) => win.locator('section.pane').first()
const composer = (win: Page) => pane(win).getByLabel('Message', { exact: true })
const said = (win: Page, text: string) => pane(win).locator('.cmsg.user', { hasText: text })
const queued = (win: Page) => pane(win).getByRole('status', { name: 'Queued message' })
const say = async (win: Page, text: string): Promise<void> => {
  await composer(win).fill(text)
  await composer(win).press('Enter')
}
const allow = (win: Page) =>
  pane(win)
    .getByRole('alertdialog', { name: 'Allow Bash?' })
    .getByRole('button', { name: 'Allow', exact: true })

test('waits for the turn to end, in order; Cancel drops it, Stop leaves it', async () => {
  const { win, close } = await start({ showTimes: true })
  try {
    await say(win, 'run it')
    await expect(allow(win)).toBeVisible()
    await expect(said(win, 'run it').locator('time')).toHaveText(/\d/)
    await say(win, 'first one')
    await say(win, 'second one')
    await say(win, 'not this one')
    await expect(queued(win)).toHaveCount(3)
    await expect(queued(win).first()).toContainText('after this turn')
    await expect(said(win, 'one')).toHaveCount(0)
    await queued(win).nth(2).getByRole('button', { name: 'Cancel' }).click()
    await allow(win).click()
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText('second one')
    await expect(pane(win).locator('.cmsg.user .cmsg-bubble')).toHaveText([
      'run it',
      'first one',
      'second one'
    ])
    await expect(queued(win)).toHaveCount(0)
    await expect(pane(win).getByRole('button', { name: 'Stop (Esc)' })).toBeHidden()

    await say(win, 'run it')
    await expect(allow(win)).toBeVisible()
    await say(win, 'after the stop')
    await pane(win).getByRole('button', { name: 'Stop (Esc)' }).click()
    await expect(queued(win)).toContainText('not sent')
    await expect(said(win, 'after the stop')).toHaveCount(0)
    await queued(win).getByRole('button', { name: 'Send now' }).click()
    await expect(said(win, 'after the stop')).toBeVisible()
    await expect(queued(win)).toHaveCount(0)
  } finally {
    await close()
  }
})

test('joins the running turn when Settings says so', async () => {
  const { win, close } = await start({ whileWorking: 'steer' })
  try {
    await say(win, 'run it')
    await expect(allow(win)).toBeVisible()
    await say(win, 'and this')
    await expect(said(win, 'and this')).toBeVisible()
    await expect(queued(win)).toHaveCount(0)
    await expect(pane(win).locator('time')).toHaveCount(0)
  } finally {
    await close()
  }
})

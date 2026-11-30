// A race (#168) against the fake claude and fake codex: one prompt from the chat box to three
// runners on three worktrees (each set up: .env copied, setup command run with its own PORT),
// compared in the Race view, one kept (merged into main), the others cleaned up after a confirm.
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test } from '@playwright/test'

const ROOT = path.resolve(__dirname, '../..')
const SHOTS = process.env.WRAITHGRID_E2E_SHOTS
test.skip(process.platform === 'win32', 'POSIX-only fixture')

test('race: start three runners, compare them, keep one, clean up the rest', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wg-race-'))
  const home = path.join(tmp, 'home')
  const data = path.join(tmp, 'data')
  const proj = path.join(home, 'proj')
  fs.mkdirSync(proj, { recursive: true })
  fs.mkdirSync(data)
  const git = (cwd: string, ...args: string[]): string =>
    execFileSync('git', args, { cwd, encoding: 'utf8' })
  git(proj, 'init', '-q', '-b', 'main')
  git(proj, 'config', 'user.name', 't')
  git(proj, 'config', 'user.email', 't@t')
  fs.writeFileSync(path.join(proj, 'a.txt'), 'a\n')
  fs.writeFileSync(path.join(proj, '.gitignore'), '.env\nsetup-ran.txt\n')
  git(proj, 'add', '.')
  git(proj, 'commit', '-qm', 'init')
  // Never committed: each worktree gets a copy.
  fs.writeFileSync(path.join(proj, '.env'), 'SECRET=1\n')
  fs.mkdirSync(path.join(home, '.wraithgrid/accounts/codex'), { recursive: true })
  fs.writeFileSync(path.join(home, '.wraithgrid/accounts/codex/auth.json'), '{}')
  fs.writeFileSync(
    path.join(data, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: path.join(ROOT, 'tests/fixtures/fake-claude.sh'),
      accounts: [
        { id: 'work', name: 'work', cli: 'claude', configDir: '~/.wraithgrid/accounts/work' },
        { id: 'cx', name: 'cx', cli: 'codex', configDir: '~/.wraithgrid/accounts/codex' },
        { id: 'home', name: 'home', cli: 'claude', configDir: '~/.wraithgrid/accounts/home' }
      ].map((a) => ({ ...a, color: '#7c5cff', signedIn: true })),
      workspaces: [
        {
          id: 'ws',
          name: 'project',
          folder: '~/proj',
          panes: [{ id: 'p-src', accountId: 'work', cwd: '~/proj', title: 'proj', view: 'chat' }],
          layout: { type: 'pane', paneId: 'p-src' },
          // A setup command that shows it ran, with which PORT.
          worktreeSetup: {
            copy: ['.env*'],
            command: 'echo "PORT=$PORT" > setup-ran.txt',
            basePort: 4100
          }
        }
      ],
      activeWorkspace: 'ws',
      recentFolders: [],
      settings: {
        cliPaths: { codex: path.join(ROOT, 'tests/fixtures/fake-codex.mjs') },
        checkUpdatesOnLaunch: false,
        chatOnlyMigrated: true
      }
    })
  )
  const app = await electron.launch({
    args: [path.join(ROOT, 'out/main/index.js')],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: data }
  })
  const win = await app.firstWindow()
  const shot = async (name: string): Promise<void> => {
    if (!SHOTS) return
    // Past dialogs' entrance animation.
    await win.waitForTimeout(400)
    await win.screenshot({ path: path.join(SHOTS, name) })
  }
  const paneOf = (title: string) =>
    win.locator('section.pane', { has: win.locator('.ph-title', { hasText: title }) })
  const wtRoot = path.join(home, '.wraithgrid/worktrees/proj')
  const slug = 'add-a-greeting-file'
  const wt = (n: number): string => path.join(wtRoot, `race-${slug}-${n}`)
  try {
    await win.waitForSelector('.app .tb')
    const src = win.locator('section.pane').first()
    const box = src.getByLabel('Message', { exact: true })
    // The composer's buttons sit in one tight, level row, with no browser button background.
    await expect(src.locator('.cc-btn.race')).toBeVisible({ timeout: 15_000 })
    await shot('composer-empty.png')
    const btns = await src.locator('.cc-row > .cc-btn').evaluateAll((els) =>
      els.map((el) => {
        const r = el.getBoundingClientRect()
        return {
          cls: el.className,
          left: r.left,
          right: r.right,
          mid: r.top + r.height / 2,
          w: r.width,
          bg: getComputedStyle(el).backgroundColor
        }
      })
    )
    expect(btns.length).toBeGreaterThan(3)
    for (const [i, b] of btns.entries()) {
      expect(b.w, b.cls).toBe(30)
      expect(Math.abs(b.mid - btns[0]!.mid), b.cls).toBeLessThan(1)
      if (i) expect(b.left - btns[i - 1]!.right, b.cls).toBeLessThan(10)
      if (!b.cls.includes('send')) expect(b.bg, b.cls).toBe('rgba(0, 0, 0, 0)')
    }
    await box.fill('Add a greeting file')
    await shot('composer-typed.png')
    // ---- Race this prompt: the box's text, two runners suggested, a third added.
    const raceBtn = src.getByRole('button', { name: 'Race this prompt…' })
    await expect(raceBtn).toBeEnabled({ timeout: 15_000 })
    await raceBtn.click()
    const dlg = win.getByRole('dialog', { name: 'Race this prompt' })
    await expect(dlg.getByLabel('Race prompt')).toHaveValue('Add a greeting file')
    await expect(dlg).toContainText(/From main at [0-9a-f]{7}/)
    await expect(dlg.getByLabel('Runner 1 account')).toHaveValue('work')
    await expect(dlg.getByLabel('Runner 2 account')).toHaveValue('cx')
    await dlg.getByRole('button', { name: 'Add a runner' }).click()
    await expect(dlg.getByLabel('Runner 3 account')).toHaveValue('home')
    await expect(dlg).toContainText(`race/${slug}-3`)
    await shot('race-dialog.png')
    await dlg.getByRole('button', { name: 'Start 3 runners' }).click()

    // ---- Three panes side by side, each on its own set-up worktree, the prompt sent to each.
    await expect(dlg).toHaveCount(0)
    for (const t of ['#1 work', '#2 cx', '#3 home']) await expect(paneOf(t)).toHaveCount(1)
    const boxes = await Promise.all(
      ['#1 work', '#2 cx', '#3 home'].map((t) => paneOf(t).boundingBox())
    )
    expect(Math.abs(boxes[0]!.y - boxes[2]!.y)).toBeLessThan(2)
    expect(boxes[0]!.x).toBeLessThan(boxes[1]!.x)
    expect(boxes[1]!.x).toBeLessThan(boxes[2]!.x)
    await expect(paneOf('#1 work').locator('.cmsg.user').first()).toHaveText('Add a greeting file')
    await expect(paneOf('#2 cx').locator('.cmsg.agent').last()).toContainText(
      'Hello from fake codex: Add a greeting file'
    )
    await expect(paneOf('#3 home').locator('.cmsg.agent').first()).toContainText(
      'Hello from fake claude: Add a greeting file'
    )
    for (const n of [1, 2, 3]) {
      expect(fs.readFileSync(path.join(wt(n), '.env'), 'utf8')).toBe('SECRET=1\n')
      await expect
        .poll(() => fs.readFileSync(path.join(wt(n), 'setup-ran.txt'), 'utf8').trim(), {
          timeout: 10_000
        })
        .toBe(`PORT=${4100 + n}`)
      expect(git(wt(n), 'rev-parse', '--abbrev-ref', 'HEAD').trim()).toBe(`race/${slug}-${n}`)
    }
    await expect(paneOf('#1 work')).toContainText('Worktree ready: copied .env')
    const bar = win.getByRole('region', { name: 'Race' })
    await expect(bar).toContainText('Add a greeting file')
    await shot('race-grid.png')

    // What the agents "wrote": #1 a new file and an edit, #2 a committed edit, #3 work in progress.
    fs.writeFileSync(path.join(wt(1), 'hello.txt'), 'hello\n')
    fs.writeFileSync(path.join(wt(1), 'a.txt'), 'a\nfrom one\n')
    fs.writeFileSync(path.join(wt(2), 'a.txt'), 'two\n')
    git(wt(2), 'commit', '-qam', 'two')
    fs.writeFileSync(path.join(wt(3), 'wip.txt'), 'wip\n')

    // ---- Compare: one column per runner, live state and changes; diffs against base and #2.
    await bar.getByRole('button', { name: 'Compare' }).click()
    const col = (n: number) => win.getByRole('article', { name: `Runner #${n}` })
    await expect(col(1)).toContainText('2 files +2 −0', { timeout: 15_000 })
    await expect(col(2)).toContainText('1 file +1 −1')
    await expect(col(3)).toContainText('1 file +1 −0')
    await expect(col(1)).toContainText(':4101')
    for (const n of [1, 2, 3])
      await expect(win.getByLabel(`Runner #${n} status`)).toHaveText(/idle|done|working/)
    const diff = win.getByLabel('Race diff')
    await expect(diff.locator('.df-name', { hasText: 'hello.txt' })).toBeVisible()
    await shot('race-view.png')
    await win.getByLabel('Compare against').selectOption({ label: `#2 race/${slug}-2` })
    await expect(diff).toContainText('-two')
    await expect(diff).toContainText('+from one')
    await shot('race-view-vs.png')

    // ---- Keep #1: merged into main (its uncommitted work committed first).
    await col(1).getByRole('button', { name: 'Keep this one' }).click()
    const keep = win.getByRole('alertdialog', { name: /Keep #1/ })
    await expect(keep).toContainText('2 uncommitted files are committed')
    await shot('race-keep.png')
    await keep.getByRole('button', { name: 'Keep #1' }).click()
    const clean = win.getByRole('alertdialog', { name: 'Clean up the race' })
    await expect(clean).toContainText(`Merged race/${slug}-1 into main (1 commit)`)
    expect(fs.readFileSync(path.join(proj, 'hello.txt'), 'utf8')).toBe('hello\n')
    expect(git(proj, 'log', '-1', '--format=%s')).toContain(`Merge race/${slug}-1`)

    // ---- Clean up: the clean ones are ticked; #3's uncommitted file keeps it unticked.
    const rows = clean.getByRole('list', { name: 'Runners to delete' }).getByRole('checkbox')
    await expect(rows).toHaveCount(3)
    await expect(rows.nth(0)).toBeChecked()
    await expect(rows.nth(1)).toBeChecked()
    await expect(rows.nth(2)).not.toBeChecked()
    await expect(clean).toContainText('1 uncommitted file: lost if deleted')
    await shot('race-cleanup.png')
    await clean.getByRole('button', { name: 'Delete 2' }).click()
    await expect(clean).toHaveCount(0)
    expect(fs.existsSync(wt(1))).toBe(false)
    expect(fs.existsSync(wt(2))).toBe(false)
    expect(fs.readFileSync(path.join(wt(3), 'wip.txt'), 'utf8')).toBe('wip\n')
    const branches = git(proj, 'branch', '--list')
    expect(branches).not.toContain(`race/${slug}-1`)
    expect(branches).not.toContain(`race/${slug}-2`)
    expect(branches).toContain(`race/${slug}-3`)
    // The race is over: #3 stays as a normal worktree pane, the others are gone.
    await expect(paneOf('#3 home')).toHaveCount(1)
    await expect(paneOf('#1 work')).toHaveCount(0)
    await expect(win.getByRole('region', { name: 'Race' })).toHaveCount(0)
    await expect
      .poll(() => {
        try {
          const saved = JSON.parse(fs.readFileSync(path.join(data, 'config.json'), 'utf8'))
          return [saved.workspaces[0].races.length, saved.workspaces[0].worktreePorts.length]
        } catch {
          return null
        }
      })
      .toEqual([0, 1])

    // ---- The project's setup for new worktrees, on its screen.
    await win
      .getByRole('complementary', { name: 'Sidebar' })
      .locator('.ws-row', { hasText: 'project' })
      .click()
    const setup = win.getByRole('region', { name: 'Worktree setup' })
    await expect(setup.getByLabel('Files to copy')).toHaveValue('.env*')
    await expect(setup.getByLabel('Setup command')).toHaveValue('echo "PORT=$PORT" > setup-ran.txt')
    await expect(setup).toContainText('Worktree 1 runs on PORT 4101')
    await shot('project-setup.png')
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

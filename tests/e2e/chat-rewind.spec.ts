import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test, type Page } from '@playwright/test'

// Rewind to here (#170) with the fake claude and codex CLIs: their "edit files" turn changes a
// temp repo (a tracked file edited, one deleted, a binary written, an untracked one edited);
// Code only puts them back byte for byte with branch, index and stash untouched; Code and chat
// also carries on in a new session seeded with the history; a plain folder says it can't.
const ROOT = path.resolve(__dirname, '../..')
const MAIN = path.join(ROOT, 'out/main/index.js')
const FAKE_CLAUDE = path.join(ROOT, 'tests/fixtures/fake-claude.sh')
const FAKE_CODEX = path.join(ROOT, 'tests/fixtures/fake-codex.mjs')
const SHOTS = process.env.WRAITHGRID_E2E_SHOTS

test.skip(process.platform === 'win32', 'POSIX-only fixture')

interface Setup {
  home: string
  userData: string
  repo: string
  env: Record<string, string>
}

function setup(cli: 'claude' | 'codex', git: boolean): Setup {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), `wraithgrid-rewind-${cli}-`))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  const repo = path.join(home, 'proj')
  fs.mkdirSync(repo, { recursive: true })
  fs.mkdirSync(userData, { recursive: true })
  const gitconfig = path.join(tmp, 'gitconfig')
  fs.writeFileSync(gitconfig, '')
  // The app's git and the test's: an empty config, never the user's.
  const env = {
    GIT_CONFIG_GLOBAL: gitconfig,
    GIT_CONFIG_NOSYSTEM: '1',
    GIT_AUTHOR_NAME: 't',
    GIT_AUTHOR_EMAIL: 't@t',
    GIT_COMMITTER_NAME: 't',
    GIT_COMMITTER_EMAIL: 't@t'
  }
  const w = (f: string, data: string | Buffer): void => fs.writeFileSync(path.join(repo, f), data)
  w('a.txt', 'alpha\n')
  w('b.txt', 'bravo\n')
  w('notes.txt', 'my notes\n')
  if (git) {
    const run = (...args: string[]): string =>
      execFileSync('git', args, { cwd: repo, env: { ...process.env, ...env }, encoding: 'utf8' })
    w('staged.txt', 'one\n')
    w('.gitignore', 'notes.txt.bak\n')
    run('init', '-q', '-b', 'main')
    run('add', 'a.txt', 'b.txt', 'staged.txt', '.gitignore')
    run('commit', '-q', '-m', 'init')
    w('a.txt', 'stashed change\n')
    run('stash', '-q')
    w('staged.txt', 'two\n')
    run('add', 'staged.txt')
  }
  const account =
    cli === 'claude'
      ? {
          id: 'a-1',
          name: 'work',
          configDir: '~/.wraithgrid/accounts/work',
          color: '#7c5cff',
          signedIn: true,
          imported: false
        }
      : {
          id: 'a-1',
          name: 'cx',
          cli: 'codex',
          configDir: '~/.wraithgrid/accounts/cx',
          color: '#7c5cff',
          signedIn: true,
          imported: false
        }
  fs.writeFileSync(
    path.join(userData, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: FAKE_CLAUDE,
      accounts: [account],
      workspaces: [
        {
          id: 'ws-main',
          name: 'main',
          panes: [
            {
              id: 'p-chat',
              accountId: 'a-1',
              cwd: '~/proj',
              args: [],
              shell: false,
              title: 'proj',
              view: 'chat'
            }
          ],
          layout: null
        }
      ],
      activeWorkspace: 'ws-main',
      recentFolders: [],
      settings: cli === 'codex' ? { cliPaths: { codex: FAKE_CODEX } } : {}
    })
  )
  return { home, userData, repo, env }
}

const git = (s: Setup, ...args: string[]): string =>
  execFileSync('git', args, { cwd: s.repo, env: { ...process.env, ...s.env }, encoding: 'utf8' })

/** What the user would notice changing: HEAD, branch, the index file, stashes, branches. */
const userState = (s: Setup): string[] => [
  git(s, 'rev-parse', 'HEAD'),
  git(s, 'symbolic-ref', 'HEAD'),
  fs.readFileSync(path.join(s.repo, '.git/index')).toString('base64'),
  git(s, 'stash', 'list'),
  git(s, 'for-each-ref', 'refs/heads', 'refs/tags', 'refs/stash')
]

const files = (s: Setup): Record<string, string | null> =>
  Object.fromEntries(
    ['a.txt', 'b.txt', 'notes.txt', 'staged.txt', 'new.bin', 'mine.txt'].map((f) => {
      const p = path.join(s.repo, f)
      return [f, fs.existsSync(p) ? fs.readFileSync(p).toString('base64') : null]
    })
  )

async function launch(s: Setup) {
  const app = await electron.launch({
    args: [MAIN],
    env: { ...process.env, ...s.env, HOME: s.home, WRAITHGRID_USER_DATA_DIR: s.userData }
  })
  const win = await app.firstWindow()
  await win.waitForSelector('.app .tb')
  return { app, win }
}

const pane = (win: Page) => win.locator('section.pane').first()
const composer = (win: Page) => pane(win).getByLabel('Message', { exact: true })
const userMsg = (win: Page, text: string) =>
  pane(win).locator('.cmsg.user', { hasText: text }).last()

async function say(win: Page, text: string, answer: RegExp): Promise<void> {
  await composer(win).fill(text)
  await composer(win).press('Enter')
  await expect(pane(win).locator('.cmsg.agent').last()).toContainText(answer)
  await expect(pane(win).locator('.chat-working')).toHaveCount(0)
}

async function openRewind(win: Page, text: string) {
  await userMsg(win, text).hover()
  await userMsg(win, text).getByRole('button', { name: 'Rewind to here' }).click()
  return win.getByRole('dialog', { name: 'Rewind to here' })
}

const shot = async (win: Page, name: string): Promise<void> => {
  if (!SHOTS) return
  fs.mkdirSync(SHOTS, { recursive: true })
  await win.waitForTimeout(400) // the dialog's fade-in
  await win.screenshot({ path: path.join(SHOTS, `${name}.png`) })
}

test('claude: Code only puts the files back byte for byte, branch, index and stash untouched', async () => {
  const s = setup('claude', true)
  const before = files(s)
  const state = userState(s)
  const { app, win } = await launch(s)
  try {
    await say(win, 'hi', /Hello from/)
    await say(win, 'edit files', /Edited 4 files/)
    expect(files(s)).not.toEqual(before)
    // Outside the agent, once its turn's end is saved (a moment after the turn ends): both
    // turns have a checkpoint and an end.
    await expect
      .poll(() =>
        git(s, 'for-each-ref', '--format=%(refname)', 'refs/wraithgrid').match(/\.end$/gm)
      )
      .toHaveLength(2)
    fs.writeFileSync(path.join(s.repo, 'mine.txt'), 'made by me\n')
    expect(git(s, 'for-each-ref', '--format=%(refname)', 'refs/wraithgrid')).toContain(
      'refs/wraithgrid/checkpoints/p-chat/'
    )

    const dlg = await openRewind(win, 'edit files')
    await expect(dlg.getByRole('radio', { name: /Code only/ })).toBeChecked()
    const list = dlg.getByRole('list', { name: 'Files that will change' })
    await expect(list.getByRole('listitem')).toHaveCount(5)
    await expect(list.getByRole('listitem').filter({ hasText: 'b.txt' })).toContainText('restored')
    await expect(list.getByRole('listitem').filter({ hasText: 'new.bin' })).toContainText('deleted')
    await expect(list.getByRole('listitem').filter({ hasText: 'a.txt' })).toContainText('reverted')
    await expect(list.getByRole('listitem').filter({ hasText: 'mine.txt' })).toHaveClass(/out/)
    await expect(dlg.getByRole('alert')).toContainText('changed outside the agent')
    await shot(win, 'rewind-dialog-code')
    await dlg.getByRole('button', { name: 'Rewind', exact: true }).click()
    await expect(dlg).toHaveCount(0)
    await expect(pane(win).locator('.cnote').last()).toContainText(
      'Rewound 5 files to before “edit files”'
    )

    const after = files(s)
    expect(after).toEqual({ ...before, 'mine.txt': null })
    expect(userState(s)).toEqual(state)
    // The conversation stays.
    await expect(userMsg(win, 'edit files')).toBeVisible()
    await shot(win, 'rewind-done-code')
  } finally {
    await app.close()
  }
})

test('codex: Code and chat restores the files and carries on in a new seeded session', async () => {
  const s = setup('codex', true)
  const before = files(s)
  const state = userState(s)
  const { app, win } = await launch(s)
  try {
    await expect(composer(win)).toHaveAttribute('placeholder', /Message Codex CLI/)
    await say(win, 'hi', /Hello from \*?\*?fake/)
    await say(win, 'edit files', /Edited 4 files/)

    const dlg = await openRewind(win, 'edit files')
    await dlg.getByText('Code and chat').click()
    await expect(
      dlg.getByRole('list', { name: 'Files that will change' }).getByRole('listitem')
    ).toHaveCount(4)
    await shot(win, 'rewind-dialog-both')
    await dlg.getByRole('button', { name: 'Rewind', exact: true }).click()
    await expect(dlg).toHaveCount(0)

    expect(files(s)).toEqual(before)
    expect(userState(s)).toEqual(state)
    // The message and its answer left the chat; the message is back in the box.
    await expect(pane(win).locator('.cmsg.user', { hasText: 'edit files' })).toHaveCount(0)
    await expect(pane(win).locator('.cmsg.user', { hasText: 'hi' })).toHaveCount(1)
    await expect(pane(win).getByText(/Rewound the chat and 4 files · new session/)).toBeVisible()
    await expect(composer(win)).toHaveValue('edit files')
    await shot(win, 'rewind-done-both')

    // The new session gets the history first; the bubble shows only what was typed.
    await say(win, 'say hello', /Earlier in this conversation/)
    const answer = pane(win).locator('.cmsg.agent').last()
    await expect(answer).toContainText('user: hi')
    await expect(answer).toContainText('My next message')
    await expect(answer).toContainText('say hello')
    await expect(pane(win).locator('.cmsg.user').last()).toHaveText('say hello')
  } finally {
    await app.close()
  }
})

test('a folder that is not a git repository says files cannot be rewound', async () => {
  const s = setup('claude', false)
  const { app, win } = await launch(s)
  try {
    await say(win, 'hi', /Hello from/)
    const dlg = await openRewind(win, 'hi')
    await expect(dlg.getByRole('status')).toContainText('isn’t a git repository')
    await expect(dlg.getByRole('radio', { name: /Code only/ })).toBeDisabled()
    await expect(dlg.getByRole('radio', { name: /Code and chat/ })).toBeDisabled()
    await expect(dlg.getByRole('radio', { name: /Chat only/ })).toBeChecked()
    await shot(win, 'rewind-dialog-not-git')
    await dlg.getByRole('button', { name: 'Rewind', exact: true }).click()
    await expect(dlg).toHaveCount(0)
    await expect(pane(win).locator('.cmsg.user')).toHaveCount(0)
    await expect(composer(win)).toHaveValue('hi')
    expect(fs.existsSync(path.join(s.repo, '.git'))).toBe(false)
  } finally {
    await app.close()
  }
})

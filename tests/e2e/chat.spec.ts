import { execFileSync } from 'node:child_process'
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

// The chat view (ADR 0002) over a scripted stand-in for `claude -p` with stream-json.
const ROOT = path.resolve(__dirname, '../..')
const MAIN = path.join(ROOT, 'out/main/index.js')
const FAKE_CLAUDE = path.join(ROOT, 'tests/fixtures/fake-claude.sh')
const FAKE_CHAT = path.join(ROOT, 'tests/fixtures/fake-claude-chat.sh')

function chatPids(): number[] {
  try {
    return execFileSync('pgrep', ['-f', FAKE_CHAT], { encoding: 'utf8' })
      .split('\n')
      .filter(Boolean)
      .map(Number)
  } catch {
    return []
  }
}

async function launch(
  home: string,
  userData: string
): Promise<{ app: ElectronApplication; win: Page }> {
  const app = await electron.launch({
    args: [MAIN],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: userData }
  })
  const win = await app.firstWindow()
  await win.waitForSelector('.app .tb')
  return { app, win }
}

test.skip(process.platform === 'win32', 'POSIX-only fixture')

test('chat pane: streamed answer, approval, restore, no leftovers', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-chat-'))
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
          panes: [
            {
              id: 'p-chat',
              accountId: 'a-work',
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
      // Saved panes would show as terminals without a view; a new one opens as chat.
      settings: {}
    })
  )

  // The only pane; its title changes to the first message.
  const pane = (win: Page) => win.locator('section.pane').first()
  const composer = (win: Page) => pane(win).getByLabel('Message', { exact: true })

  try {
    let { app, win } = await launch(home, userData)
    await expect(pane(win).locator('.chat.first')).toBeVisible()
    await expect(composer(win)).toHaveAttribute('placeholder', /Message Claude Code/)

    // ---- A streamed answer, rendered as markdown, from this account's config dir.
    await composer(win).fill('hi there')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.user')).toHaveText('hi there')
    const answer = pane(win).locator('.cmsg.agent').first()
    await expect(answer).toContainText('Hello from fake claude: hi there')
    // The first reply names the chat (#183), in its header and the sidebar: its first sentence,
    // no markdown, nothing after the colon; never the raw prompt.
    await expect(pane(win).locator('.ph-title')).toHaveText('Hello from fake claude')
    await expect(win.locator('.side-chat').first()).toContainText('Hello from fake claude')
    await expect(answer.locator('strong')).toHaveText('fake')
    await expect(answer).toContainText(`config ${home}/.wraithgrid/accounts/work`)
    await expect(answer).not.toContainText('(full copy)')
    // While streaming, nothing trails the end of the text: no dot, no cursor (#62, #120).
    const tail = await answer.evaluate((el) => {
      el.classList.add('streaming')
      const content = getComputedStyle(el.querySelector('.md > :last-child')!, '::after').content
      // A streamed word fades in.
      const w = document.createElement('span')
      w.className = 'md-w'
      el.querySelector('.md')!.append(w)
      const word = getComputedStyle(w).animationName
      w.remove()
      el.classList.remove('streaming')
      return { content, word }
    })
    expect(tail).toEqual({ content: 'none', word: 'md-word' })
    await expect(pane(win).locator('.cturn')).toContainText('1s')
    // The account's models, from the CLI's own list; Default reads as the model it means.
    await expect(pane(win).getByRole('button', { name: /^Model:/ })).toHaveText(/Opus 5\.5/)
    await expect(win.locator('.acct-sub')).toHaveText('Claude Pro')

    // ---- Switch model mid-chat (no restart), then effort (restart, same conversation).
    await pane(win)
      .getByRole('button', { name: /^Model:/ })
      .click()
    await win.getByRole('option', { name: /Sonnet 5\.5/ }).click()
    await expect(pane(win).getByRole('button', { name: /^Model:/ })).toHaveText(/Sonnet 5\.5/)
    await composer(win).fill('which model')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText('model sonnet, effort auto')
    await expect(pane(win).locator('.st')).toHaveText(/idle|done/)

    // ---- Background work (#39): the turn ends but the chat says it is still waiting.
    await composer(win).fill('in background')
    await composer(win).press('Enter')
    const bg = pane(win).locator('.chat-bg')
    await expect(bg).toContainText('Running in background')
    await expect(bg).toContainText('Wait two seconds')
    await expect(pane(win).locator('.st')).toHaveText('background')
    await expect(win.locator('.side-chat .sch-st.working')).toHaveText('background')
    // A working chat's logo pops; collapsed, its project's rail icon does. Its parts turn, not
    // the <svg> (#178).
    const animation = (sel: string): Promise<string> =>
      win
        .locator(sel)
        .first()
        .evaluate((n) => getComputedStyle(n).animationName)
    expect(await animation('.side-chat.busy .provider-logo > *')).toBe('ui-icon-pop')
    await win.getByRole('button', { name: 'Collapse sidebar' }).click()
    expect(await animation('.rail-ws.working .pj-icon > *')).toBe('ui-icon-pop')
    await win.getByRole('button', { name: 'Expand sidebar' }).click()
    // claude reads the result in a turn of its own; then the chat is really idle.
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText('It finished.')
    await expect(bg).toHaveCount(0)
    // Its result sits under the row that started it (#63): one plain line, the text when open.
    const bgRow = pane(win).locator('.ct', { hasText: 'Wait two seconds' })
    await expect(bgRow.locator('.ct-res')).toHaveText(
      'Background command "Wait two seconds" completed (exit code 0)'
    )
    await expect(pane(win).locator('.cnote', { hasText: 'completed (exit code 0)' })).toHaveCount(0)
    await bgRow.locator('.ct-h').click()
    await expect(bgRow.locator('.ct-md')).toContainText('completed (exit code 0)')
    await expect(bgRow.locator('.ct-res')).toHaveCount(0)
    await bgRow.locator('.ct-h').click()
    await expect(pane(win).locator('.st')).toHaveText(/idle|done/)
    await pane(win)
      .getByRole('button', { name: /^Effort:/ })
      .click()
    await win.getByRole('option', { name: /^High/ }).click()
    await expect(composer(win)).toHaveAttribute('placeholder', /Message Claude Code/)
    await composer(win).fill('which effort')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText(
      'session resumed-fake-new, model sonnet, effort high'
    )

    // ---- Mode: switched live (no restart), Shift+Tab steps on, the header says so.
    const modeBtn = pane(win).getByRole('button', { name: /^Mode:/ })
    await expect(modeBtn).toHaveText('Ask before edits')
    await modeBtn.click()
    await win.getByRole('option', { name: /^Plan/ }).click()
    await expect(modeBtn).toHaveText('Plan')
    await composer(win).fill('which mode')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText(
      'session resumed-fake-new, model sonnet, effort high, mode plan'
    )
    // Sonnet has no auto mode here, so Shift+Tab goes Plan → Ask → Accept edits.
    await composer(win).press('Shift+Tab')
    await expect(modeBtn).toHaveText('Ask before edits')
    await composer(win).press('Shift+Tab')
    await expect(modeBtn).toHaveText('Accept edits')
    // Bypass takes a second click; auto is not offered for this model.
    await modeBtn.click()
    await expect(win.getByRole('option', { name: /^Auto/ })).toHaveCount(0)
    await win.getByRole('option', { name: /^Full access/ }).click()
    await expect(win.getByRole('option', { name: /^Click again for full access/ })).toBeVisible()
    await win.keyboard.press('Escape')
    await expect(modeBtn).toHaveText('Accept edits')
    // The second click switches live: claude was started allowing it.
    await modeBtn.click()
    await win.getByRole('option', { name: /^Full access/ }).click()
    await win.getByRole('option', { name: /^Click again for full access/ }).click()
    await expect(modeBtn).toHaveText('Full access')
    await composer(win).fill('which mode')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText('mode bypassPermissions')
    await modeBtn.click()
    await win.getByRole('option', { name: /^Ask before edits/ }).click()
    await expect(modeBtn).toHaveText('Ask before edits')

    // ---- Claude asks (AskUserQuestion): answered in the chat, the picks go back to it.
    await composer(win).fill('ask me')
    await composer(win).press('Enter')
    // One question at a time (#127): tabs by header, "1 of 2", keys pick, a pick moves on.
    const asks = pane(win).getByRole('dialog', { name: 'Claude asks' })
    await expect(asks).toContainText('Which color?')
    await expect(asks).toContainText('1 of 2')
    await expect(asks).not.toContainText('Which sizes?')
    const tabs = asks.getByRole('tablist', { name: 'Questions' })
    await expect(tabs.getByRole('tab', { name: 'Color' })).toHaveAttribute('aria-selected', 'true')
    await expect(asks.getByRole('button', { name: 'Next' })).toBeDisabled()
    // The tool row is one quiet line; the message box says what to do.
    const askRow = pane(win).locator('.ct-ask')
    await expect(askRow).toContainText('Claude asks 2 questions')
    await expect(askRow).toContainText('waiting for you')
    await expect(composer(win)).toHaveAttribute('placeholder', /Answer the questions above/)
    await win.keyboard.press('2')
    await expect(asks).toContainText('Which sizes?')
    await expect(asks).toContainText('2 of 2 · pick any')
    await expect(tabs.getByRole('tab', { name: 'Color' })).toHaveClass(/did/)
    await expect(asks.getByRole('button', { name: 'Answer' })).toBeDisabled()
    // Back keeps the pick.
    await asks.getByRole('button', { name: 'Back' }).click()
    await expect(asks.getByRole('radio', { name: /^Blue/ })).toHaveAttribute('aria-checked', 'true')
    await asks.getByRole('button', { name: 'Next' }).click()
    await asks.getByRole('checkbox', { name: /^S$/ }).click()
    await asks.getByLabel('Other answer: Which sizes?').fill('XL')
    await asks.getByRole('button', { name: 'Answer' }).click()
    await expect(asks).toBeHidden()
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText(
      'You picked: Blue; sizes S, XL'
    )
    await expect(askRow).toContainText('Claude asked 2 questions')
    await expect(askRow).toContainText('answered')

    // ---- A tool that needs approval: the pane says so, Allow runs it.
    await composer(win).fill('run it')
    await composer(win).press('Enter')
    const ask = pane(win).getByRole('alertdialog', { name: 'Allow Bash?' })
    await expect(ask).toBeVisible()
    await expect(ask).toContainText('rm -rf build')
    await expect(pane(win).locator('.st')).toHaveText('needs you')
    await ask.getByRole('button', { name: 'Allow', exact: true }).click()
    await expect(ask).toBeHidden()
    await expect(pane(win).locator('.ct.ct-done').last()).toContainText('Remove build')
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText('Ran it.')

    // ---- Even a tiny upward wheel movement pauses follow while real output keeps growing.
    await composer(win).fill('scroll stream')
    await composer(win).press('Enter')
    const scroll = pane(win).locator('.chat-scroll')
    await expect
      .poll(() => scroll.evaluate((el) => el.scrollHeight - el.clientHeight))
      .toBeGreaterThan(700)
    const latest = pane(win).getByRole('button', { name: /^(Jump to latest|New messages)$/ })
    if (await latest.isVisible()) await latest.click()
    // Large content growth (e.g. a tool result or loaded image) follows in one frame,
    // without an animated tail that keeps moving toward the bottom.
    const resizeGap = await scroll.evaluate(async (el) => {
      const growth = document.createElement('div')
      growth.style.height = '900px'
      growth.style.flexShrink = '0'
      el.querySelector('.chat-col')!.append(growth)
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      const gap = el.scrollHeight - el.clientHeight - el.scrollTop
      growth.remove()
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      return gap
    })
    expect(resizeGap).toBeLessThan(2)
    // Not input that pauses follow: a click on the empty margin beside the column, a sideways
    // swipe with vertical noise, or the viewport shrinking under the composer.
    const followGap = (): Promise<number> =>
      scroll.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop)
    await scroll.click({ position: { x: 4, y: 40 } })
    await scroll.hover()
    await win.mouse.wheel(-40, -3)
    await composer(win).fill('one\ntwo\nthree\nfour\nfive')
    const grown = await scroll.evaluate((el) => el.scrollHeight)
    await expect.poll(() => scroll.evaluate((el) => el.scrollHeight)).toBeGreaterThan(grown + 50)
    await expect(latest).toBeHidden()
    await expect.poll(followGap).toBeLessThan(2)
    await composer(win).fill('')
    await scroll.hover()
    await win.mouse.wheel(0, -12)
    await expect(latest).toBeVisible()
    // The button shows on the wheel event; the 12px themselves are scrolled a moment later.
    await win.waitForTimeout(150)
    const paused = await scroll.evaluate((el) => ({ top: el.scrollTop, height: el.scrollHeight }))
    await expect
      .poll(() => scroll.evaluate((el) => el.scrollHeight))
      .toBeGreaterThan(paused.height + 50)
    expect(await scroll.evaluate((el) => el.scrollTop)).toBeCloseTo(paused.top, 0)
    // Reading farther up stays put too. The explicit latest button resumes following.
    const beforeReading = await scroll.evaluate((el) => el.scrollTop)
    await win.mouse.wheel(0, -300)
    await expect.poll(() => scroll.evaluate((el) => el.scrollTop)).toBeLessThan(beforeReading - 100)
    const reading = await scroll.evaluate((el) => ({ top: el.scrollTop, height: el.scrollHeight }))
    await expect
      .poll(() => scroll.evaluate((el) => el.scrollHeight))
      .toBeGreaterThan(reading.height + 50)
    expect(await scroll.evaluate((el) => el.scrollTop)).toBeCloseTo(reading.top, 0)
    await latest.click()
    await expect(latest).toBeHidden()
    await expect
      .poll(() => scroll.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop))
      .toBeLessThan(2)
    await expect(pane(win).getByRole('button', { name: 'Stop (Esc)' })).toBeHidden({
      timeout: 10_000
    })

    // ---- Stop interrupts the turn without an error.
    await composer(win).fill('slow')
    await composer(win).press('Enter')
    // While it streams, its words are spans that fade in, in a block that eases in (#62).
    const streaming = pane(win).locator('.cmsg.agent.streaming')
    await expect(streaming.locator('.md-in .md-w').first()).toBeVisible()
    await pane(win).getByRole('button', { name: 'Stop (Esc)' }).click()
    await expect(pane(win).locator('.cnote', { hasText: 'Interrupted' })).toBeVisible()
    // Once it ends the text is plain again: nothing left to animate.
    await expect(pane(win).locator('.md-w, .md-in')).toHaveCount(0)
    await expect(pane(win).locator('.cnote.error')).toHaveCount(0)
    await expect(pane(win).getByRole('button', { name: 'Stop (Esc)' })).toBeHidden()

    // ---- No way to the CLI's own screen (#110): no header switch, no menu item.
    await expect(pane(win).getByRole('group', { name: 'Show pane as' })).toHaveCount(0)
    await pane(win)
      .getByRole('button', { name: /^Pane actions|^More$/ })
      .first()
      .click()
    await expect(win.getByRole('menuitem', { name: /Show as terminal/ })).toHaveCount(0)
    await win.keyboard.press('Escape')

    // ---- Attach: main's picker; an image goes as an image, a text file as a path.
    const notes = path.join(home, 'proj', 'notes.md')
    const pic = path.join(home, 'proj', 'pic.png')
    fs.writeFileSync(notes, '# notes')
    // A real 1×1 PNG, so the sent message can show it (#50).
    const png =
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=='
    fs.writeFileSync(pic, Buffer.from(png, 'base64'))
    await app.evaluate(
      ({ dialog }, files) => {
        dialog.showOpenDialog = (async () => ({ canceled: false, filePaths: files })) as never
      },
      [notes, pic]
    )
    await pane(win).getByRole('button', { name: 'Attach files' }).click()
    await expect(pane(win).getByRole('img', { name: 'Pasted image 1' })).toBeVisible()
    await expect(pane(win).locator('.cc-file')).toHaveText('notes.md')
    // ---- Preview before sending (#163): a pasted image opens full size; the draft stays.
    await composer(win).fill('draft stays')
    await composer(win).evaluate((box, data) => {
      const bytes = Uint8Array.from(atob(data), (c) => c.charCodeAt(0))
      const dt = new DataTransfer()
      dt.items.add(new File([bytes], 'shot.png', { type: 'image/png' }))
      box.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true }))
    }, png)
    const thumb = pane(win).getByRole('button', { name: 'Preview image 1 of 2' })
    await expect(pane(win).getByRole('button', { name: 'Preview image 2 of 2' })).toBeVisible()
    await thumb.click()
    const preview = win.getByRole('dialog', { name: 'Image 1 of 2' })
    await expect(preview.locator('img')).toHaveAttribute('src', `data:image/png;base64,${png}`)
    await win.keyboard.press('ArrowRight')
    await expect(win.getByRole('dialog', { name: 'Image 2 of 2' })).toBeVisible()
    await win.keyboard.press('Escape')
    await expect(win.locator('.chat-viewer')).toHaveCount(0)
    await expect(thumb).toBeFocused()
    await expect(composer(win)).toHaveValue('draft stays')
    // Keyboard: Enter on the focused thumbnail opens it; a click on the image closes it.
    await thumb.press('Enter')
    await expect(win.getByRole('dialog', { name: 'Image 1 of 2' })).toBeVisible()
    await win.locator('.chat-viewer img').click()
    await expect(win.locator('.chat-viewer')).toHaveCount(0)
    // × removes the image and opens nothing.
    await pane(win).getByRole('button', { name: 'Remove image' }).last().click()
    await expect(win.locator('.chat-viewer')).toHaveCount(0)
    await expect(pane(win).getByRole('button', { name: 'Preview image 1 of 1' })).toBeVisible()
    await expect(composer(win)).toHaveValue('draft stays')
    await composer(win).fill('read this')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.user').last()).toContainText(
      /read this\s+Attached files:\s+- .*notes\.md/
    )
    await expect(pane(win).locator('.cc-file')).toHaveCount(0)
    // The sent image shows as a tile, opens full size, and Esc closes it.
    const tile = pane(win).getByRole('button', { name: 'Open image 1 of 1' })
    await expect(tile).toBeVisible()
    await expect(pane(win).locator('.cmsg-imgs')).toHaveCount(0)
    await tile.click()
    const viewer = win.getByRole('dialog', { name: 'Image' })
    await expect(viewer.locator('img')).toHaveAttribute('src', `data:image/png;base64,${png}`)
    await win.keyboard.press('Escape')
    await expect(viewer).toHaveCount(0)
    // The thumbnail is saved with the view (after a short debounce).
    await expect
      .poll(() => {
        try {
          return fs.readFileSync(path.join(userData, 'chats', 'p-chat.json'), 'utf8')
        } catch {
          return ''
        }
      })
      .toContain(`"thumbs":["data:image/png;base64,${png}"]`)

    // ---- Quit and relaunch: the conversation view comes back and resumes its session.
    await app.close()
    await expect.poll(() => chatPids()).toHaveLength(0)
    ;({ app, win } = await launch(home, userData))
    await expect(pane(win).locator('.cmsg.user').first()).toHaveText('hi there')
    await expect(pane(win).locator('.chat-it.enter')).toHaveCount(0)
    await expect(pane(win).getByRole('button', { name: 'Open image 1 of 1' })).toBeVisible()
    await composer(win).fill('after restart')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText(
      'session resumed-resumed-fake-new'
    )

    // ---- New conversation empties the view and starts a fresh session; the old one is kept in
    // History under its own id (#182), so its saved view stays.
    // In the ⋯ menu now (#89); the lone chat's ⋯ is "More".
    await pane(win).getByRole('button', { name: 'More' }).click()
    await win.getByRole('menuitem', { name: 'New conversation' }).click()
    await expect(pane(win).locator('.chat.first')).toBeVisible()
    await composer(win).fill('fresh')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText('session fake-new')
    // Named from its reply (#183): "Starting fresh in session fake-new".
    await expect(pane(win).locator('.ph-title')).toHaveText('Starting fresh in session fake-new')

    // ---- Closing stops its process; the chat goes to the project's History (while a turn
    // runs, closing asks first, as for a terminal).
    await expect(pane(win).locator('.st')).toHaveText(/idle|done/)
    await pane(win).getByRole('button', { name: 'More' }).click()
    await win.getByRole('menuitem', { name: 'Close pane' }).click()
    await expect.poll(() => chatPids()).toHaveLength(0)
    const chats = path.join(userData, 'chats')
    const old = path.join(chats, 'p-chat.json')
    const others = (): string[] => fs.readdirSync(chats).filter((f) => f !== 'p-chat.json')
    await expect.poll(others).toHaveLength(1)
    const saved = path.join(chats, others()[0]!)
    expect(fs.existsSync(old)).toBe(true)
    const side = win.getByRole('complementary', { name: 'Sidebar' })
    await side.locator('.ws-row', { hasText: 'main' }).click()
    const history = win.getByRole('region', { name: 'History' })
    await expect(history.locator('.pj-row', { hasText: 'fresh' })).toBeVisible()
    await expect(history.locator('.pj-row')).toHaveCount(2)

    // ---- Reopening from History carries on the conversation, view and all.
    await history.locator('.pj-row', { hasText: 'fresh' }).click()
    await expect(pane(win).locator('.cmsg.user').last()).toHaveText('fresh')
    await composer(win).fill('back again')
    await composer(win).press('Enter')
    await expect(pane(win).locator('.cmsg.agent').last()).toContainText('session resumed-fake-new')

    // ---- Delete asks first: "Keep it" leaves the History entry alone.
    await expect(pane(win).locator('.st')).toHaveText(/idle|done/)
    await pane(win).getByRole('button', { name: 'More' }).click()
    await win.getByRole('menuitem', { name: 'Close pane' }).click()
    await side.locator('.ws-row', { hasText: 'main' }).click()
    await history.getByRole('button', { name: 'Delete Starting fresh' }).click()
    const confirm = win.getByRole('alertdialog', { name: 'Delete “Starting fresh' })
    await confirm.getByRole('button', { name: 'Keep it' }).click()
    await expect(confirm).toBeHidden()
    await expect(history.locator('.pj-row', { hasText: 'fresh' })).toBeVisible()

    // ---- An open chat is deleted from its right-click menu: stopped, not archived, view gone.
    await history.locator('.pj-row', { hasText: 'fresh' }).click()
    await expect(pane(win).locator('.cmsg.user').last()).toHaveText('back again')
    await side.locator('.ws-row', { hasText: 'main' }).click()
    const openChats = win.getByRole('region', { name: 'Open chats' })
    await openChats.locator('.pj-row', { hasText: 'fresh' }).click({ button: 'right' })
    await win.getByRole('menuitem', { name: 'Delete chat…' }).click()
    await confirm.getByRole('button', { name: 'Delete chat' }).click()
    await expect(openChats).toHaveCount(0)
    await expect(history.locator('.pj-row', { hasText: 'fresh' })).toHaveCount(0)
    await expect(history.locator('.pj-row')).toHaveCount(1)
    await expect.poll(() => chatPids()).toHaveLength(0)
    await expect.poll(() => fs.existsSync(saved)).toBe(false)
    expect(fs.existsSync(old)).toBe(true)
    await app.close()
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

test('a chat continues as another claude account: conversation copied, same pane', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-chat-switch-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  const proj = path.join(home, 'proj')
  fs.mkdirSync(proj, { recursive: true })
  fs.mkdirSync(userData, { recursive: true })
  const account = (id: string, name: string, signedIn = true) => ({
    id,
    name,
    configDir: `~/.wraithgrid/accounts/${name}`,
    color: '#7c5cff',
    signedIn,
    imported: false
  })
  fs.writeFileSync(
    path.join(userData, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: FAKE_CLAUDE,
      accounts: [
        account('a-work', 'work'),
        account('a-home', 'home'),
        account('a-new', 'fresh', false)
      ],
      workspaces: [
        {
          id: 'ws-main',
          name: 'main',
          panes: [
            { id: 'p-chat', accountId: 'a-work', cwd: '~/proj', title: 'proj', view: 'chat' }
          ],
          layout: null
        }
      ],
      activeWorkspace: 'ws-main',
      recentFolders: [],
      settings: { defaultAccountId: 'a-work', checkUpdatesOnLaunch: false }
    })
  )
  const { app, win } = await launch(home, userData)
  try {
    const box = win.getByLabel('Message', { exact: true })
    await box.fill('remember PLUM')
    await box.press('Enter')
    const agent = win.locator('.cmsg.agent')
    await expect(agent.first()).toContainText('accounts/work, session fake-new')
    const enc = proj.replace(/[^A-Za-z0-9]/g, '-')
    const inWork = path.join(home, '.wraithgrid/accounts/work/projects', enc, 'fake-new.jsonl')
    await expect.poll(() => fs.existsSync(inWork)).toBe(true)

    // The account chip lists the claude accounts; one not signed in asks to sign in instead.
    await win.getByRole('button', { name: 'Account: work. Continue as another account' }).click()
    const list = win.getByRole('listbox', { name: 'Accounts' })
    await expect(list.getByRole('option', { name: /fresh/ })).toContainText('Not signed in')
    await list.getByRole('option', { name: /^home/ }).click()

    const dlg = win.getByRole('dialog', { name: 'Continue this conversation as home?' })
    await expect(dlg).toContainText('copied into home’s folder')
    await dlg.getByRole('button', { name: 'Continue as home' }).click()
    await expect(dlg).toHaveCount(0)

    // Same pane, same conversation: copied into home's dir and resumed there.
    const inHome = path.join(home, '.wraithgrid/accounts/home/projects', enc, 'fake-new.jsonl')
    expect(fs.readFileSync(inHome, 'utf8')).toContain('remember PLUM')
    expect(fs.existsSync(inWork)).toBe(true)
    await expect(win.getByRole('separator', { name: /^Continued as home · / })).toBeVisible()
    await expect(
      win.getByRole('button', { name: 'Account: home. Continue as another account' })
    ).toBeVisible()
    await expect(agent).toHaveCount(1)
    await box.fill('what was it?')
    await box.press('Enter')
    await expect(agent.nth(1)).toContainText('accounts/home, session resumed-fake-new')

    // Saved: the pane now belongs to home.
    await expect
      .poll(() => {
        try {
          const c = JSON.parse(fs.readFileSync(path.join(userData, 'config.json'), 'utf8'))
          return c.workspaces[0].panes[0].accountId
        } catch {
          return null
        }
      })
      .toBe('a-home')
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

test('at its limit a chat carries on as the next account, and a refused message is sent again (#61)', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-auto-switch-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  fs.mkdirSync(path.join(home, 'proj'), { recursive: true })
  fs.mkdirSync(userData, { recursive: true })
  const account = (id: string, name: string) => ({
    id,
    name,
    configDir: `~/.wraithgrid/accounts/${name}`,
    color: '#7c5cff',
    signedIn: true,
    imported: false
  })
  fs.writeFileSync(
    path.join(userData, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: FAKE_CLAUDE,
      accounts: [account('a-work', 'work'), account('a-home', 'home'), account('a-spare', 'spare')],
      workspaces: [
        {
          id: 'ws-main',
          name: 'main',
          panes: [
            { id: 'p-chat', accountId: 'a-work', cwd: '~/proj', title: 'proj', view: 'chat' }
          ],
          layout: null
        }
      ],
      activeWorkspace: 'ws-main',
      recentFolders: [],
      // Switching on its own (#161 made Ask first the default).
      settings: { defaultAccountId: 'a-work', checkUpdatesOnLaunch: false, autoSwitchMode: 'auto' }
    })
  )
  const { app, win } = await launch(home, userData)
  try {
    const box = win.getByLabel('Message', { exact: true })
    const chip = (name: string) =>
      win.getByRole('button', { name: `Account: ${name}. Continue as another account` })

    // At 97% of work's 5-hour window (over the default 95%) the chat moves on to home.
    await box.fill('nearly out')
    await box.press('Enter')
    await expect(
      win.locator('.cnote', { hasText: 'work reached 97% of its 5-hour limit' })
    ).toHaveText('work reached 97% of its 5-hour limit: switching to home')
    await expect(win.getByRole('separator', { name: /^Continued as home · / })).toBeVisible()
    await expect(chip('home')).toBeVisible()

    // home refuses a message at its limit: on to spare (work is still at 97%), sent again there.
    await box.fill('over limit')
    await expect(win.getByRole('button', { name: 'Send (Enter)' })).toBeEnabled()
    await box.press('Enter')
    await expect(win.locator('.cnote', { hasText: 'home hit its usage limit' })).toHaveText(
      'home hit its usage limit: switching to spare'
    )
    await expect(chip('spare')).toBeVisible()
    await expect(win.locator('.cmsg.agent').last()).toContainText(
      'over limit (config ' + path.join(home, '.wraithgrid/accounts/spare')
    )
    await expect(win.locator('.cmsg.user', { hasText: 'over limit' })).toHaveCount(2)
  } finally {
    await app.close()
  }
})

test('at its limit a chat asks before switching: Stay, then Switch & resend, then never again (#161)', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-ask-switch-'))
  const home = path.join(tmp, 'home')
  const userData = path.join(tmp, 'userdata')
  fs.mkdirSync(path.join(home, 'proj'), { recursive: true })
  fs.mkdirSync(userData, { recursive: true })
  const account = (id: string, name: string) => ({
    id,
    name,
    configDir: `~/.wraithgrid/accounts/${name}`,
    color: '#7c5cff',
    signedIn: true,
    imported: false
  })
  fs.writeFileSync(
    path.join(userData, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: FAKE_CLAUDE,
      accounts: [account('a-work', 'work'), account('a-home', 'home'), account('a-spare', 'spare')],
      workspaces: [
        {
          id: 'ws-main',
          name: 'main',
          panes: [
            { id: 'p-chat', accountId: 'a-home', cwd: '~/proj', title: 'proj', view: 'chat' }
          ],
          layout: null
        }
      ],
      activeWorkspace: 'ws-main',
      recentFolders: [],
      settings: { defaultAccountId: 'a-work', checkUpdatesOnLaunch: false }
    })
  )
  const { app, win } = await launch(home, userData)
  try {
    const box = win.getByLabel('Message', { exact: true })
    const chip = (name: string) =>
      win.getByRole('button', { name: `Account: ${name}. Continue as another account` })
    const ask = win.getByRole('alertdialog', { name: 'Switch to spare?' })

    // At 97% the chat stops and asks; nothing switches until it is answered.
    await box.fill('nearly out')
    await box.press('Enter')
    await expect(ask).toContainText('home reached 97% of its 5-hour limit · in “Noted”') // named from its reply (#183)
    await expect(ask).toContainText('Nothing is sent again')
    await expect(ask.getByRole('button', { name: 'Switch', exact: true })).toBeFocused()
    await expect(win.locator('.cnote', { hasText: 'switching to' })).toHaveCount(0)

    // Esc is Stay: same account, and not asked again after the next turn at the same limit.
    await win.keyboard.press('Escape')
    await expect(ask).toHaveCount(0)
    await expect(chip('home')).toBeVisible()
    await box.fill('nearly out again')
    await box.press('Enter')
    await expect(win.locator('.cmsg.agent', { hasText: 'Noted.' })).toHaveCount(2)
    await win.waitForTimeout(600)
    await expect(ask).toHaveCount(0)

    // A refused message asks again, to resend it; Don't ask again turns asking off.
    await box.fill('over limit')
    await expect(win.getByRole('button', { name: 'Send (Enter)' })).toBeEnabled()
    await box.press('Enter')
    await expect(ask).toContainText('home hit its usage limit')
    await expect(ask).toContainText('Your last message is sent again.')
    await ask.getByRole('checkbox', { name: 'Don’t ask again' }).check()
    await ask.getByRole('button', { name: 'Switch & resend' }).click()
    await expect(ask).toHaveCount(0)
    await expect(chip('spare')).toBeVisible()
    await expect(win.locator('.cmsg.agent').last()).toContainText(
      'over limit (config ' + path.join(home, '.wraithgrid/accounts/spare')
    )
    await expect
      .poll(
        () =>
          JSON.parse(fs.readFileSync(path.join(userData, 'config.json'), 'utf8')).settings
            .autoSwitchMode
      )
      .toBe('auto')
  } finally {
    await app.close()
  }
})

test('undo / redo in the message box: words, a pick, history, a paste, send (#187)', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wraithgrid-undo-'))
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
          panes: [
            { id: 'p-chat', accountId: 'a-work', cwd: '~/proj', title: 'proj', view: 'chat' },
            { id: 'p-two', accountId: 'a-work', cwd: '~/proj', title: 'two', view: 'chat' }
          ],
          layout: {
            type: 'split',
            dir: 'row',
            sizes: [50, 50],
            children: [
              { type: 'pane', paneId: 'p-chat' },
              { type: 'pane', paneId: 'p-two' }
            ]
          }
        }
      ],
      activeWorkspace: 'ws-main',
      recentFolders: [],
      settings: { checkUpdatesOnLaunch: false }
    })
  )
  const { app, win } = await launch(home, userData)
  try {
    const box = win.locator('section.pane').first().getByLabel('Message', { exact: true })
    const other = win.locator('section.pane').nth(1).getByLabel('Message', { exact: true })
    const sel = () =>
      box.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd])
    const undoKey = 'ControlOrMeta+z'
    const redoKey = 'ControlOrMeta+Shift+z'
    await expect(win.getByRole('button', { name: /^Model:/ }).first()).toBeVisible()

    // ---- Typing comes off a word at a time and back; the caret goes with it.
    await box.click()
    await box.pressSequentially('fix the bug', { delay: 20 })
    await win.keyboard.press(undoKey)
    await expect(box).toHaveValue('fix the')
    await win.keyboard.press(undoKey)
    await expect(box).toHaveValue('fix')
    expect(await sel()).toEqual([3, 3])
    await win.keyboard.press(redoKey)
    await expect(box).toHaveValue('fix the')
    if (process.platform !== 'darwin') {
      await win.keyboard.press('Control+y')
      await expect(box).toHaveValue('fix the bug')
    } else await win.keyboard.press(redoKey)
    // Redo in the box is the box's: Ctrl+Shift+Z (also Zoom pane) zoomed nothing.
    await expect(win.locator('section.pane:not(.hidden)')).toHaveCount(2)

    // ---- Select all + delete comes back whole, selected.
    await win.keyboard.press('ControlOrMeta+a')
    await win.keyboard.press('Backspace')
    await expect(box).toHaveValue('')
    await win.keyboard.press(undoKey)
    await expect(box).toHaveValue('fix the bug')
    expect(await sel()).toEqual([0, 11])

    // ---- A paste is one step.
    await app.evaluate(({ clipboard }) => clipboard.writeText(' and the tests'))
    await win.keyboard.press('End')
    await win.keyboard.press('ControlOrMeta+v')
    await expect(box).toHaveValue('fix the bug and the tests')
    await win.keyboard.press(undoKey)
    await expect(box).toHaveValue('fix the bug')

    // ---- A / menu pick is one step: back to what was typed.
    await box.fill('')
    await box.pressSequentially('/comp', { delay: 20 })
    await expect(win.getByRole('listbox', { name: 'Commands' })).toBeVisible()
    await win.keyboard.press('Enter')
    await expect(box).toHaveValue('/compact ')
    await win.keyboard.press(undoKey)
    await expect(box).toHaveValue('/comp')
    // Brought back, it opens no menu over it.
    await expect(win.getByRole('listbox', { name: 'Commands' })).toHaveCount(0)

    // ---- Send, then Ctrl+Z puts the draft back; a history step (↑) is one step too.
    await box.fill('hi there')
    await box.press('Enter')
    await expect(win.locator('.cmsg.user').first()).toHaveText('hi there')
    await expect(box).toHaveValue('')
    await win.keyboard.press(undoKey)
    await expect(box).toHaveValue('hi there')
    await box.fill('')
    await win.keyboard.press('ArrowUp')
    await expect(box).toHaveValue('hi there')
    await win.keyboard.press(undoKey)
    await expect(box).toHaveValue('')

    // ---- Each pane its own history; Ctrl+Z with nothing to undo does nothing anywhere.
    await other.click()
    await win.keyboard.press(undoKey)
    await expect(other).toHaveValue('')
    await expect(box).toHaveValue('')
    await expect(win.locator('section.pane')).toHaveCount(2)
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

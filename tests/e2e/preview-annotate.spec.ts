// Preview annotations (#171): Annotate highlights what's under the pointer, a click pins a
// numbered note instead of clicking, and Send to chat attaches one screenshot with the markers
// plus a block per note whose selector names the clicked element. Off again, the page clicks.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test } from '@playwright/test'

const ROOT = path.resolve(__dirname, '../..')
const SERVER = path.join(ROOT, 'tests/fixtures/dev-server.mjs')
/** `WRAITHGRID_E2E_SHOTS=<dir>`: save screenshots of the highlight, the notes and the image. */
const SHOTS = process.env.WRAITHGRID_E2E_SHOTS

test('annotate elements of the preview and send the notes to the chat', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wg-annotate-'))
  const home = path.join(tmp, 'home')
  const data = path.join(tmp, 'data')
  fs.mkdirSync(path.join(home, 'site'), { recursive: true })
  fs.mkdirSync(data)
  fs.writeFileSync(
    path.join(data, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: path.join(ROOT, 'tests/fixtures/fake-claude.sh'),
      accounts: [
        {
          id: 'work',
          name: 'work',
          cli: 'claude',
          configDir: '~/.wraithgrid/accounts/work',
          color: '#7c5cff',
          signedIn: true
        }
      ],
      workspaces: [
        {
          id: 'ws',
          name: 'site',
          folder: '~/site',
          accountId: 'work',
          panes: [],
          layout: null,
          preview: { command: `node "${SERVER}"`, url: '' }
        }
      ],
      activeWorkspace: 'ws',
      recentFolders: [],
      settings: { checkUpdatesOnLaunch: false }
    })
  )
  const app = await electron.launch({
    args: [path.join(ROOT, 'out/main/index.js')],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: data }
  })
  const win = await app.firstWindow()
  // The window's own capture: Playwright's element shots leave the <webview>'s page out of place.
  const shot = async (name: string, el = win.locator('section.pane:not(.is-chat)')) => {
    if (!SHOTS) return
    fs.mkdirSync(SHOTS, { recursive: true })
    const r = (await el.boundingBox())!
    const png = await app.evaluate(
      async ({ BrowserWindow }, rect) => {
        const img = await BrowserWindow.getAllWindows()[0]!.webContents.capturePage(rect)
        return img.toPNG().toString('base64')
      },
      {
        x: Math.round(r.x),
        y: Math.round(r.y),
        width: Math.round(r.width),
        height: Math.round(r.height)
      }
    )
    fs.writeFileSync(path.join(SHOTS, name), Buffer.from(png, 'base64'))
  }
  // Script in the preview's own page.
  const guest = <T>(js: string) =>
    app.evaluate(async ({ webContents }, code) => {
      const wv = webContents.getAllWebContents().find((w) => w.getType() === 'webview')
      return (wv ? await wv.executeJavaScript(code) : null) as unknown
    }, js) as Promise<T>
  try {
    await win.waitForSelector('.app .tb')
    await win.keyboard.press('Control+Shift+P')
    await win.getByPlaceholder(/Search panes, projects/).fill('preview')
    await win.getByRole('option', { name: /Preview: open for site/ }).click()
    const pane = win.locator('section.pane:not(.is-chat)')
    const address = pane.getByLabel('Address')
    await expect(address).toHaveValue(/^http:\/\/127\.0\.0\.1:\d+\/$/, { timeout: 15_000 })
    const url = await address.inputValue()
    // The first page is in before moving on (its load would reset the address).
    await expect.poll(() => guest<string>('document.title'), { timeout: 15_000 }).toBe('PREVIEW OK')
    await address.fill(`${url}annotate`)
    await address.press('Enter')
    await expect.poll(() => guest<string>('document.title'), { timeout: 15_000 }).toBe('ANNOTATE')

    // Where an element of the page is on the screen (the page's CSS px → the window's).
    const webview = pane.locator('webview')
    const at = async (selector: string) => {
      const r = await guest<{ x: number; y: number; w: number }>(
        `(() => { const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: innerWidth } })()`
      )
      const box = (await webview.boundingBox())!
      const s = box.width / r.w
      return { x: box.x + r.x * s, y: box.y + r.y * s }
    }
    const hover = async (selector: string) => {
      const p = await at(selector)
      await win.mouse.move(p.x - 30, p.y - 10)
      await win.mouse.move(p.x, p.y, { steps: 6 })
      return p
    }

    const toggle = pane.getByRole('button', { name: /^Annotate/ })
    await toggle.click()
    await expect(toggle).toHaveAttribute('aria-pressed', 'true')
    const bar = pane.locator('.pv-ann-bar')
    await expect(bar).toContainText('Click an element to annotate it')

    // Hover: the element is outlined and named, like DevTools' picker.
    await hover('button.primary')
    await expect(pane.locator('.pv-ann-hover')).toBeVisible()
    await expect(pane.locator('.pv-ann-tag')).toContainText('button.btn.primary')
    await shot('hover.png')

    // A click pins note 1 (the button's own click doesn't happen) and opens its comment box.
    await win.mouse.down()
    await win.mouse.up()
    const comment1 = pane.getByLabel('Comment for note 1')
    await expect(comment1).toBeFocused()
    await comment1.fill('Make this button bigger')
    await comment1.press('Enter')
    await expect(comment1).toHaveCount(0)
    expect(await guest<string>('document.title')).toBe('ANNOTATE')

    // A link is picked, not followed; that note can be removed again.
    await hover('#away')
    await win.mouse.down()
    await win.mouse.up()
    await pane.getByLabel('Comment for note 2').fill('remove me')
    await pane
      .getByRole('group', { name: 'Note 2' })
      .getByRole('button', { name: 'Remove' })
      .click()
    await expect(pane.getByRole('button', { name: /^Note 2/ })).toHaveCount(0)
    expect(await guest<string>('location.pathname')).toBe('/annotate')

    // Note 2 on the second card's heading.
    await hover('section:nth-of-type(2) h2')
    await win.mouse.down()
    await win.mouse.up()
    const comment2 = pane.getByLabel('Comment for note 2')
    await comment2.fill('This heading is misaligned')
    // Off the page, no highlight.
    await win.mouse.move(5, 5)
    await expect(pane.locator('.pv-ann-hover')).toHaveCount(0)
    // …also when the page moves meanwhile (a frame with new boxes); note 2's box follows it.
    const box2 = pane.locator('.pv-ann-box').last()
    const y2 = (await box2.boundingBox())!.y
    await guest(`document.body.style.paddingTop = '60px'`)
    await expect.poll(async () => (await box2.boundingBox())!.y).not.toBe(y2)
    await expect(pane.locator('.pv-ann-hover')).toHaveCount(0)
    await guest(`document.body.style.paddingTop = ''`)
    await expect.poll(async () => (await box2.boundingBox())!.y).toBe(y2)
    await expect(pane.locator('.pv-ann-hover')).toHaveCount(0)
    await shot('notes-comment.png')
    await comment2.press('Enter')
    await expect(
      pane.getByRole('button', { name: 'Note 1: Make this button bigger' })
    ).toBeVisible()
    await expect(
      pane.getByRole('button', { name: 'Note 2: This heading is misaligned' })
    ).toBeVisible()
    await shot('notes.png')
    // Back over the page, the highlight is back; off it again, gone.
    await hover('section:nth-of-type(2) h2')
    await expect(pane.locator('.pv-ann-tag')).toContainText('h2.title')
    await win.mouse.move(5, 5)
    await expect(pane.locator('.pv-ann-hover')).toHaveCount(0)
    // A pin opens its note for editing.
    await pane.getByRole('button', { name: /^Note 1/ }).click()
    await expect(pane.getByLabel('Comment for note 1')).toHaveValue('Make this button bigger')
    await pane.getByLabel('Comment for note 1').press('Escape')

    // Send to chat: one image with the markers, the notes as text, in the project's chat.
    await bar.getByRole('button', { name: 'Send to chat' }).click()
    const chat = win.locator('section.pane.is-chat')
    await expect(chat.locator('[aria-label="Attached reports"]')).toContainText(
      'Preview /annotate · 2 notes · 0 console errors · 0 failed requests'
    )
    const img = chat.locator('.cc-img img')
    await expect(img).toHaveCount(1)
    // The markers are on it: pixels in their colour.
    const marked = await img.evaluate(async (el: HTMLImageElement) => {
      await el.decode()
      const c = document.createElement('canvas')
      c.width = el.naturalWidth
      c.height = el.naturalHeight
      const ctx = c.getContext('2d')!
      ctx.drawImage(el, 0, 0)
      const d = ctx.getImageData(0, 0, c.width, c.height).data
      let n = 0
      for (let i = 0; i < d.length; i += 4)
        if (d[i]! > 220 && d[i + 1]! < 90 && d[i + 2]! > 70 && d[i + 2]! < 120) n++
      return { n, src: el.src }
    })
    expect(marked.n).toBeGreaterThan(400)
    if (SHOTS)
      fs.writeFileSync(
        path.join(SHOTS, 'sent-image.png'),
        Buffer.from(marked.src.replace(/^data:image\/\w+;base64,/, ''), 'base64')
      )
    await shot('chat-attached.png', chat)
    // Annotate is off once the notes went.
    await expect(toggle).toHaveAttribute('aria-pressed', 'false')

    const box = chat.getByLabel('Message', { exact: true })
    await box.fill('Fix these')
    await box.press('Enter')
    const sent = chat.locator('.cmsg.user').last()
    await expect(sent).toContainText('Fix these', { timeout: 15_000 })
    await expect(sent).toContainText('1. Make this button bigger')
    await expect(sent).toContainText('2. This heading is misaligned')
    await expect(sent).toContainText('Element: <button class="btn primary">')
    // Every selector names the element that was clicked.
    const text = await sent.innerText()
    const selectors = [...text.matchAll(/Selector: (.+)/g)].map((m) => m[1]!.trim())
    expect(selectors).toHaveLength(2)
    const named = await guest<string[]>(
      `${JSON.stringify(selectors)}.map((s) => { const all = document.querySelectorAll(s); return all.length + ':' + (all[0] ? all[0].textContent.trim() : '') })`
    )
    expect(named).toEqual(['1:Buy now', '1:Help'])

    // Off: clicks and links work as before.
    await toggle.click()
    await expect(toggle).toHaveAttribute('aria-pressed', 'true')
    await toggle.click()
    await expect(toggle).toHaveAttribute('aria-pressed', 'false')
    // The page has stopped picking (the command reaches it a moment after the click).
    await expect
      .poll(() => guest<boolean>('!!document.querySelector("style[data-wraithgrid-annotate]")'))
      .toBe(false)
    await hover('button.primary')
    await win.mouse.down()
    await win.mouse.up()
    await expect.poll(() => guest<string>('document.title')).toBe('clicked')
    await hover('#away')
    await win.mouse.down()
    await win.mouse.up()
    await expect.poll(() => guest<string>('location.pathname')).toBe('/two')
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

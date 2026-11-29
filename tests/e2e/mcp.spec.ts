// MCP servers (#172) against the fake claude and fake codex (tests/fixtures/fake-mcp.mjs): one
// dialog adds a stdio server to a claude and a codex account, both list it, Remove takes it out
// of both; a project's own server goes into its .mcp.json. The env value reaches each CLI and
// never the screen.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, expect, test } from '@playwright/test'

const ROOT = path.resolve(__dirname, '../..')
const SECRET = 'sekrit-e2e-7731'
test.skip(process.platform === 'win32', 'POSIX-only fixture')

test('mcp: add a server to claude and codex accounts in one dialog, list it, remove it', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wg-mcp-'))
  const home = path.join(tmp, 'home')
  const data = path.join(tmp, 'data')
  const proj = path.join(home, 'proj')
  const claudeDir = path.join(home, '.wraithgrid/accounts/work')
  const codexDir = path.join(home, '.wraithgrid/accounts/codex')
  for (const d of [proj, data, claudeDir, codexDir]) fs.mkdirSync(d, { recursive: true })
  fs.writeFileSync(
    path.join(data, 'config.json'),
    JSON.stringify({
      version: 1,
      claudePath: path.join(ROOT, 'tests/fixtures/fake-claude.sh'),
      accounts: [
        { id: 'work', name: 'work', cli: 'claude', configDir: '~/.wraithgrid/accounts/work' },
        { id: 'codex', name: 'cx', cli: 'codex', configDir: '~/.wraithgrid/accounts/codex' }
      ].map((a) => ({ ...a, color: '#7c5cff', signedIn: true })),
      workspaces: [
        { id: 'ws', name: 'project', folder: '~/proj', accountId: 'work', panes: [], layout: null }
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
  const servers = (dir: string) => (): Record<string, { env?: Record<string, string> }> => {
    try {
      return JSON.parse(fs.readFileSync(path.join(dir, 'fake-mcp.json'), 'utf8'))
    } catch {
      return {}
    }
  }
  const shots = process.env.WRAITHGRID_E2E_SHOTS
  const app = await electron.launch({
    args: [path.join(ROOT, 'out/main/index.js')],
    env: { ...process.env, HOME: home, WRAITHGRID_USER_DATA_DIR: data }
  })
  try {
    const win = await app.firstWindow()
    await win.waitForSelector('.app')
    await win.getByRole('button', { name: 'More' }).click()
    await win.getByRole('menuitem', { name: 'MCP servers' }).click()
    await expect(win.getByRole('heading', { name: 'MCP servers', level: 1 })).toBeVisible()
    await expect(win.getByText('No MCP servers yet. Add one with Add server.')).toBeVisible()

    // ---- Add: one dialog, both accounts.
    await win.getByRole('button', { name: 'Add server' }).click()
    const dlg = win.getByRole('dialog', { name: 'Add MCP server' })
    await dlg.getByLabel('Name', { exact: true }).fill('files')
    await dlg.getByLabel('Command', { exact: true }).fill('npx')
    await dlg.getByLabel('Arguments').fill('-y\n@modelcontextprotocol/server-filesystem\n/work')
    await dlg.getByRole('button', { name: 'Add environment variable' }).click()
    await dlg.getByLabel('Environment variable 1 name').fill('API_TOKEN')
    const value = dlg.getByLabel('Environment variable 1 value')
    await value.fill(SECRET)
    await expect(value).toHaveAttribute('type', 'password')
    await dlg.getByLabel('All accounts').check()
    if (shots) await win.screenshot({ path: path.join(shots, 'mcp-add.png') })
    await dlg.getByRole('button', { name: 'Add server' }).click()
    await expect(dlg).toHaveCount(0)

    // Each CLI got it, with the value; the screen shows the key only.
    await expect.poll(() => servers(claudeDir)().files?.env?.API_TOKEN).toBe(SECRET)
    await expect.poll(() => servers(codexDir)().files?.env?.API_TOKEN).toBe(SECRET)
    const row = win.getByRole('listitem', { name: 'files' })
    await expect(row).toBeVisible()
    await expect(
      row.getByText('npx -y @modelcontextprotocol/server-filesystem /work')
    ).toBeVisible()
    await expect(row.getByText('env API_TOKEN')).toBeVisible()
    await expect(row.getByText('work', { exact: true })).toBeVisible()
    await expect(row.getByText('cx', { exact: true })).toBeVisible()
    await expect(row.getByText('connected', { exact: true })).toBeVisible()
    const shown = await win.evaluate(() => document.body.innerText)
    expect(shown).not.toContain(SECRET)
    if (shots) await win.screenshot({ path: path.join(shots, 'mcp-list.png') })

    // ---- Remove: asks once more, then both accounts lose it.
    await win.getByRole('button', { name: 'Remove files', exact: true }).click()
    await expect(win.getByRole('button', { name: 'Confirm remove files', exact: true })).toHaveText(
      'Remove from 2 accounts'
    )
    await win.getByRole('button', { name: 'Confirm remove files', exact: true }).click()
    await expect.poll(() => Object.keys(servers(claudeDir)())).toEqual([])
    await expect.poll(() => Object.keys(servers(codexDir)())).toEqual([])
    await expect(win.getByText('No MCP servers yet. Add one with Add server.')).toBeVisible()

    // ---- A project's own server: into its .mcp.json, listed on its page, removed again.
    const side = win.getByRole('complementary', { name: 'Sidebar' })
    await side.locator('.ws-row', { hasText: 'project' }).click()
    const section = win.getByRole('region', { name: 'Project MCP servers' })
    await expect(section.getByText('Servers only this project uses')).toBeVisible()
    await section.getByRole('button', { name: 'Add server' }).click()
    const pdlg = win.getByRole('dialog', { name: 'Add a server to project' })
    await pdlg.getByLabel('Name', { exact: true }).fill('docs')
    await pdlg.getByRole('radio', { name: 'HTTP' }).click()
    await pdlg.getByLabel('URL').fill('https://docs.example.com/mcp?key=abc123')
    await pdlg.getByRole('button', { name: 'Add server' }).click()
    await expect(pdlg).toHaveCount(0)
    await expect
      .poll(() => {
        try {
          return Object.keys(
            JSON.parse(fs.readFileSync(path.join(proj, '.mcp.json'), 'utf8')).mcpServers
          )
        } catch {
          return []
        }
      })
      .toEqual(['docs'])
    const prow = section.getByRole('listitem', { name: 'docs' })
    await expect(prow.getByText('https://docs.example.com/mcp?key=•••')).toBeVisible()
    await expect(prow.getByText('waiting for approval')).toBeVisible()
    if (shots) await win.screenshot({ path: path.join(shots, 'mcp-project.png') })
    await prow.getByRole('button', { name: 'Remove docs from the project' }).click()
    await expect(prow).toHaveCount(0)
    expect(JSON.parse(fs.readFileSync(path.join(proj, '.mcp.json'), 'utf8')).mcpServers).toEqual({})
  } finally {
    await app.close()
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

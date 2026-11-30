import { describe, expect, it } from 'vitest'
import type { Config } from '../../src/shared/types'
import { mcpAddArgs, mcpRemoveArgs } from '../../src/shared/ipc-contract'
import { checkMcpServer, mcpSupport, type McpServerInput } from '../../src/shared/mcp'
import {
  addArgs,
  createMcp,
  maskArgs,
  maskUrl,
  maskWords,
  parseAgyList,
  parseClaudeList,
  parseClaudeScope,
  parseCodexList,
  projectAccount,
  removeArgs,
  scrub,
  toggleArgs,
  type McpRunner
} from '../../src/main/mcp'
import { emptyMcpForm, formToServer, mergeServers, statusText } from '../../src/renderer/lib/mcp'

const stdio: McpServerInput = {
  name: 'files',
  transport: 'stdio',
  command: 'npx',
  args: ['-y', '@mcp/fs', '/work'],
  url: '',
  env: [{ key: 'API_KEY', value: 'sekrit-123' }],
  headers: []
}
const http: McpServerInput = {
  name: 'sentry',
  transport: 'http',
  command: '',
  args: [],
  url: 'https://mcp.example.com/mcp',
  env: [],
  headers: [{ key: 'Authorization', value: 'Bearer sekrit-456' }]
}

describe('checkMcpServer / mcpSupport', () => {
  it('checks every field and says why', () => {
    const bad = (s: Partial<McpServerInput>) => {
      const r = checkMcpServer({ ...stdio, ...s })
      return r.ok ? '' : r.error
    }
    expect(bad({ name: '-x' })).toMatch(/Name/)
    expect(bad({ name: 'a b' })).toMatch(/Name/)
    expect(bad({ command: '--evil' })).toMatch(/Command/)
    expect(bad({ env: [{ key: '1X', value: 'v' }] })).toMatch(/environment/)
    expect(
      bad({
        env: [
          { key: 'K', value: '1' },
          { key: 'K', value: '2' }
        ]
      })
    ).toMatch(/twice/)
    expect(bad({ transport: 'http', url: 'file:///etc/passwd' })).toMatch(/URL/)
    expect(checkMcpServer({ ...http, headers: [{ key: 'X', value: 'a\r\nInjected: 1' }] }).ok).toBe(
      false
    )
    expect(checkMcpServer({ ...http, name: ' sentry ' })).toMatchObject({
      ok: true,
      server: { name: 'sentry' }
    })
  })

  it('knows what each CLI takes', () => {
    expect(mcpSupport('claude', { transport: 'sse', headers: [] }, 'project')).toBeNull()
    expect(mcpSupport('codex', stdio, 'project')).toMatch(/project/)
    expect(mcpSupport('codex', { transport: 'sse', headers: [] }, 'user')).toMatch(/SSE/)
    expect(mcpSupport('codex', http, 'user')).toMatch(/headers/)
    expect(mcpSupport('agy', http, 'user')).toBeNull()
    expect(mcpSupport('gemini', stdio, 'user')).toMatch(/not managed/)
  })

  it('the IPC schema refuses what is not a server', () => {
    expect(mcpAddArgs.safeParse({ server: stdio, accountIds: [] }).success).toBe(false)
    expect(
      mcpAddArgs.safeParse({ server: { ...stdio, transport: 'ws' }, accountIds: ['a'] }).success
    ).toBe(false)
    expect(mcpAddArgs.safeParse({ server: stdio, accountIds: ['a-1'] }).success).toBe(true)
    expect(mcpRemoveArgs.safeParse({ accountId: 'a', name: '' }).success).toBe(false)
  })
})

describe('MCP adapters', () => {
  it('claude: add-json with the scope', () => {
    const r = addArgs('claude', stdio, 'user')
    if (!r.ok) throw new Error(r.error)
    expect(r.args.slice(0, 5)).toEqual(['mcp', 'add-json', '-s', 'user', 'files'])
    expect(JSON.parse(r.args[5]!)).toEqual({
      type: 'stdio',
      command: 'npx',
      args: ['-y', '@mcp/fs', '/work'],
      env: { API_KEY: 'sekrit-123' }
    })
    const p = addArgs('claude', http, 'project')
    if (!p.ok) throw new Error(p.error)
    expect(p.args.slice(0, 4)).toEqual(['mcp', 'add-json', '-s', 'project'])
    expect(JSON.parse(p.args[5]!).headers).toEqual({ Authorization: 'Bearer sekrit-456' })
  })

  it('codex: --env and -- for stdio, --url for http', () => {
    expect(addArgs('codex', stdio, 'user')).toEqual({
      ok: true,
      args: [
        'mcp',
        'add',
        'files',
        '--env',
        'API_KEY=sekrit-123',
        '--',
        'npx',
        '-y',
        '@mcp/fs',
        '/work'
      ]
    })
    expect(addArgs('codex', { ...http, headers: [] }, 'user')).toEqual({
      ok: true,
      args: ['mcp', 'add', 'sentry', '--url', 'https://mcp.example.com/mcp']
    })
    expect(addArgs('codex', http, 'user').ok).toBe(false)
  })

  it('agy: flags before the name', () => {
    expect(addArgs('agy', stdio, 'user')).toEqual({
      ok: true,
      args: [
        'mcp',
        'add',
        '--env',
        'API_KEY=sekrit-123',
        '--type',
        'stdio',
        'files',
        '--',
        'npx',
        '-y',
        '@mcp/fs',
        '/work'
      ]
    })
    expect(addArgs('agy', http, 'user')).toEqual({
      ok: true,
      args: [
        'mcp',
        'add',
        '--header',
        'Authorization: Bearer sekrit-456',
        '--type',
        'http',
        'sentry',
        'https://mcp.example.com/mcp'
      ]
    })
  })

  it('remove and switch only safe names', () => {
    expect(removeArgs('claude', 'files', 'user')).toEqual(['mcp', 'remove', 'files'])
    expect(removeArgs('claude', 'files', 'local')).toEqual([
      'mcp',
      'remove',
      'files',
      '-s',
      'local'
    ])
    expect(removeArgs('codex', 'a.b', 'user')).toEqual(['mcp', 'remove', 'a.b'])
    expect(removeArgs('claude', '--all', 'user')).toBeNull()
    expect(removeArgs('gemini', 'x', 'user')).toBeNull()
    expect(toggleArgs('agy', 'web', true)).toEqual(['mcp', 'enable', 'web'])
    expect(toggleArgs('codex', 'web', true)).toBeNull()
  })

  // Real output of claude 2.1.326 in a scratch config dir, plus a connector and a mod's server.
  const CLAUDE_LIST = [
    'Checking MCP server health…',
    '',
    'demo: /bin/true one --token abc123 - ✘ Failed to connect — CONNECTION_CLOSED: Connection closed',
    'web: https://u:p@example.invalid/mcp?key=sekrit (HTTP) - ✓ Connected',
    'proj: /bin/echo hi - ⏸ Pending approval (run `claude` to approve)',
    'loc: https://example.invalid/sse (SSE) - ! Needs authentication',
    'claude.ai Gmail: https://gmail.mcp.claude.com/mcp - ✓ Connected',
    'plugin:design:figma: https://mcp.figma.com/mcp (HTTP) - ! Needs authentication'
  ].join('\n')

  it('claude: reads mcp list, masks targets, marks what it can remove', () => {
    const list = parseClaudeList(CLAUDE_LIST)
    expect(list.map((s) => s.name)).toEqual([
      'demo',
      'web',
      'proj',
      'loc',
      'claude.ai Gmail',
      'plugin:design:figma'
    ])
    expect(list[0]).toMatchObject({
      transport: 'stdio',
      target: '/bin/true one --token •••',
      status: 'failed',
      detail: 'Failed to connect — CONNECTION_CLOSED: Connection closed',
      removable: true
    })
    expect(list[1]).toMatchObject({
      transport: 'http',
      target: 'https://•••@example.invalid/mcp?key=•••',
      status: 'connected'
    })
    expect(list[2]).toMatchObject({ scope: 'project', status: 'pending' })
    expect(list[3]).toMatchObject({ transport: 'sse', status: 'needs-auth' })
    expect(list[4]).toMatchObject({ scope: 'connector', removable: false })
    expect(list[5]).toMatchObject({ scope: 'plugin', removable: false })
    expect(parseClaudeList('No MCP servers configured.')).toEqual([])
  })

  it('claude: mcp get is read for its scope only', () => {
    expect(
      parseClaudeScope('x:\n  Scope: Local config (private)\n  Environment:\n    K=sekrit\n')
    ).toBe('local')
    expect(parseClaudeScope('x:\n  Scope: Project config (shared via .mcp.json)\n')).toBe('project')
    expect(parseClaudeScope('nothing')).toBeNull()
  })

  it('codex: keeps the names of env vars and headers, never their values', () => {
    const list = parseCodexList(`WARNING: x\n[
      {"name":"demo","enabled":true,"transport":{"type":"stdio","command":"/bin/true","args":["one","API_TOKEN=abc"],"env":{"API_KEY":"sekrit123"},"env_vars":["HOME_VAR"]},"auth_status":"unsupported"},
      {"name":"web","enabled":false,"transport":{"type":"streamable_http","url":"https://example.invalid/mcp","bearer_token_env_var":"MY_TOKEN","http_headers":{"X-Key":"sekrit456"}},"auth_status":"bearer_token"},
      {"name":"oauth","enabled":true,"transport":{"type":"streamable_http","url":"https://o.example/mcp"},"auth_status":"not_logged_in"}
    ]`)
    expect(list[0]).toMatchObject({
      target: '/bin/true one API_TOKEN=•••',
      envKeys: ['API_KEY', 'HOME_VAR'],
      enabled: true,
      status: null
    })
    expect(list[1]).toMatchObject({
      transport: 'http',
      headerKeys: ['X-Key', 'Authorization'],
      status: 'disabled',
      detail: 'bearer token from $MY_TOKEN'
    })
    expect(list[2]!.status).toBe('needs-auth')
    expect(JSON.stringify(list)).not.toContain('sekrit')
    expect(() => parseCodexList('nope')).toThrow()
  })

  it('agy: reads the table', () => {
    const list = parseAgyList(
      'NAME  TYPE   STATUS    COMMAND/URL\n' +
        'demo  stdio  enabled   /bin/true one two\n' +
        'h2    http   enabled   https://example.invalid/x?key=abc\n' +
        'web   http   disabled  https://example.invalid/mcp\n'
    )
    expect(list.map((s) => [s.name, s.target, s.enabled])).toEqual([
      ['demo', '/bin/true one two', true],
      ['h2', 'https://example.invalid/x?key=•••', true],
      ['web', 'https://example.invalid/mcp', false]
    ])
    expect(list.every((s) => s.toggleable)).toBe(true)
    expect(parseAgyList('No MCP servers configured.')).toEqual([])
  })

  it('masks the usual secret shapes and scrubs errors', () => {
    expect(maskArgs(['--api-key', 'abc', '--port', '3']).join(' ')).toBe('--api-key ••• --port 3')
    expect(maskArgs(['ghp_abcdefghijkl'])).toEqual(['•••'])
    expect(maskArgs(['PASSWORD=hunter2', 'MODE=fast'])).toEqual(['PASSWORD=•••', 'MODE=fast'])
    expect(maskUrl('https://h.example/p#frag')).toBe('https://h.example/p')
    expect(maskWords('see https://h.example/?t=1 now')).toBe('see https://h.example/?t=••• now')
    const out = scrub('Command failed: claude {"env":{"K":"a\\"b-secret"}} a"b-secret', [
      'a"b-secret'
    ])
    expect(out).not.toContain('b-secret')
  })
})

type Account = Config['accounts'][number]
const account = (id: string, cli: Account['cli']): Account => ({
  id,
  name: `${id}-name`,
  cli,
  configDir: `~/.wraithgrid/accounts/${id}`,
  color: '#000000',
  signedIn: true,
  imported: false,
  icon: '',
  folderId: null
})

/** Fake CLIs: answers by CLI and command line, records `cli account: line`. */
function fakeRunner(answer: (cli: string, line: string, cwd: string) => string) {
  const calls: string[] = []
  const run: McpRunner = async (cli, args, opts) => {
    const line = args.join(' ')
    calls.push(`${cli} ${opts.env.DIR}: ${line}`)
    if (line.includes('FAILME')) throw new Error(`Command failed: ${cli} ${line}`)
    return answer(cli, line, opts.cwd)
  }
  return { run, calls }
}

const answers = (cli: string, line: string, cwd: string): string => {
  if (line === 'mcp list' && cli === 'claude')
    return cwd === '/proj'
      ? 'files: npx - ✓ Connected\ndb: pg - ⏸ Pending approval\nmine: x - ✓ Connected\n'
      : 'files: npx - ✓ Connected\n'
  if (line === 'mcp list --json')
    return '[{"name":"files","enabled":true,"transport":{"type":"stdio","command":"npx","args":[],"env":{"K":"v"}}}]'
  if (line === 'mcp list')
    return 'NAME  TYPE  STATUS  COMMAND/URL\nweb  http  enabled  https://x.example/mcp\n'
  if (line === 'mcp get db') return 'db:\n  Scope: Project config (shared via .mcp.json)\n'
  if (line === 'mcp get mine')
    return 'mine:\n  Scope: Local config (private to you in this project)\n'
  return ''
}

describe('createMcp', () => {
  const setup = (accounts: Account[]) => {
    const fake = fakeRunner(answers)
    const logs: string[] = []
    const mcp = createMcp({
      accounts: () => accounts,
      run: fake.run,
      envFor: (a) => ({ DIR: a.id }),
      homeDir: '/home',
      log: (m) => logs.push(m),
      listTimeoutMs: () => 5000
    })
    return { mcp, calls: fake.calls, logs }
  }

  it('lists each account, agy once for all agy accounts', async () => {
    const { mcp, calls } = setup([
      account('c1', 'claude'),
      account('x1', 'codex'),
      account('g1', 'agy'),
      account('g2', 'agy'),
      account('gem', 'gemini')
    ])
    const out = await mcp.list()
    expect(out.map((r) => r.accountId)).toEqual(['c1', 'x1', 'g1', 'g2'])
    expect(out[2]).toEqual({ ...out[3], accountId: 'g1' })
    expect(calls.sort()).toEqual([
      'agy g1: mcp list',
      'claude c1: mcp list',
      'codex x1: mcp list --json'
    ])
  })

  it('adds per account in turn, never returning or logging a secret', async () => {
    const { mcp, calls, logs } = setup([
      account('c1', 'claude'),
      account('x1', 'codex'),
      account('g1', 'agy'),
      account('g2', 'agy')
    ])
    const server = { ...stdio, env: [{ key: 'TOKEN', value: 'FAILME-sekrit' }] }
    const res = await mcp.add(server, ['c1', 'x1', 'g1', 'g2'])
    if (!res.ok) throw new Error(res.error)
    expect(calls).toHaveLength(3)
    expect(res.failed).toHaveLength(3)
    expect(JSON.stringify(res)).not.toContain('sekrit')
    expect(logs.join('\n')).not.toContain('sekrit')
    const ok = await mcp.add(stdio, ['c1'])
    expect(ok).toEqual({ ok: true, failed: [] })
    expect(logs).toContain('added MCP server files for c1-name')
    expect((await mcp.add(stdio, ['nope'])).ok).toBe(false)
  })

  it('refuses a CLI that cannot take the server without running it', async () => {
    const { mcp, calls } = setup([account('c1', 'claude'), account('x1', 'codex')])
    const res = await mcp.add({ ...http, transport: 'sse', headers: [] }, ['c1', 'x1'])
    expect(res).toEqual({
      ok: true,
      failed: [{ account: 'x1-name', error: 'codex has no SSE servers' }]
    })
    expect(calls).toHaveLength(1)
  })

  it('removes and switches only listed rows', async () => {
    const { mcp, calls } = setup([account('c1', 'claude'), account('g1', 'agy')])
    expect((await mcp.remove('c1', 'files')).ok).toBe(false)
    await mcp.list()
    expect(await mcp.remove('c1', 'files')).toEqual({ ok: true })
    expect((await mcp.remove('c1', 'other')).ok).toBe(false)
    expect((await mcp.setEnabled('c1', 'files', false)).ok).toBe(false)
    expect(await mcp.setEnabled('g1', 'web', false)).toEqual({ ok: true })
    expect(calls).toContain('claude c1: mcp remove files')
    expect(calls).toContain('agy g1: mcp disable web')
  })

  it('lists what only the project folder has, with its scope', async () => {
    const accounts = [account('x1', 'codex'), account('c1', 'claude'), account('c2', 'claude')]
    expect(projectAccount(accounts, 'c2')?.id).toBe('c2')
    expect(projectAccount(accounts, 'x1')?.id).toBe('c1')
    const { mcp, calls } = setup(accounts)
    const rows = await mcp.project('c1', '/proj')
    expect(rows.map((r) => [r.name, r.scope])).toEqual([
      ['db', 'project'],
      ['mine', 'local']
    ])
    expect(await mcp.removeProject('/proj', 'mine')).toEqual({ ok: true })
    expect(calls).toContain('claude c1: mcp remove mine -s local')
    expect((await mcp.removeProject('/proj', 'files')).ok).toBe(false)
    expect(await mcp.addProject(http, 'c1', '/proj')).toEqual({ ok: true })
    expect(calls.some((c) => c.startsWith('claude c1: mcp add-json -s project sentry'))).toBe(true)
    await expect(mcp.project('x1', '/proj')).rejects.toThrow()
  })
})

describe('renderer lib/mcp', () => {
  it('merges accounts into one row per server', () => {
    const s = parseClaudeList('files: npx - ✓ Connected\n')[0]!
    const rows = mergeServers([
      { accountId: 'a', ok: true, servers: [s] },
      { accountId: 'b', ok: true, servers: [s, { ...s, name: 'alpha' }] },
      { accountId: 'c', ok: false, error: 'x' }
    ])
    expect(rows.map((r) => [r.server.name, r.on.map((o) => o.accountId)])).toEqual([
      ['alpha', ['b']],
      ['files', ['a', 'b']]
    ])
    expect(statusText(s)).toEqual({ text: 'connected', tone: ' ok' })
    const keyed = mergeServers([
      { accountId: 'a', ok: true, servers: [s] },
      { accountId: 'b', ok: true, servers: [{ ...s, envKeys: ['TOKEN'] }] }
    ])
    expect(keyed[0]!.server.envKeys).toEqual(['TOKEN'])
  })

  it('turns the form into what main takes', () => {
    const f = {
      ...emptyMcpForm(),
      name: ' gh ',
      command: ' npx ',
      args: '-y\n\n@mcp/gh repo\n',
      env: [
        { key: 'TOKEN', value: 'x' },
        { key: '', value: '' }
      ],
      url: 'ignored'
    }
    expect(formToServer(f)).toEqual({
      name: 'gh',
      transport: 'stdio',
      command: 'npx',
      args: ['-y', '@mcp/gh repo'],
      url: '',
      env: [{ key: 'TOKEN', value: 'x' }],
      headers: []
    })
  })
})

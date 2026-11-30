// MCP servers (#172). Each CLI keeps its servers in its own place and format inside the
// account's config dir, which Wraithgrid never reads, so listing, adding, removing and
// switching go through that CLI's own `mcp` command, run with the account's env. What a CLI
// prints becomes rows without secrets (env and header values dropped, URLs and arguments
// masked where they look like they hold a token); a command that carried secrets never has
// them in its error or in the log. The Rust app does the same: app-rs/crates/mods/src/mcp*.rs.
//
// Checked against the installed CLIs (`--help`, and runs in scratch config dirs):
// - claude 2.1.326: `mcp list` (text, health-checked), `mcp get <name>` (scope),
//   `mcp add-json -s <user|project> <name> <json>`, `mcp remove <name> [-s scope]`; no enable/disable.
// - codex 0.164.0: `mcp list --json`, `mcp add <name> [--env K=V]… -- <cmd> [args…]` or
//   `--url <url>` (streamable HTTP only, no headers), `mcp remove <name>`; global only.
// - agy 1.5.9: `mcp list` (table), `mcp add [--env K=V]… [--header 'K: V']… --type <stdio|http>
//   <name> <cmd|url> [-- args…]`, `mcp remove|enable|disable <name>`; one config per machine.
import type { Config } from '@shared/types'
import {
  MCP_LISTED_NAME,
  isMcpCli,
  mcpSupport,
  type McpServer,
  type McpServerInput
} from '@shared/mcp'

/** Runs an agent CLI with these arguments and resolves its stdout. */
export type McpRunner = (
  cli: string,
  args: string[],
  opts: { env: Record<string, string>; cwd: string; timeoutMs?: number }
) => Promise<string>

/** `claude mcp list` health-checks every server. */
export const CHANGE_TIMEOUT_MS = 30_000
export const MASK = '•••'
const DETAIL_MAX = 240
const TARGET_MAX = 600
const PARALLEL = 4
const NO_LONGER_LISTED = 'That server is no longer listed. Refresh the list.'

const SECRET_WORD =
  /token|secret|passw|pwd|api[-_]?key|apikey|auth|bearer|credential|private[-_]?key|access[-_]?key|session|cookie/i
const SECRET_SHAPE =
  /^(?:ghp_|gho_|ghu_|ghs_|ghr_|github_pat_|sk-|sk_|xox[abprs]-|AKIA|glpat-|hf_|npm_|pat_|Bearer\s)\S{6,}/
const URL_IN_TEXT = /https?:\/\/[^\s'"<>]+/g
const CLAUDE_LINE = /^(.+?): (.*) - ([✓✔✘✗×⏸!○◯△⚠-] .*)$/u
const CLAUDE_KIND = /^(.*) \((HTTP|SSE|WS|WebSocket|stdio)\)$/i
const AGY_ROW = /^(\S+)\s+(\S+)\s+(\S+)\s+(.*)$/

// ---- Commands -----------------------------------------------------------------------------

export function listArgs(cli: string): string[] {
  return cli === 'codex' ? ['mcp', 'list', '--json'] : ['mcp', 'list']
}

/** The command that adds `server` (already checked) for `cli`, or why it can't. */
export function addArgs(
  cli: string,
  server: McpServerInput,
  scope: 'user' | 'project'
): { ok: true; args: string[] } | { ok: false; error: string } {
  const why = mcpSupport(cli, server, scope)
  if (why) return { ok: false, error: why }
  const stdio = server.transport === 'stdio'
  const obj = (pairs: McpServerInput['env']) =>
    Object.fromEntries(pairs.map((p) => [p.key, p.value]))
  if (cli === 'claude') {
    const spec = stdio
      ? { type: 'stdio', command: server.command, args: server.args, env: obj(server.env) }
      : { type: server.transport, url: server.url, headers: obj(server.headers) }
    return { ok: true, args: ['mcp', 'add-json', '-s', scope, server.name, JSON.stringify(spec)] }
  }
  if (cli === 'codex') {
    const args = ['mcp', 'add', server.name]
    if (!stdio) return { ok: true, args: [...args, '--url', server.url] }
    for (const e of server.env) args.push('--env', `${e.key}=${e.value}`)
    return { ok: true, args: [...args, '--', server.command, ...server.args] }
  }
  const args = ['mcp', 'add']
  for (const e of server.env) args.push('--env', `${e.key}=${e.value}`)
  for (const h of server.headers) args.push('--header', `${h.key}: ${h.value}`)
  args.push('--type', stdio ? 'stdio' : 'http', server.name)
  return {
    ok: true,
    args: stdio ? [...args, '--', server.command, ...server.args] : [...args, server.url]
  }
}

/** The command that removes a listed server, or null when its name can't be passed safely. */
export function removeArgs(cli: string, name: string, scope: string): string[] | null {
  if (!MCP_LISTED_NAME.test(name) || !isMcpCli(cli)) return null
  const args = ['mcp', 'remove', name]
  if (cli === 'claude' && (scope === 'project' || scope === 'local')) args.push('-s', scope)
  return args
}

/** The command that switches a server on or off; only agy has one. */
export function toggleArgs(cli: string, name: string, enabled: boolean): string[] | null {
  return cli === 'agy' && MCP_LISTED_NAME.test(name)
    ? ['mcp', enabled ? 'enable' : 'disable', name]
    : null
}

// ---- Masking ------------------------------------------------------------------------------

/** A URL with any user info and every query value masked; the fragment dropped. */
export function maskUrl(raw: string): string {
  let u: URL
  try {
    u = new URL(raw)
  } catch {
    return maskWords(raw)
  }
  if (!u.hostname) return MASK
  const auth = u.username || u.password ? `${MASK}@` : ''
  const query = u.search
    ? '?' +
      u.search
        .slice(1)
        .split('&')
        .map((kv) => {
          const at = kv.indexOf('=')
          return at >= 0 && at < kv.length - 1 ? `${kv.slice(0, at)}=${MASK}` : kv
        })
        .join('&')
    : ''
  return `${u.protocol}//${auth}${u.host}${u.pathname}${query}`
}

/** Arguments with anything that looks like a secret masked. */
export function maskArgs(args: string[]): string[] {
  let afterSecretFlag = false
  return args.map((a) => {
    const flagged = afterSecretFlag
    afterSecretFlag = false
    if (a.startsWith('http://') || a.startsWith('https://')) return maskUrl(a)
    if (SECRET_SHAPE.test(a)) return MASK
    const eq = a.indexOf('=')
    if (eq >= 0 && eq < a.length - 1) {
      const k = a.slice(0, eq)
      return SECRET_WORD.test(k) || SECRET_SHAPE.test(a.slice(eq + 1)) ? `${k}=${MASK}` : a
    }
    if (flagged && !a.startsWith('-')) return MASK
    afterSecretFlag = a.startsWith('-') && SECRET_WORD.test(a)
    return a
  })
}

/** Free text (a CLI's remark) with URLs and token-shaped words masked. */
export function maskWords(text: string): string {
  return maskArgs(text.replace(URL_IN_TEXT, (u) => maskUrl(u)).split(' ')).join(' ')
}

function maskLine(line: string, transport: string): string {
  const t = line.trim()
  return (transport === 'stdio' ? maskArgs(t.split(' ')).join(' ') : maskUrl(t)).slice(
    0,
    TARGET_MAX
  )
}

/** An error from a command that carried `secrets`, with each one replaced (raw and as JSON). */
export function scrub(message: string, secrets: string[]): string {
  let out = message
  for (const s of secrets) {
    for (const form of [s, JSON.stringify(s).slice(1, -1)])
      if (form) out = out.split(form).join(MASK)
  }
  return out.slice(0, 400)
}

/** Every value of a server that must never reach the screen or a log. */
export function secretsOf(server: McpServerInput): string[] {
  return [...server.env, ...server.headers].map((p) => p.value).filter((v) => [...v].length >= 3)
}

// ---- Lists --------------------------------------------------------------------------------

function statusOf(text: string): McpServer['status'] {
  const t = text.toLowerCase()
  if (t.includes('needs auth')) return 'needs-auth'
  if (t.includes('pending approval')) return 'pending'
  if (t.includes('disabled')) return 'disabled'
  if (t.includes('failed to connect') || t.includes('not configured') || /^[✘✗×]/u.test(t))
    return 'failed'
  if (t.includes('connected')) return 'connected'
  return null
}

function detailOf(status: string): string | null {
  const text = status.replace(/^[^\p{L}\p{N}]+/u, '').trim()
  return text ? maskWords(text).slice(0, DETAIL_MAX) : null
}

/** Reads `claude mcp list`. Lines that are not a server are skipped. */
export function parseClaudeList(stdout: string): McpServer[] {
  return stdout.split('\n').flatMap((line): McpServer[] => {
    const c = CLAUDE_LINE.exec(line.trimEnd())
    if (!c) return []
    const name = c[1]!.trim()
    if (!name || name.length > 128) return []
    const status = c[3]!
    const kind = CLAUDE_KIND.exec(c[2]!)
    const raw = kind ? kind[1]! : c[2]!
    const k = kind ? kind[2]!.toLowerCase() : 'stdio'
    const transport = (k === 'websocket' ? 'ws' : k) as McpServer['transport']
    const st = statusOf(status)
    const scope = name.startsWith('claude.ai ')
      ? 'connector'
      : name.startsWith('plugin:')
        ? 'plugin'
        : st === 'pending'
          ? 'project'
          : 'user'
    return [
      {
        name,
        transport,
        target: maskLine(raw, transport),
        scope,
        enabled: null,
        status: st,
        detail: detailOf(status),
        envKeys: [],
        headerKeys: [],
        removable: (scope === 'user' || scope === 'project') && MCP_LISTED_NAME.test(name),
        toggleable: false
      }
    ]
  })
}

/** The scope `claude mcp get` names ("Scope: Local config …"); nothing else is read from it. */
export function parseClaudeScope(stdout: string): string | null {
  const line = stdout
    .split('\n')
    .map((l) => l.trim())
    .find((l) => l.startsWith('Scope:'))
  if (!line) return null
  const s = line.slice('Scope:'.length).trim().toLowerCase()
  return (
    ['local', 'project', 'user', 'dynamic', 'enterprise', 'managed'].find((x) => s.startsWith(x)) ??
    null
  )
}

const keysOf = (v: unknown): string[] =>
  (Array.isArray(v)
    ? v.filter((x): x is string => typeof x === 'string')
    : v && typeof v === 'object'
      ? Object.keys(v)
      : []
  )
    .filter((k) => k.length <= 128)
    .slice(0, 32)

const str = (v: unknown): string | null => (typeof v === 'string' ? v : null)

/** Reads `codex mcp list --json`. Env and header values are never kept. */
export function parseCodexList(stdout: string): McpServer[] {
  const start = stdout.indexOf('[')
  if (start < 0) throw new Error('codex printed no server list')
  const raw: unknown = JSON.parse(stdout.slice(start))
  if (!Array.isArray(raw)) throw new Error('codex printed no server list')
  return raw.flatMap((o: Record<string, unknown>): McpServer[] => {
    const name = str(o?.name)
    const t = o?.transport as Record<string, unknown> | undefined
    if (!name || name.length > 128 || !t || typeof t !== 'object') return []
    const enabled = typeof o.enabled === 'boolean' ? o.enabled : true
    let transport: McpServer['transport']
    let target: string
    let envKeys: string[] = []
    let headerKeys: string[] = []
    if (t.type === 'stdio') {
      const command = str(t.command)
      if (command === null) return []
      const args = Array.isArray(t.args)
        ? t.args.filter((a): a is string => typeof a === 'string')
        : []
      transport = 'stdio'
      target = maskArgs([command, ...args])
        .join(' ')
        .slice(0, TARGET_MAX)
      envKeys = [...keysOf(t.env), ...keysOf(t.env_vars)]
    } else {
      const url = str(t.url)
      if (url === null) return []
      transport = 'http'
      target = maskUrl(url).slice(0, TARGET_MAX)
      headerKeys = [...keysOf(t.http_headers), ...keysOf(t.env_http_headers)]
    }
    const bearer = str(t.bearer_token_env_var)
    if (bearer) headerKeys.push('Authorization')
    const reason = str(o.disabled_reason)
    return [
      {
        name,
        transport,
        target,
        scope: 'user',
        enabled,
        status: !enabled ? 'disabled' : o.auth_status === 'not_logged_in' ? 'needs-auth' : null,
        detail: reason
          ? maskWords(reason).slice(0, DETAIL_MAX)
          : bearer
            ? `bearer token from $${bearer}`.slice(0, DETAIL_MAX)
            : null,
        envKeys,
        headerKeys,
        removable: MCP_LISTED_NAME.test(name),
        toggleable: false
      }
    ]
  })
}

/** Reads `agy mcp list` (a NAME TYPE STATUS COMMAND/URL table). */
export function parseAgyList(stdout: string): McpServer[] {
  const lines = stdout.split('\n')
  const head = lines.findIndex((l) => l.trimStart().startsWith('NAME'))
  if (head < 0) return []
  return lines.slice(head + 1).flatMap((line): McpServer[] => {
    const c = AGY_ROW.exec(line.trim())
    if (!c || c[1]!.length > 128) return []
    const name = c[1]!
    const type = c[2]!.toLowerCase()
    const transport = type === 'http' ? 'http' : type === 'sse' ? 'sse' : 'stdio'
    const on = c[3]!.toLowerCase() !== 'disabled'
    const safe = MCP_LISTED_NAME.test(name)
    return [
      {
        name,
        transport,
        target: maskLine(c[4]!, transport),
        scope: 'user',
        enabled: on,
        status: on ? null : 'disabled',
        detail: null,
        envKeys: [],
        headerKeys: [],
        removable: safe,
        toggleable: safe
      }
    ]
  })
}

export function parseList(cli: string, stdout: string): McpServer[] {
  if (cli === 'claude') return parseClaudeList(stdout)
  if (cli === 'codex') return parseCodexList(stdout)
  if (cli === 'agy') return parseAgyList(stdout)
  throw new Error(`${cli} servers are not managed here yet`)
}

// ---- The screen's actions -------------------------------------------------------------------

type Account = Config['accounts'][number]

export type AccountServers =
  | { accountId: string; ok: true; servers: McpServer[] }
  | { accountId: string; ok: false; error: string }

export interface McpDeps {
  accounts: () => Account[]
  run: McpRunner
  envFor: (account: Account) => Record<string, string>
  homeDir: string
  log: (msg: string) => void
  /** How long a list may take: claude health-checks every server for it (`mcpTimeout`). */
  listTimeoutMs: () => number
}

/** The claude account a project's servers go through: the project's own, else the first. */
export function projectAccount(accounts: Account[], preferred: string | null): Account | null {
  const claude = accounts.filter((a) => a.cli === 'claude')
  return claude.find((a) => a.id === preferred) ?? claude[0] ?? null
}

async function batched<T, R>(items: T[], f: (x: T) => Promise<R>): Promise<R[]> {
  const out: R[] = []
  for (let i = 0; i < items.length; i += PARALLEL)
    out.push(...(await Promise.all(items.slice(i, i + PARALLEL).map(f))))
  return out
}

const message = (err: unknown): string => (err instanceof Error ? err.message : String(err))

/** The MCP screen's state and actions; it remembers what it listed, as the mods handlers do. */
export function createMcp(deps: McpDeps) {
  const listed = new Map<string, McpServer[]>()
  const projects = new Map<string, { accountId: string; servers: McpServer[] }>()
  const mcpAccounts = (): Account[] => deps.accounts().filter((a) => isMcpCli(a.cli))
  const accountOf = (id: string): Account | undefined => mcpAccounts().find((a) => a.id === id)

  const runList = async (acc: Account, cwd: string): Promise<McpServer[]> =>
    parseList(
      acc.cli,
      await deps.run(acc.cli, listArgs(acc.cli), {
        env: deps.envFor(acc),
        cwd,
        timeoutMs: deps.listTimeoutMs()
      })
    )

  const change = async (acc: Account, args: string[], cwd: string, secrets: string[]) => {
    try {
      await deps.run(acc.cli, args, { env: deps.envFor(acc), cwd, timeoutMs: CHANGE_TIMEOUT_MS })
      return null
    } catch (err) {
      return scrub(message(err), secrets)
    }
  }

  return {
    /** Each account's servers; agy has one config per machine, so it is asked once. */
    async list(): Promise<AccountServers[]> {
      const accounts = mcpAccounts()
      const firstAgy = accounts.find((a) => a.cli === 'agy')
      const asked = accounts.filter((a) => a.cli !== 'agy' || a === firstAgy)
      const read = await batched(asked, async (acc) => {
        try {
          return { ok: true as const, servers: await runList(acc, deps.homeDir) }
        } catch (err) {
          return { ok: false as const, error: message(err) }
        }
      })
      listed.clear()
      return accounts.map((acc) => {
        const r = read[asked.indexOf(acc.cli === 'agy' ? firstAgy! : acc)]!
        if (r.ok) listed.set(acc.id, r.servers)
        return { accountId: acc.id, ...r }
      })
    },

    /** Adds a server at user scope for each account, one at a time; `failed` names refusals. */
    async add(
      server: McpServerInput,
      accountIds: string[]
    ): Promise<
      { ok: true; failed: { account: string; error: string }[] } | { ok: false; error: string }
    > {
      const targets: Account[] = []
      for (const id of accountIds) {
        const acc = accountOf(id)
        if (!acc) return { ok: false, error: 'That account is no longer here.' }
        const shared = acc.cli === 'agy' && targets.some((t) => t.cli === 'agy')
        if (!shared && !targets.includes(acc)) targets.push(acc)
      }
      if (!targets.length) return { ok: false, error: 'Pick at least one account.' }
      const secrets = secretsOf(server)
      const failed: { account: string; error: string }[] = []
      for (const acc of targets) {
        const args = addArgs(acc.cli, server, 'user')
        const error = args.ok ? await change(acc, args.args, deps.homeDir, secrets) : args.error
        if (error) failed.push({ account: acc.name, error })
        else deps.log(`added MCP server ${server.name} for ${acc.name}`)
      }
      return { ok: true, failed }
    },

    async remove(
      accountId: string,
      name: string
    ): Promise<{ ok: true } | { ok: false; error: string }> {
      const acc = accountOf(accountId)
      const row = listed.get(accountId)?.find((s) => s.name === name && s.removable)
      if (!acc || !row) return { ok: false, error: NO_LONGER_LISTED }
      const args = removeArgs(acc.cli, row.name, row.scope)
      if (!args) return { ok: false, error: 'That server cannot be removed from here.' }
      const error = await change(acc, args, deps.homeDir, [])
      if (error) return { ok: false, error }
      deps.log(`removed MCP server ${name} from ${acc.name}`)
      return { ok: true }
    },

    async setEnabled(
      accountId: string,
      name: string,
      enabled: boolean
    ): Promise<{ ok: true } | { ok: false; error: string }> {
      const acc = accountOf(accountId)
      const row = listed.get(accountId)?.find((s) => s.name === name && s.toggleable)
      if (!acc || !row) return { ok: false, error: NO_LONGER_LISTED }
      const args = toggleArgs(acc.cli, row.name, enabled)
      if (!args) return { ok: false, error: 'That server cannot be switched from here.' }
      const error = await change(acc, args, deps.homeDir, [])
      if (error) return { ok: false, error }
      deps.log(`${enabled ? 'enabled' : 'disabled'} MCP server ${name} for ${acc.name}`)
      return { ok: true }
    },

    /** What claude lists in the folder minus what it lists at home, each with its scope. */
    async project(accountId: string, dir: string): Promise<McpServer[]> {
      const acc = accountOf(accountId)
      if (!acc || acc.cli !== 'claude') throw new Error('No claude account yet.')
      const [here, home] = await Promise.all([runList(acc, dir), runList(acc, deps.homeDir)])
      const only = here.filter(
        (s) => (s.scope === 'user' || s.scope === 'project') && !home.some((h) => h.name === s.name)
      )
      const scoped = await batched(only, async (row): Promise<McpServer> => {
        // Only the Scope line is read; the rest (env values too) is dropped here.
        const out = MCP_LISTED_NAME.test(row.name)
          ? await deps
              .run('claude', ['mcp', 'get', row.name], {
                env: deps.envFor(acc),
                cwd: dir,
                timeoutMs: deps.listTimeoutMs()
              })
              .catch(() => '')
          : ''
        const scope = parseClaudeScope(out) ?? 'project'
        return {
          ...row,
          scope,
          removable: row.removable && (scope === 'project' || scope === 'local')
        }
      })
      projects.set(dir, { accountId: acc.id, servers: scoped })
      return scoped
    },

    async addProject(
      server: McpServerInput,
      accountId: string,
      dir: string
    ): Promise<{ ok: true } | { ok: false; error: string }> {
      const acc = accountOf(accountId)
      if (!acc || acc.cli !== 'claude') return { ok: false, error: 'No claude account yet.' }
      const args = addArgs('claude', server, 'project')
      if (!args.ok) return args
      const error = await change(acc, args.args, dir, secretsOf(server))
      if (error) return { ok: false, error }
      deps.log(`added project MCP server ${server.name} with ${acc.name}`)
      return { ok: true }
    },

    async removeProject(
      dir: string,
      name: string
    ): Promise<{ ok: true } | { ok: false; error: string }> {
      const known = projects.get(dir)
      const row = known?.servers.find((s) => s.name === name && s.removable)
      const acc = known && accountOf(known.accountId)
      if (!row || !acc) return { ok: false, error: NO_LONGER_LISTED }
      const args = removeArgs('claude', row.name, row.scope)
      if (!args) return { ok: false, error: 'That server cannot be removed from here.' }
      const error = await change(acc, args, dir, [])
      if (error) return { ok: false, error }
      deps.log(`removed project MCP server ${name}`)
      return { ok: true }
    }
  }
}

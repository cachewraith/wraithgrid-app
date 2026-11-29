// MCP servers (#172): what the Add dialog may send and which CLI takes what. Shared so the
// dialog says why an account can't take a server before main (or the Rust app,
// app-rs/crates/mods/src/mcp.rs) refuses it with the same words.

/** The CLIs whose servers Wraithgrid manages: the ones with an `mcp` command checked so far. */
export const MCP_CLIS = ['claude', 'codex', 'agy'] as const
export type McpCli = (typeof MCP_CLIS)[number]
export const isMcpCli = (cli: string): cli is McpCli =>
  (MCP_CLIS as readonly string[]).includes(cli)

export const MCP_TRANSPORTS = ['stdio', 'http', 'sse'] as const
export type McpTransport = (typeof MCP_TRANSPORTS)[number]

/** A new server's name: what claude accepts (letters, digits, `-`, `_`), never an option. */
export const MCP_NEW_NAME = /^[A-Za-z0-9_][A-Za-z0-9_-]{0,63}$/
/** A listed server's name that may be passed back to its CLI (codex also allows dots). */
export const MCP_LISTED_NAME = /^[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}$/
const ENV_KEY = /^[A-Za-z_][A-Za-z0-9_]{0,127}$/
const HEADER_KEY = /^[A-Za-z0-9!#$%&'*+.^_`|~-]{1,128}$/
export const MCP_ARGS_MAX = 64
export const MCP_PAIRS_MAX = 32

export interface McpPair {
  key: string
  value: string
}

/** What the Add dialog sends. Values of `env` and `headers` are secrets. */
export interface McpServerInput {
  name: string
  transport: McpTransport
  command: string
  args: string[]
  url: string
  env: McpPair[]
  headers: McpPair[]
}

/** One server as a CLI reports it, without its secrets. */
export interface McpServer {
  name: string
  transport: 'stdio' | 'http' | 'sse' | 'ws'
  /** The command and its arguments, or the URL; masked where it looks like it holds a token. */
  target: string
  /** user, project, local, connector (claude.ai) or plugin (from a mod). */
  scope: string
  /** Where the CLI says (codex, agy); null for claude. */
  enabled: boolean | null
  status: 'connected' | 'failed' | 'needs-auth' | 'pending' | 'disabled' | null
  /** The CLI's own words about it (masked, one line). */
  detail: string | null
  /** Names only, never values. */
  envKeys: string[]
  headerKeys: string[]
  removable: boolean
  toggleable: boolean
}

const plain = (s: string, max: number): boolean => s.length <= max && !/[\0\r\n]/.test(s)

function webUrl(raw: string): boolean {
  if (raw.length > 2048) return false
  try {
    const u = new URL(raw)
    return (u.protocol === 'http:' || u.protocol === 'https:') && u.hostname !== ''
  } catch {
    return false
  }
}

function checkPairs(list: McpPair[], keyOk: RegExp, what: string): string | null {
  if (list.length > MCP_PAIRS_MAX) return `Too many ${what}s`
  const seen = new Set<string>()
  for (const { key, value } of list) {
    if (!keyOk.test(key) || !plain(value, 8192)) return `Invalid ${what}: ${key.slice(0, 60)}`
    if (seen.has(key)) return `${key} is set twice`
    seen.add(key)
  }
  return null
}

/** The server with its fields trimmed, or what is wrong with it. */
export function checkMcpServer(
  input: McpServerInput
): { ok: true; server: McpServerInput } | { ok: false; error: string } {
  const fail = (error: string) => ({ ok: false as const, error })
  const server: McpServerInput = {
    ...input,
    name: input.name.trim(),
    command: input.command.trim(),
    url: input.url.trim()
  }
  if (!MCP_NEW_NAME.test(server.name)) return fail('Name: letters, digits, - and _ only (up to 64)')
  const pairs =
    checkPairs(server.env, ENV_KEY, 'environment variable') ??
    checkPairs(server.headers, HEADER_KEY, 'header')
  if (pairs) return fail(pairs)
  if (server.transport === 'stdio') {
    if (!server.command || server.command.startsWith('-') || !plain(server.command, 1024))
      return fail('Command: a program to run')
    if (server.args.length > MCP_ARGS_MAX) return fail('Too many arguments')
    if (server.args.some((a) => !plain(a, 4096))) return fail('Invalid argument')
    if (server.headers.length) return fail('Headers are for http and sse servers')
    return { ok: true, server: { ...server, url: '' } }
  }
  if (!MCP_TRANSPORTS.includes(server.transport)) return fail('Transport: stdio, http or sse')
  if (!webUrl(server.url)) return fail('URL: an http or https address')
  if (server.env.length) return fail('Environment variables are for stdio servers')
  return { ok: true, server: { ...server, command: '', args: [] } }
}

/** Why `cli` can't take this server at `scope`, or null when it can. */
export function mcpSupport(
  cli: string,
  server: Pick<McpServerInput, 'transport' | 'headers'>,
  scope: 'user' | 'project'
): string | null {
  if (cli === 'claude') return null
  if (cli !== 'codex' && cli !== 'agy') return `${cli} servers are not managed here yet`
  if (scope === 'project') return `${cli} has no project-scoped servers`
  if (server.transport === 'sse') return `${cli} has no SSE servers`
  if (cli === 'codex' && server.headers.length)
    return 'codex mcp add takes no headers (use a bearer token variable in codex)'
  return null
}

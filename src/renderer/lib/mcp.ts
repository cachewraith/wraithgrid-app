// The MCP screen's pure parts (#172): every account's list merged into one row per server,
// how a status reads, and the Add dialog's form turned into what main takes.
import type { AccountMcp } from '@shared/ipc-contract'
import type { McpServer, McpServerInput, McpTransport } from '@shared/mcp'

/** One server and every account that has it (same name, transport and target). */
export interface McpRow {
  key: string
  server: McpServer
  /** The accounts with this server, each with what its own CLI said about it. */
  on: { accountId: string; server: McpServer }[]
}

export function mergeServers(results: AccountMcp[]): McpRow[] {
  const rows = new Map<string, McpRow>()
  for (const r of results) {
    if (!r.ok) continue
    for (const s of r.servers) {
      const key = `${s.name}\n${s.transport}\n${s.target}`
      const row = rows.get(key) ?? { key, server: s, on: [] }
      row.on.push({ accountId: r.accountId, server: s })
      // claude's list names no env vars or headers; another CLI's may.
      const union = (a: string[], b: string[]) => [...new Set([...a, ...b])]
      row.server = {
        ...row.server,
        envKeys: union(row.server.envKeys, s.envKeys),
        headerKeys: union(row.server.headerKeys, s.headerKeys)
      }
      rows.set(key, row)
    }
  }
  return [...rows.values()].sort((a, b) => a.server.name.localeCompare(b.server.name))
}

/** A status as the screen says it, with its tone class. */
export function statusText(s: McpServer): { text: string; tone: '' | ' ok' | ' warn' | ' err' } {
  switch (s.status) {
    case 'connected':
      return { text: 'connected', tone: ' ok' }
    case 'failed':
      return { text: 'failed', tone: ' err' }
    case 'needs-auth':
      return { text: 'needs sign-in', tone: ' warn' }
    case 'pending':
      return { text: 'waiting for approval', tone: ' warn' }
    case 'disabled':
      return { text: 'off', tone: '' }
    default:
      return { text: s.enabled === false ? 'off' : s.enabled ? 'on' : 'added', tone: '' }
  }
}

/** The Add dialog's fields as typed. */
export interface McpForm {
  name: string
  transport: McpTransport
  command: string
  /** One argument per line, kept as typed (spaces inside an argument stay). */
  args: string
  url: string
  env: { key: string; value: string }[]
  headers: { key: string; value: string }[]
}

export const emptyMcpForm = (): McpForm => ({
  name: '',
  transport: 'stdio',
  command: '',
  args: '',
  url: '',
  env: [],
  headers: []
})

/** What main takes: blank pair rows dropped, only the transport's own fields kept. */
export function formToServer(f: McpForm): McpServerInput {
  const pairs = (list: McpForm['env']) =>
    list.map((p) => ({ key: p.key.trim(), value: p.value })).filter((p) => p.key || p.value)
  const stdio = f.transport === 'stdio'
  return {
    name: f.name.trim(),
    transport: f.transport,
    command: stdio ? f.command.trim() : '',
    args: stdio ? f.args.split('\n').filter((a) => a.trim() !== '') : [],
    url: stdio ? '' : f.url.trim(),
    env: stdio ? pairs(f.env) : [],
    headers: stdio ? [] : pairs(f.headers)
  }
}

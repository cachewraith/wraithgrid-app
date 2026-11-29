#!/usr/bin/env node
// `claude mcp …` and `codex mcp …` for E2E tests, with the shapes of claude 2.1.326 and
// codex 0.164.0 (src/main/mcp.ts). Servers live in fake-mcp.json in the account's config dir
// (CLAUDE_CONFIG_DIR / CODEX_HOME), claude's project scope in .mcp.json of the cwd. Like the real
// ones, codex's `list --json` prints env values, so the e2e can check they never reach the screen.
// fake-claude.sh runs this file as `fake-mcp.mjs claude <args>`; fake-codex.mjs imports `mcpMain`.
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import { fileURLToPath } from 'node:url'

function load(file) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'))
  } catch {
    return {}
  }
}
function save(file, data) {
  fs.mkdirSync(path.dirname(file), { recursive: true })
  fs.writeFileSync(file, JSON.stringify(data, null, 2))
}
const fail = (msg) => {
  process.stderr.write(`${msg}\n`)
  process.exit(1)
}
const target = (s) =>
  s.type === 'stdio'
    ? [s.command, ...(s.args ?? [])].join(' ')
    : `${s.url} (${s.type.toUpperCase()})`

/** Runs `<cli> mcp <args>` against `home` (the account's config dir); exits when done. */
export function mcpMain(cli, args, home) {
  const file = path.join(home, 'fake-mcp.json')
  fs.mkdirSync(home, { recursive: true })
  fs.appendFileSync(path.join(home, 'mcp-calls.log'), `${args[0]} ${args[1] ?? ''}\n`)
  const user = load(file)
  if (cli === 'claude') {
    const projFile = path.join(process.cwd(), '.mcp.json')
    const project = load(projFile).mcpServers ?? {}
    const [verb] = args
    if (verb === 'list') {
      let out = 'Checking MCP server health…\n\n'
      for (const [name, s] of Object.entries(user)) out += `${name}: ${target(s)} - ✓ Connected\n`
      for (const [name, s] of Object.entries(project))
        out += `${name}: ${target(s)} - ⏸ Pending approval (run \`claude\` to approve)\n`
      if (out.endsWith('\n\n'))
        out = 'No MCP servers configured. Use `claude mcp add` to add a server.\n'
      process.stdout.write(out)
      process.exit(0)
    }
    if (verb === 'add-json') {
      const scope = args[args.indexOf('-s') + 1]
      const [name, json] = args.slice(args.indexOf('-s') + 2)
      const spec = JSON.parse(json)
      if (scope === 'project') {
        save(projFile, { mcpServers: { ...project, [name]: spec } })
      } else {
        save(file, { ...user, [name]: spec })
      }
      process.stdout.write(`Added ${spec.type} MCP server ${name} to ${scope} config\n`)
      process.exit(0)
    }
    if (verb === 'get') {
      const name = args[1]
      if (project[name])
        process.stdout.write(`${name}:\n  Scope: Project config (shared via .mcp.json)\n`)
      else if (user[name])
        process.stdout.write(`${name}:\n  Scope: User config (available in all your projects)\n`)
      else fail(`No MCP server found with name: ${name}`)
      process.exit(0)
    }
    if (verb === 'remove') {
      const name = args[1]
      const scope = args.includes('-s') ? args[args.indexOf('-s') + 1] : null
      if ((scope === 'project' || !user[name]) && project[name]) {
        delete project[name]
        save(projFile, { mcpServers: project })
      } else if (user[name]) {
        delete user[name]
        save(file, user)
      } else fail(`No MCP server named "${name}".`)
      process.stdout.write(`Removed MCP server "${name}"\n`)
      process.exit(0)
    }
    fail(`error: unknown command '${verb}'`)
  }
  // codex
  const [verb, name, ...rest] = args
  if (verb === 'list') {
    const rows = Object.entries(user).map(([n, s]) => ({
      name: n,
      enabled: true,
      disabled_reason: null,
      transport:
        s.type === 'stdio'
          ? { type: 'stdio', command: s.command, args: s.args, env: s.env, env_vars: [], cwd: null }
          : { type: 'streamable_http', url: s.url, bearer_token_env_var: null, http_headers: null },
      auth_status: 'unsupported'
    }))
    process.stdout.write(JSON.stringify(rows, null, 2) + '\n')
    process.exit(0)
  }
  if (verb === 'add') {
    const env = {}
    let i = 0
    let spec = null
    while (i < rest.length) {
      if (rest[i] === '--env') {
        const [k, ...v] = rest[i + 1].split('=')
        env[k] = v.join('=')
        i += 2
      } else if (rest[i] === '--url') {
        spec = { type: 'http', url: rest[i + 1] }
        i += 2
      } else if (rest[i] === '--') {
        spec = { type: 'stdio', command: rest[i + 1], args: rest.slice(i + 2), env }
        break
      } else fail(`error: unexpected argument '${rest[i]}'`)
    }
    if (!spec) fail('error: the following required arguments were not provided: <COMMAND>')
    save(file, { ...user, [name]: spec })
    process.stdout.write(`Added global MCP server '${name}'.\n`)
    process.exit(0)
  }
  if (verb === 'remove') {
    if (user[name]) {
      delete user[name]
      save(file, user)
      process.stdout.write(`Removed global MCP server '${name}'.\n`)
    } else process.stdout.write(`No MCP server named '${name}' found.\n`)
    process.exit(0)
  }
  fail(`error: unrecognized subcommand '${verb}'`)
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [cli, , ...args] = process.argv.slice(2)
  mcpMain(cli, args, cli === 'claude' ? process.env.CLAUDE_CONFIG_DIR : process.env.CODEX_HOME)
}

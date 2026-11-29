// Worktree setup (#168): lockfile suggestions, copy patterns, files copied, the setup command,
// and each worktree's own PORT.
import { spawn } from 'node:child_process'
import { mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { workspaceSchema } from '@shared/schema'
import {
  assignWorktreePort,
  defaultWorktreeSetup,
  globMatch,
  setupCommand,
  suggestSetupCommand,
  validCopyPattern,
  withPort,
  worktreePortOf,
  SETUP_FILE_BYTES_MAX
} from '@shared/worktree-setup'
import { shellLaunch } from '@shared/preview'
import { copySetupFiles, runSetupCommand, topLevelNames } from '../../src/main/worktree-setup'
import type { ChatChild } from '../../src/main/chat/sessions'

describe('the setup command', () => {
  it('is suggested from the lockfile, one per ecosystem', () => {
    expect(suggestSetupCommand(['package.json', 'bun.lock'])).toBe('bun install')
    expect(suggestSetupCommand(['bun.lockb'])).toBe('bun install')
    expect(suggestSetupCommand(['pnpm-lock.yaml', 'package.json'])).toBe(
      'pnpm install --frozen-lockfile'
    )
    expect(suggestSetupCommand(['yarn.lock'])).toBe('yarn install')
    expect(suggestSetupCommand(['package-lock.json', 'package.json'])).toBe('npm ci')
    expect(suggestSetupCommand(['package.json'])).toBe('npm install')
    expect(suggestSetupCommand(['composer.lock', 'package-lock.json'])).toBe(
      'npm ci && composer install'
    )
    expect(suggestSetupCommand(['Gemfile.lock'])).toBe('bundle install')
    expect(suggestSetupCommand(['uv.lock'])).toBe('uv sync')
    expect(suggestSetupCommand(['Cargo.lock', 'README.md'])).toBeNull()
  })

  it('is the saved one when set: null follows the lockfile, empty runs nothing', () => {
    const files = ['bun.lock']
    expect(setupCommand(defaultWorktreeSetup(), files)).toBe('bun install')
    expect(setupCommand({ ...defaultWorktreeSetup(), command: '' }, files)).toBe('')
    expect(setupCommand({ ...defaultWorktreeSetup(), command: ' make dev ' }, files)).toBe(
      'make dev'
    )
    expect(setupCommand(defaultWorktreeSetup(), [])).toBe('')
  })
})

describe('copy patterns', () => {
  it('stay inside the checkout', () => {
    for (const ok of ['.env*', '.env', 'apps/web/.env.local', 'config/*.local.php'])
      expect(validCopyPattern(ok), ok).toBe(true)
    for (const bad of ['', '/etc/passwd', '../x', 'a/../b', 'a//b', '.git/config', 'C:\\x', '*/x'])
      expect(validCopyPattern(bad), bad).toBe(false)
    expect(globMatch('.env*', '.env.local')).toBe(true)
    expect(globMatch('?.txt', 'ab.txt')).toBe(false)
    expect(globMatch('*', '.git')).toBe(false)
    expect(globMatch('a.b', 'aXb')).toBe(false)
  })

  it('are saved without the bad ones; a missing setup is the default', () => {
    const ws = {
      id: 'w',
      name: 'p',
      panes: [],
      layout: null,
      worktreeSetup: { copy: ['.env*', '../up'], command: 'bun i', basePort: 4000 }
    }
    const parsed = workspaceSchema.parse(ws)
    expect(parsed.worktreeSetup).toEqual({ copy: ['.env*'], command: 'bun i', basePort: 4000 })
    expect(workspaceSchema.parse({ ...ws, worktreeSetup: undefined }).worktreeSetup).toEqual(
      defaultWorktreeSetup()
    )
    expect(
      workspaceSchema.parse({ ...ws, worktreeSetup: { basePort: 99999 } }).worktreeSetup
    ).toEqual(defaultWorktreeSetup())
  })
})

describe('ports', () => {
  it('give worktree n base + n, the smallest one free', () => {
    expect(assignWorktreePort(3000, [])).toBe(3001)
    expect(assignWorktreePort(3000, [3001, 3002])).toBe(3003)
    // A removed worktree's port is taken again.
    expect(assignWorktreePort(3000, [3001, 3003])).toBe(3002)
    expect(assignWorktreePort(0, [])).toBeNull()
    expect(assignWorktreePort(65534, [65535])).toBeNull()
  })

  it('are looked up by folder and put into a local preview address', () => {
    const ports = [{ dir: '~/.wraithgrid/worktrees/r/race-a-1', port: 3001 }]
    expect(worktreePortOf(ports, '~/.wraithgrid/worktrees/r/race-a-1')).toBe(3001)
    expect(worktreePortOf(ports, '~/proj')).toBeNull()
    expect(withPort('http://localhost:5173/app', 3002)).toBe('http://localhost:3002/app')
    expect(withPort('http://127.0.0.1:8000', 3002)).toBe('http://127.0.0.1:3002/')
    expect(withPort('https://example.com', 3002)).toBe('https://example.com')
    expect(withPort('http://localhost:5173', null)).toBe('http://localhost:5173')
    expect(withPort('', 3002)).toBe('')
  })
})

describe('setting up a worktree', () => {
  let tmp: string
  beforeEach(async () => {
    tmp = await realpath(await mkdtemp(path.join(os.tmpdir(), 'wg-setup-')))
  })
  afterEach(async () => {
    await rm(tmp, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
  })

  it('copies matching files once, never over the worktree’s own, never links or big files', async () => {
    const from = path.join(tmp, 'main')
    const to = path.join(tmp, 'wt')
    await mkdir(path.join(from, 'apps/web'), { recursive: true })
    await mkdir(path.join(from, '.env.d'))
    await mkdir(to)
    await writeFile(path.join(from, '.env'), 'A=1\n')
    await writeFile(path.join(from, '.env.local'), 'B=2\n')
    await writeFile(path.join(from, 'apps/web/.env'), 'C=3\n')
    await writeFile(path.join(to, '.env.local'), 'mine\n')
    await writeFile(path.join(from, 'big.env'), Buffer.alloc(SETUP_FILE_BYTES_MAX + 1))
    if (process.platform !== 'win32')
      await symlink('/etc/hostname', path.join(from, '.env.link')).catch(() => undefined)
    const pats = ['.env*', 'apps/web/.env*', '*.env', '../escape', 'missing/.env']
    expect(await copySetupFiles(from, to, pats)).toEqual(['.env', 'apps/web/.env'])
    expect(await readFile(path.join(to, '.env'), 'utf8')).toBe('A=1\n')
    expect(await readFile(path.join(to, '.env.local'), 'utf8')).toBe('mine\n')
    expect(await readFile(path.join(to, 'apps/web/.env'), 'utf8')).toBe('C=3\n')
    expect(await copySetupFiles(from, to, pats)).toEqual([])
    expect((await topLevelNames(to)).sort()).toEqual(['.env', '.env.local', 'apps'])
    expect(await topLevelNames(path.join(tmp, 'nope'))).toEqual([])
  })

  it.skipIf(process.platform === 'win32')(
    'runs the command with its PORT and reports a failure with its last lines',
    async () => {
      const run = (command: string, timeoutMs = 10_000) => {
        const env = { ...process.env, PORT: '3007' } as Record<string, string>
        const { file, args } = shellLaunch(command, process.platform, env)
        return runSetupCommand(
          (l) =>
            spawn(l.file, l.args as string[], { cwd: l.cwd, env: l.env }) as unknown as ChatChild,
          { file, args, cwd: tmp, env },
          command,
          timeoutMs
        )
      }
      expect(await run('echo "$PORT" > port.txt')).toBeNull()
      expect((await readFile(path.join(tmp, 'port.txt'), 'utf8')).trim()).toBe('3007')
      const err = await run('echo one; echo two >&2; exit 3')
      expect(err).toMatch(/exited with code 3/)
      expect(err).toContain('two')
      expect(await run('sleep 5', 200)).toMatch(/stopped/)
    }
  )
})

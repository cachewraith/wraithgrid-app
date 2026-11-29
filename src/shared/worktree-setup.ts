// What happens after Wraithgrid makes a worktree (#168): files copied over from the project's
// main checkout (`.env*` by default, they are never committed), a command run in it (suggested
// from the lockfile: `bun install`, `npm ci`, `composer install`…) and its own PORT (base + n),
// so racing worktrees can each run the code they wrote without clashing. Pure: main copies and
// runs (src/main/worktree-setup.ts, app-rs/crates/git/src/setup.rs), the store assigns ports.

export interface WorktreeSetup {
  /** Paths relative to the checkout; `*`/`?` only in the last part (`.env*`, `apps/web/.env*`). */
  copy: string[]
  /** null: suggested from the lockfile when the worktree is made; '': nothing to run. */
  command: string | null
  /** Worktree n gets PORT = base + n (n ≥ 1); 0: no PORT. */
  basePort: number
}

export interface WorktreePort {
  /** The worktree folder as panes have it (`~/.wraithgrid/worktrees/<repo>/<branch>`). */
  dir: string
  port: number
}

export const SETUP_COPY_MAX = 20
export const SETUP_COMMAND_MAX = 1000
export const PORT_BASE_DEFAULT = 3000
export const PORT_BASE_MAX = 65000
export const WORKTREE_PORTS_MAX = 64
/** Files copied per worktree, and the size of each: secrets and config, not build output. */
export const SETUP_FILES_MAX = 100
export const SETUP_FILE_BYTES_MAX = 1024 * 1024
/** A setup command that runs longer is stopped (a hung install must not hold the race). */
export const SETUP_TIMEOUT_MS = 15 * 60_000

export function defaultWorktreeSetup(): WorktreeSetup {
  return { copy: ['.env*'], command: null, basePort: PORT_BASE_DEFAULT }
}

/**
 * Relative, forward slashes, no `..` or empty parts, globs only in the file name, and never
 * git's own folder: a pattern can't reach outside the checkout or copy the repository itself.
 */
export function validCopyPattern(p: string): boolean {
  if (p.length < 1 || p.length > 200 || p.startsWith('/') || /[\\:\0]/.test(p)) return false
  const parts = p.split('/')
  if (parts.some((s) => s === '' || s === '.' || s === '..' || s === '.git')) return false
  return parts.slice(0, -1).every((s) => !/[*?[\]]/.test(s)) && !/[[\]]/.test(parts.at(-1)!)
}

/** `*` and `?` within one name; the rest literal. */
export function globMatch(glob: string, name: string): boolean {
  if (name === '.git') return false
  const re = glob
    .replace(/[.+^${}()|\\]/g, '\\$&')
    .replace(/\*/g, '.*')
    .replace(/\?/g, '.')
  return new RegExp(`^${re}$`, 's').test(name)
}

/** Lockfiles by ecosystem, the first one found in each wins (bun before pnpm before npm…). */
const LOCKFILES: readonly (readonly [file: string, command: string])[][] = [
  [
    ['bun.lock', 'bun install'],
    ['bun.lockb', 'bun install'],
    ['pnpm-lock.yaml', 'pnpm install --frozen-lockfile'],
    ['yarn.lock', 'yarn install'],
    ['package-lock.json', 'npm ci'],
    ['package.json', 'npm install']
  ],
  [
    ['composer.lock', 'composer install'],
    ['composer.json', 'composer install']
  ],
  [['Gemfile.lock', 'bundle install']],
  [
    ['uv.lock', 'uv sync'],
    ['poetry.lock', 'poetry install']
  ]
]

/** The install command for a checkout whose top-level files are `names`; null: nothing found. */
export function suggestSetupCommand(names: readonly string[]): string | null {
  const have = new Set(names)
  const picked = LOCKFILES.map((group) => group.find(([f]) => have.has(f))?.[1]).filter(
    (c): c is string => !!c
  )
  return picked.length ? picked.join(' && ') : null
}

/** The command a new worktree runs: the saved one, else the suggestion ('' = none). */
export function setupCommand(setup: WorktreeSetup, names: readonly string[]): string {
  return setup.command === null ? (suggestSetupCommand(names) ?? '') : setup.command.trim()
}

/** The next free port: base + n for the smallest n ≥ 1 not taken; null when PORT is off. */
export function assignWorktreePort(basePort: number, taken: readonly number[]): number | null {
  if (!basePort) return null
  const used = new Set(taken)
  for (let port = basePort + 1; port <= 65535; port++) if (!used.has(port)) return port
  return null
}

/** The port given to a worktree folder, or null. */
export function worktreePortOf(ports: readonly WorktreePort[], dir: string): number | null {
  return ports.find((p) => p.dir === dir)?.port ?? null
}

/** `http://localhost:5173/x` on the runner's port: `http://localhost:3002/x`. Others unchanged. */
export function withPort(url: string, port: number | null): string {
  if (port === null || !url) return url
  try {
    const u = new URL(url)
    if (!['localhost', '127.0.0.1', '[::1]'].includes(u.hostname)) return url
    u.port = String(port)
    return u.toString()
  } catch {
    return url
  }
}

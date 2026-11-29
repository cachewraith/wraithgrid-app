// Setting up a worktree Wraithgrid just made (#168): the project's uncommitted files (`.env*`)
// copied from the main checkout, then its setup command run there with the worktree's PORT
// (app-rs/crates/git/src/setup.rs + desktop-rs ipc/git.rs in the Tauri app).
import { copyFile, lstat, mkdir, readdir } from 'node:fs/promises'
import path from 'node:path'
import { plainLine } from '@shared/preview'
import {
  globMatch,
  SETUP_FILE_BYTES_MAX,
  SETUP_FILES_MAX,
  validCopyPattern
} from '@shared/worktree-setup'
import type { ChatChild, ChatLaunch } from './chat/sessions'

/** The names in a folder, for the lockfile suggestion ([] when unreadable). */
export async function topLevelNames(dir: string): Promise<string[]> {
  return readdir(dir).catch(() => [])
}

const exists = (p: string): Promise<boolean> =>
  lstat(p).then(
    () => true,
    () => false
  )

/**
 * Copies the files matching `patterns` from `from` (the main checkout) into `to` (the new
 * worktree) at the same relative paths: regular files only (a link is never followed), at most
 * SETUP_FILES_MAX of up to 1 MB each, never over a file the worktree has. Returns what it copied.
 */
export async function copySetupFiles(
  from: string,
  to: string,
  patterns: readonly string[]
): Promise<string[]> {
  const copied: string[] = []
  for (const pat of patterns.filter(validCopyPattern)) {
    const cut = pat.lastIndexOf('/')
    const dir = cut < 0 ? '' : pat.slice(0, cut)
    const glob = pat.slice(cut + 1)
    const srcDir = path.join(from, ...dir.split('/').filter(Boolean))
    const names = (await readdir(srcDir).catch(() => [] as string[]))
      .filter((n) => globMatch(glob, n))
      .sort()
    for (const name of names) {
      if (copied.length >= SETUP_FILES_MAX) return copied
      const st = await lstat(path.join(srcDir, name)).catch(() => null)
      if (!st?.isFile() || st.size > SETUP_FILE_BYTES_MAX) continue
      const rel = dir ? `${dir}/${name}` : name
      const dest = path.join(to, ...rel.split('/'))
      if (copied.includes(rel) || (await exists(dest))) continue
      try {
        await mkdir(path.dirname(dest), { recursive: true })
        await copyFile(path.join(srcDir, name), dest)
        copied.push(rel)
      } catch {
        // Unreadable or unwritable: the worktree still works without it.
      }
    }
  }
  return copied
}

/** Last lines of a failed setup command's output, shown in the chat's notice. */
const TAIL = 12

/**
 * Runs the setup command (`launch` is the platform's shell with it) and waits for it to end;
 * resolves null on exit code 0, else what went wrong with its last lines. Stopped after
 * `timeoutMs`: a hung install must not hold the race forever.
 */
export function runSetupCommand(
  spawn: (l: ChatLaunch) => ChatChild,
  launch: ChatLaunch,
  command: string,
  timeoutMs: number
): Promise<string | null> {
  return new Promise((resolve) => {
    let child: ChatChild
    try {
      child = spawn(launch)
    } catch (e) {
      resolve(`${command} did not start: ${(e as Error).message}`)
      return
    }
    const tail: string[] = []
    for (const s of [child.stdout, child.stderr]) {
      s.setEncoding('utf8')
      s.on('data', (chunk: string) => {
        for (const l of chunk.split(/\r?\n/)) {
          const line = plainLine(l)
          if (line.trim()) tail.push(line)
        }
        tail.splice(0, Math.max(0, tail.length - TAIL))
      })
    }
    stdinEnd(child)
    let done = false
    const finish = (r: string | null): void => {
      if (done) return
      done = true
      clearTimeout(timer)
      resolve(r)
    }
    const timer = setTimeout(() => {
      child.kill('SIGTERM')
      setTimeout(() => child.kill('SIGKILL'), 3000).unref()
      finish(`${command} was still running after 15 minutes and was stopped.`)
    }, timeoutMs)
    timer.unref?.()
    child.once('error', (err) => finish(`${command} failed: ${err.message}`))
    child.once('exit', (code, signal) =>
      finish(
        code === 0
          ? null
          : `${command} exited with ${code === null ? (signal ?? 'a signal') : `code ${code}`}:\n${tail.join('\n')}`
      )
    )
  })
}

/** Nothing is typed into a setup command: a prompt reads end-of-file and fails. */
function stdinEnd(child: ChatChild): void {
  try {
    child.stdin.end()
  } catch {
    // Already closed.
  }
}

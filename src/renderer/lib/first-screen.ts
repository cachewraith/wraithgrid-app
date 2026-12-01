// A new chat's first screen (#176): what its folder offers and how text is added to the box.
import type { FolderFacts, FolderFile } from '@shared/ipc-contract'

export interface Starter {
  label: string
  text: string
}

const IN_REPO: Starter[] = [
  {
    label: 'Explain this repo',
    text: 'Explain how this repo is put together: its folders, how they fit, and where to start reading.'
  },
  { label: 'Fix a bug…', text: 'Find and fix this bug. What happens: ' },
  { label: 'Write tests…', text: 'Write tests for ' },
  { label: 'Plan a change…', text: 'Plan this change before touching any file: ' }
]
const ACROSS: Starter[] = [
  {
    label: 'Explain how these repos fit',
    text: 'Explain how the repositories in this folder fit together and which one to open for what.'
  },
  { label: 'Fix a bug…', text: 'Find and fix this bug. What happens: ' },
  { label: 'Change across repos…', text: 'Make this change in every repository it touches: ' }
]
const PLAIN: Starter[] = [
  {
    label: 'Explain this folder',
    text: 'Explain what is in this folder and how it fits together.'
  },
  { label: 'Fix a bug…', text: 'Find and fix this bug. What happens: ' },
  { label: 'Plan a change…', text: 'Plan this change before touching any file: ' }
]

export const REVIEW = 'Review my uncommitted changes before I commit them.'
export const COMMIT = "Commit the uncommitted changes with a message in this repo's style."
export const NEW_PROJECT = 'Set up a new project here. It should '

export function startersFor(facts: FolderFacts | null): Starter[] {
  if (facts?.kind === 'empty') return []
  if (facts?.kind === 'repo') return IN_REPO
  if (facts?.kind === 'folder' && facts.repos.length > 0) return ACROSS
  return PLAIN
}

/** What a row adds goes after what is already typed, never in its place. */
export function addToDraft(draft: string, text: string): string {
  if (!draft.trim()) return text
  return /\s$/.test(draft) ? draft + text : `${draft} ${text}`
}

/** A changed file as the `@` menu writes it; a path with spaces can't be a mention. */
export function fileMention(path: string): string {
  return /\s/.test(path) ? `"${path}" ` : `@${path} `
}

export function plusMinus(f: Pick<FolderFile, 'added' | 'removed'>): { add: string; del: string } {
  return {
    add: f.added > 0 ? `+${f.added}` : '',
    del: f.removed > 0 ? `−${f.removed}` : ''
  }
}

/** git's letter in words, for the row's name. */
export const STATUS_WORD: Record<string, string> = {
  M: 'Modified',
  A: 'Added',
  D: 'Deleted',
  R: 'Renamed',
  T: 'Type changed',
  U: 'In conflict',
  '?': 'New'
}

/** Git facts may arrive for the folder the chat just left. */
const norm = (p: string): string => p.replace(/[\\/]+/g, '/').replace(/\/$/, '')
export function sameFolder(a: string, b: string): boolean {
  return norm(a) === norm(b)
}

/** `dir` is somewhere inside `top`. */
export function isUnder(dir: string, top: string): boolean {
  return norm(dir).startsWith(`${norm(top)}/`)
}

// Rewind a chat turn (#170): the three choices and the words the dialog and the chat use for
// them. Pure, so the node tests can import it (the dialog itself is a .tsx).
import type { RewindFile, RewindPreview } from '@shared/chat'

/** Code only: files back, conversation kept. Both: files back, conversation forked there.
 * Chat only: files kept, conversation forked there. */
export type RewindMode = 'code' | 'both' | 'chat'

export const REWIND_MODES: { mode: RewindMode; label: string; hint: string }[] = [
  {
    mode: 'code',
    label: 'Code only',
    hint: 'Put the files back as they were before this message; the conversation stays.'
  },
  {
    mode: 'both',
    label: 'Code and chat',
    hint: 'Put the files back and carry on from this message in a new session.'
  },
  {
    mode: 'chat',
    label: 'Chat only',
    hint: 'Keep the files; carry on from this message in a new session.'
  }
]

export const touchesFiles = (mode: RewindMode): boolean => mode !== 'chat'
export const touchesChat = (mode: RewindMode): boolean => mode !== 'code'

const plural = (n: number, one: string): string => `${n} ${one}${n === 1 ? '' : 's'}`

/** "3 files" or "No files changed since". */
export function filesSummary(files: RewindFile[]): string {
  return files.length ? plural(files.length, 'file') : 'No files changed since this message'
}

/** What a choice can't do here, or null when it can go ahead. */
export function blockedReason(
  mode: RewindMode,
  preview: RewindPreview | null,
  busy: boolean
): string | null {
  if (busy) return 'Wait for the turn to end, or stop it first.'
  if (!touchesFiles(mode)) return null
  if (!preview) return 'Reading the checkpoint…'
  return preview.ok ? null : preview.error
}

/** The line across the chat where a rewound conversation goes on. */
export function rewindDivider(mode: RewindMode, files: number, at: Date): string {
  const time = at.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
  const what =
    mode === 'chat' ? 'Rewound the chat' : `Rewound the chat and ${plural(files, 'file')}`
  return `${what} · new session · ${time}`
}

/** The note a code-only rewind leaves in the chat. */
export function codeRewindNotice(text: string, files: number): string {
  const short = text.replace(/\s+/g, ' ').trim()
  const quote = short.length > 60 ? `${short.slice(0, 57)}…` : short
  return files
    ? `Rewound ${plural(files, 'file')} to before “${quote}”`
    : `No files to rewind: they are as they were before “${quote}”`
}

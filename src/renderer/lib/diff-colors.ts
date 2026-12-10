// The colors of added and removed lines (Settings → Git and worktrees → Diff colors): the
// theme's green and red, as always, or a blue and orange that stay apart for red–green color
// blindness (Okabe–Ito). Set as CSS variables on the root; every diff (Changes panel, a chat's
// edit previews, the turn's files row) reads `--dadd`/`--ddel` and their backgrounds.
import type { Prefs } from '@shared/prefs'

export function diffColorVars(
  choice: Prefs['diffColors'],
  mode: 'dark' | 'light'
): Record<string, string> {
  if (choice === 'red-green')
    return {
      '--dadd': 'var(--ok)',
      '--ddel': 'var(--err)',
      '--dadd-bg': 'var(--addbg)',
      '--ddel-bg': 'var(--delbg)'
    }
  return mode === 'dark'
    ? {
        '--dadd': '#56b4e9',
        '--ddel': '#e69f00',
        '--dadd-bg': 'rgba(86, 180, 233, 0.12)',
        '--ddel-bg': 'rgba(230, 159, 0, 0.12)'
      }
    : {
        '--dadd': '#0072b2',
        '--ddel': '#b35a00',
        '--dadd-bg': 'rgba(0, 114, 178, 0.1)',
        '--ddel-bg': 'rgba(213, 94, 0, 0.1)'
      }
}

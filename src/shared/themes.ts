// App themes: the built-in ones, and theme files people make (~/.wraithgrid/themes/*.json).
// A theme is colors only. Every value is checked against a strict hex pattern, so a theme
// file can never carry CSS or script; the renderer sets the values as CSS variables.
import { z } from 'zod'
import type { Prefs } from './prefs'
import type { AccentName, ThemeName } from './types'

/** A theme file's color names → the CSS variables they set (tokens.css). */
export const THEME_COLOR_VARS = {
  bg: '--bg',
  sidebar: '--bg2',
  panel: '--panel',
  raised: '--raise',
  line: '--line',
  lineStrong: '--line2',
  text: '--tx',
  muted: '--mu',
  faint: '--fa',
  accent: '--acc',
  accentText: '--acct',
  accentFill: '--accf',
  accentFillHover: '--accf-h',
  onAccent: '--on-acc',
  terminal: '--term',
  ok: '--ok',
  warn: '--warn',
  err: '--err',
  info: '--cy',
  selection: '--sel',
  hover: '--hover',
  frame: '--frame',
  // Chat and code (#24); left out, they are mixed from the colors above.
  userBubble: '--user-bg',
  codeBlock: '--code-bg',
  diffAdd: '--addbg',
  diffDel: '--delbg'
} as const
export type ThemeColorName = keyof typeof THEME_COLOR_VARS

// prettier-ignore
export const ANSI_NAMES = [
  'black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white',
  'brightBlack', 'brightRed', 'brightGreen', 'brightYellow',
  'brightBlue', 'brightMagenta', 'brightCyan', 'brightWhite'
] as const
export type AnsiName = (typeof ANSI_NAMES)[number]

export interface ThemeTerminalColors extends Partial<Record<AnsiName, string>> {
  background?: string
  foreground?: string
  cursor?: string
  selection?: string
}

// ---- Style: everything but colors (#24). Fixed options only, never raw CSS. ------------

/** UI fonts a theme may name → the font stack used. Geist is bundled; others if installed. */
export const UI_FONTS = {
  Geist: "'Geist', ui-sans-serif, system-ui, sans-serif",
  System: "system-ui, -apple-system, 'Segoe UI', Roboto, 'Helvetica Neue', sans-serif",
  Inter: "'Inter', 'Geist', ui-sans-serif, system-ui, sans-serif",
  'IBM Plex Sans': "'IBM Plex Sans', 'Geist', ui-sans-serif, system-ui, sans-serif",
  'Source Sans 3': "'Source Sans 3', 'Geist', ui-sans-serif, system-ui, sans-serif",
  'Noto Sans': "'Noto Sans', 'Geist', ui-sans-serif, system-ui, sans-serif"
} as const
/** Mono fonts a theme may name. JetBrains Mono is bundled; others if installed. */
export const MONO_FONTS = {
  'JetBrains Mono': "'JetBrains Mono', ui-monospace, monospace",
  System: "ui-monospace, 'SF Mono', Menlo, Consolas, 'DejaVu Sans Mono', monospace",
  'IBM Plex Mono': "'IBM Plex Mono', 'JetBrains Mono', ui-monospace, monospace",
  'Fira Code': "'Fira Code', 'JetBrains Mono', ui-monospace, monospace",
  'Cascadia Code': "'Cascadia Code', 'JetBrains Mono', ui-monospace, monospace"
} as const
export type UiFont = keyof typeof UI_FONTS
export type MonoFont = keyof typeof MONO_FONTS

/** Corner radius: a scale on every rounded corner (`--rs`). */
export const THEME_RADIUS = { small: 0.6, medium: 1.2, large: 1.6 } as const
export const THEME_BORDER = { thin: '1px', thick: '1.5px' } as const
export const THEME_DEPTH = ['flat', 'soft', 'deep'] as const
export const THEME_DENSITY = { compact: 0.85, comfortable: 1, spacious: 1.15 } as const
/** Animation: `prefers-reduced-motion` always wins over `on`. */
export const THEME_MOTION = ['on', 'reduced', 'off'] as const
/** Chat layout (`data-layout`): `lane` is a centered reading column with right-hand bubbles. */
export const THEME_LAYOUT = ['classic', 'lane'] as const
export const CHAT_TEXT_MIN = 13
export const CHAT_TEXT_MAX = 17

export interface ThemeStyle {
  font?: UiFont
  monoFont?: MonoFont
  /** Chat message text, px. */
  chatTextSize?: number
  radius?: keyof typeof THEME_RADIUS
  border?: keyof typeof THEME_BORDER
  depth?: (typeof THEME_DEPTH)[number]
  density?: keyof typeof THEME_DENSITY
  motion?: (typeof THEME_MOTION)[number]
  /** A faint accent glow over the window frame. */
  frameGradient?: boolean
  layout?: (typeof THEME_LAYOUT)[number]
}

/** A theme as a file holds it (and as the built-ins are written). */
export interface ThemeFile {
  name: string
  mode: ThemeName
  author?: string
  colors: Partial<Record<ThemeColorName, string>> & { bg: string; text: string; accent: string }
  terminal?: ThemeTerminalColors
  style?: ThemeStyle
}

/** A theme the app can draw: built in, or loaded from the themes folder. */
export interface AppTheme extends ThemeFile {
  id: string
  builtIn: boolean
}

export const THEMES_FILE_MAX = 64 * 1024
export const THEMES_MAX = 100

/** `#rgb`, `#rrggbb` or `#rrggbbaa`, stored as lowercase `#rrggbb[aa]`. */
const HEX = /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/
export const themeColorSchema = z
  .string()
  .regex(HEX, 'must be a hex color like #1f2937')
  .transform((s) => {
    const v = s.toLowerCase()
    return v.length === 4 ? `#${v[1]}${v[1]}${v[2]}${v[2]}${v[3]}${v[3]}` : v
  })

const optionalColors = Object.fromEntries(
  Object.keys(THEME_COLOR_VARS).map((k) => [k, themeColorSchema.optional()])
) as Record<ThemeColorName, z.ZodOptional<typeof themeColorSchema>>

export const themeFileSchema = z.object({
  name: z
    .string()
    .trim()
    .min(1)
    .max(40)
    .regex(/^[^\p{Cc}<>]+$/u, 'has characters a name cannot use'),
  mode: z.enum(['dark', 'light']),
  author: z
    .string()
    .trim()
    .max(60)
    .regex(/^[^\p{Cc}<>]*$/u)
    .optional(),
  colors: z
    .object({
      ...optionalColors,
      bg: themeColorSchema,
      text: themeColorSchema,
      accent: themeColorSchema
    })
    .strict(),
  terminal: z
    .object({
      background: themeColorSchema.optional(),
      foreground: themeColorSchema.optional(),
      cursor: themeColorSchema.optional(),
      selection: themeColorSchema.optional(),
      ...(Object.fromEntries(ANSI_NAMES.map((k) => [k, themeColorSchema.optional()])) as Record<
        AnsiName,
        z.ZodOptional<typeof themeColorSchema>
      >)
    })
    .strict()
    .optional(),
  style: z
    .object({
      font: z.enum(Object.keys(UI_FONTS) as [UiFont, ...UiFont[]]).optional(),
      monoFont: z.enum(Object.keys(MONO_FONTS) as [MonoFont, ...MonoFont[]]).optional(),
      chatTextSize: z.number().int().min(CHAT_TEXT_MIN).max(CHAT_TEXT_MAX).optional(),
      radius: z.enum(['small', 'medium', 'large']).optional(),
      border: z.enum(['thin', 'thick']).optional(),
      depth: z.enum(THEME_DEPTH).optional(),
      density: z.enum(['compact', 'comfortable', 'spacious']).optional(),
      motion: z.enum(THEME_MOTION).optional(),
      frameGradient: z.boolean().optional(),
      layout: z.enum(THEME_LAYOUT).optional()
    })
    .strict()
    .optional()
})

export type ThemeParse = { ok: true; theme: ThemeFile } | { ok: false; error: string }

/** Validates an untrusted theme file's parsed JSON. */
export function parseThemeFile(raw: unknown): ThemeParse {
  const r = themeFileSchema.safeParse(raw)
  if (!r.success) {
    const issue = r.error.issues[0]!
    const where = issue.path.length ? `${issue.path.join('.')}: ` : ''
    return { ok: false, error: `${where}${issue.message}` }
  }
  // Drop the keys zod left undefined, so the saved file stays as small as it was written.
  return { ok: true, theme: JSON.parse(JSON.stringify(r.data)) as ThemeFile }
}

/** A theme name as a file name / id: `My Ocean!` → `my-ocean`. */
export function themeSlug(name: string): string {
  const s = name
    .toLowerCase()
    .normalize('NFKD')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 40)
  return s || 'theme'
}

// ---- Built-in themes --------------------------------------------------------------

const ansi = (a: string[]): Record<AnsiName, string> =>
  Object.fromEntries(ANSI_NAMES.map((k, i) => [k, a[i]!])) as Record<AnsiName, string>

// prettier-ignore
export const BUILT_IN_THEMES: AppTheme[] = [
  {
    id: 'carbon',
    builtIn: true,
    name: 'Carbon',
    style: {
      font: 'System', radius: 'medium', depth: 'flat', border: 'thin', chatTextSize: 14, layout: 'lane'
    },
    mode: 'dark',
    colors: {
      bg: '#000000', sidebar: '#000000', panel: '#111111', raised: '#1e1e1e',
      line: '#1a1a1a', lineStrong: '#262626', text: '#f5f5f5', muted: '#a3a3a3', faint: '#969696',
      accent: '#3b6ff0', accentText: '#8fb0ff', accentFill: '#3a6cec', accentFillHover: '#2f5fd6',
      onAccent: '#ffffff', terminal: '#000000', ok: '#34d399', warn: '#fbbf24', err: '#f87171',
      info: '#60a5fa', selection: '#161616', hover: '#121212', frame: '#000000',
      userBubble: '#1e1e1e', codeBlock: '#0d0d0d', diffAdd: '#34d3991f', diffDel: '#f871711f'
    },
    terminal: {
      background: '#000000', foreground: '#f5f5f5', cursor: '#8fb0ff', selection: '#3b6ff061',
      ...ansi([
        '#1a1a1a', '#f87171', '#34d399', '#fbbf24', '#60a5fa', '#c084fc', '#22d3ee', '#e5e5e5',
        '#737373', '#fca5a5', '#6ee7b7', '#fde68a', '#93c5fd', '#d8b4fe', '#67e8f9', '#ffffff'
      ])
    }
  },
  {
    id: 'carbon-light',
    builtIn: true,
    name: 'Carbon Light',
    style: {
      font: 'System', radius: 'medium', depth: 'flat', border: 'thin', chatTextSize: 14, layout: 'lane'
    },
    mode: 'light',
    colors: {
      bg: '#fcfcfc', sidebar: '#fafafa', panel: '#ffffff', raised: '#f4f4f5',
      line: '#e4e4e7', lineStrong: '#d4d4d8', text: '#18181b', muted: '#52525b', faint: '#63636b',
      accent: '#1f4fd6', accentText: '#1a44b8', accentFill: '#1f4fd6', accentFillHover: '#1a44b8',
      onAccent: '#ffffff', terminal: '#fcfcfc', ok: '#04694c', warn: '#9a4a06', err: '#b91c1c',
      info: '#1d4ed8', selection: '#f0f0f1', hover: '#f4f4f5', frame: '#fafafa',
      userBubble: '#ebebed', codeBlock: '#fafafa', diffAdd: '#0478571a', diffDel: '#b91c1c1a'
    },
    terminal: {
      background: '#fcfcfc', foreground: '#18181b', cursor: '#1a44b8', selection: '#1f4fd638',
      ...ansi([
        '#18181b', '#b91c1c', '#047857', '#b45309', '#1d4ed8', '#7e22ce', '#0e7490', '#d4d4d8',
        '#71717a', '#dc2626', '#059669', '#d97706', '#2563eb', '#9333ea', '#0891b2', '#52525b'
      ])
    }
  },
  {
    id: 'wg-graphite-dark',
    builtIn: true,
    name: 'Graphite',
    style: { radius: 'medium', depth: 'soft', density: 'comfortable' },
    mode: 'dark',
    colors: {
      bg: '#1f2021', sidebar: '#151516', panel: '#2a2b2c', raised: '#323334',
      line: '#313233', lineStrong: '#434445', text: '#f2f3f5', muted: '#b9babc', faint: '#9c9d9f',
      accent: '#3874cc', accentText: '#92b9f3', accentFill: '#3874cc', accentFillHover: '#3064af',
      onAccent: '#ffffff', terminal: '#19191a', ok: '#5cd786', warn: '#f4be4f', err: '#fd7277',
      info: '#7dd3fc', selection: '#2c2c2d', hover: '#222223', frame: '#151516',
      userBubble: '#2a2b2c', codeBlock: '#19191a', diffAdd: '#4dc17421', diffDel: '#f0646c21'
    },
    terminal: {
      background: '#19191a', foreground: '#f2f3f5', cursor: '#92b9f3', selection: '#3874cc61',
      ...ansi([
        '#2b2b2b', '#fd7277', '#5cd786', '#f4be4f', '#8ab4ff', '#b5aaff', '#7dd3fc', '#f2f3f5',
        '#9c9d9f', '#fda4af', '#86efac', '#fde68a', '#b4ccff', '#c4b8ff', '#bae6fd', '#ffffff'
      ])
    }
  },
  {
    id: 'wg-graphite-light',
    builtIn: true,
    name: 'Graphite Light',
    style: { radius: 'medium', depth: 'soft', density: 'comfortable' },
    mode: 'light',
    colors: {
      bg: '#fdfdfd', sidebar: '#eaeaec', panel: '#ffffff', raised: '#f0f0f0',
      line: '#e7e7e7', lineStrong: '#d5d5d5', text: '#1d1e1f', muted: '#4c4d4f', faint: '#626365',
      accent: '#3370c7', accentText: '#215db3', accentFill: '#3370c7', accentFillHover: '#2c60ab',
      onAccent: '#ffffff', terminal: '#f5f5f6', ok: '#04773b', warn: '#905c08', err: '#c12535',
      info: '#0369a1', selection: '#d6d6d8', hover: '#f1f1f1', frame: '#eaeaec',
      userBubble: '#f0f0f0', codeBlock: '#f5f5f6', diffAdd: '#44c17029', diffDel: '#f0646c21'
    },
    terminal: {
      background: '#f5f5f6', foreground: '#1d1e1f', cursor: '#215db3', selection: '#3370c738',
      ...ansi([
        '#1d1e1f', '#c12535', '#04773b', '#905c08', '#1d4ed8', '#5a3de0', '#0369a1', '#d4d4d0',
        '#626365', '#e11d48', '#16a34a', '#ca8a04', '#2563eb', '#6d4cf0', '#0284c7', '#4c4d4f'
      ])
    }
  },
  {
    id: 'wg-iris-dark',
    builtIn: true,
    name: 'Iris',
    style: { radius: 'medium', depth: 'soft', density: 'comfortable' },
    mode: 'dark',
    colors: {
      bg: '#201f24', sidebar: '#151419', panel: '#2b2a30', raised: '#333237',
      line: '#323136', lineStrong: '#444347', text: '#f3f3f5', muted: '#bab9c2', faint: '#9c9ca5',
      accent: '#7757e1', accentText: '#b5aaff', accentFill: '#7757e1', accentFillHover: '#664bc2',
      onAccent: '#ffffff', terminal: '#19191d', ok: '#5cd786', warn: '#f4be4f', err: '#fd7277',
      info: '#7dd3fc', selection: '#2c2c30', hover: '#222126', frame: '#151419',
      userBubble: '#2b2a30', codeBlock: '#19191d', diffAdd: '#4dc17421', diffDel: '#f0646c21'
    },
    terminal: {
      background: '#19191d', foreground: '#f3f3f5', cursor: '#b5aaff', selection: '#7757e161',
      ...ansi([
        '#2b2b2b', '#fd7277', '#5cd786', '#f4be4f', '#8ab4ff', '#b5aaff', '#7dd3fc', '#f3f3f5',
        '#9c9ca5', '#fda4af', '#86efac', '#fde68a', '#b4ccff', '#c4b8ff', '#bae6fd', '#ffffff'
      ])
    }
  },
  {
    id: 'wg-iris-light',
    builtIn: true,
    name: 'Iris Light',
    style: { radius: 'medium', depth: 'soft', density: 'comfortable' },
    mode: 'light',
    colors: {
      bg: '#fdfdff', sidebar: '#eae9f1', panel: '#ffffff', raised: '#f0f0f2',
      line: '#e7e7e9', lineStrong: '#d5d5d8', text: '#1e1d24', muted: '#4d4c55', faint: '#63626c',
      accent: '#7352dc', accentText: '#633fc7', accentFill: '#7352dc', accentFillHover: '#6347bd',
      onAccent: '#ffffff', terminal: '#f5f5f8', ok: '#04773b', warn: '#905c08', err: '#c12535',
      info: '#0369a1', selection: '#d6d5dc', hover: '#f1f1f3', frame: '#eae9f1',
      userBubble: '#f0f0f2', codeBlock: '#f5f5f8', diffAdd: '#44c17029', diffDel: '#f0646c21'
    },
    terminal: {
      background: '#f5f5f8', foreground: '#1e1d24', cursor: '#633fc7', selection: '#7352dc38',
      ...ansi([
        '#1e1d24', '#c12535', '#04773b', '#905c08', '#1d4ed8', '#5a3de0', '#0369a1', '#d4d4d0',
        '#63626c', '#e11d48', '#16a34a', '#ca8a04', '#2563eb', '#6d4cf0', '#0284c7', '#4d4c55'
      ])
    }
  },
  {
    id: 'wg-sand-dark',
    builtIn: true,
    name: 'Sand',
    style: { radius: 'medium', depth: 'soft', density: 'comfortable' },
    mode: 'dark',
    colors: {
      bg: '#241f1a', sidebar: '#191410', panel: '#302924', raised: '#37322d',
      line: '#36312c', lineStrong: '#47433f', text: '#f5f3f1', muted: '#c2b9b1', faint: '#a59b92',
      accent: '#b8542a', accentText: '#e8a58c', accentFill: '#b8542a', accentFillHover: '#9e4824',
      onAccent: '#ffffff', terminal: '#1d1814', ok: '#5cd786', warn: '#f4be4f', err: '#fd7277',
      info: '#7dd3fc', selection: '#302c28', hover: '#26211d', frame: '#191410',
      userBubble: '#302924', codeBlock: '#1d1814', diffAdd: '#4dc17421', diffDel: '#f0646c21'
    },
    terminal: {
      background: '#1d1814', foreground: '#f5f3f1', cursor: '#e8a58c', selection: '#b8542a61',
      ...ansi([
        '#302924', '#fd7277', '#5cd786', '#f4be4f', '#8ab4ff', '#e8a58c', '#7dd3fc', '#f5f3f1',
        '#a59b92', '#fda4af', '#86efac', '#fde68a', '#b4ccff', '#c4b8ff', '#bae6fd', '#ffffff'
      ])
    }
  },
  {
    id: 'wg-sand-light',
    builtIn: true,
    name: 'Sand Light',
    style: { radius: 'medium', depth: 'soft', density: 'comfortable' },
    mode: 'light',
    colors: {
      bg: '#fefdfb', sidebar: '#f0e9e3', panel: '#ffffff', raised: '#f1f0ed',
      line: '#e8e7e4', lineStrong: '#d7d5d2', text: '#231d17', muted: '#554b43', faint: '#6b6158',
      accent: '#b35025', accentText: '#9e3e0e', accentFill: '#b35025', accentFillHover: '#9a4520',
      onAccent: '#ffffff', terminal: '#f8f4f1', ok: '#04773b', warn: '#905c08', err: '#c12535',
      info: '#0369a1', selection: '#dcd5cf', hover: '#f2f1ee', frame: '#f0e9e3',
      userBubble: '#f1f0ed', codeBlock: '#f8f4f1', diffAdd: '#44c17029', diffDel: '#f0646c21'
    },
    terminal: {
      background: '#f8f4f1', foreground: '#231d17', cursor: '#9e3e0e', selection: '#b3502538',
      ...ansi([
        '#231d17', '#c12535', '#04773b', '#905c08', '#1d4ed8', '#5a3de0', '#0369a1', '#d4d4d0',
        '#6b6158', '#e11d48', '#16a34a', '#ca8a04', '#2563eb', '#6d4cf0', '#0284c7', '#554b43'
      ])
    }
  },
  {
    id: 'wraith',
    builtIn: true,
    name: 'Wraith',
    style: { radius: 'medium', depth: 'soft', density: 'comfortable' },
    mode: 'dark',
    colors: {
      bg: '#1c1c1c', sidebar: '#171717', panel: '#232323', raised: '#2a2a2a',
      line: '#2b2b2b', lineStrong: '#3a3a3a', text: '#ececec', muted: '#b4b4b4', faint: '#8f8f8f',
      accent: '#7c5cff', accentText: '#a996ff', accentFill: '#6a4cf0', accentFillHover: '#5a3de0',
      onAccent: '#ffffff', terminal: '#1c1c1c', ok: '#4ade80', warn: '#fbbf24', err: '#fb7185',
      info: '#7dd3fc', selection: '#2a2a2a', hover: '#242424', frame: '#121212',
      userBubble: '#343044', codeBlock: '#181818', diffAdd: '#4ade801f', diffDel: '#fb71851f'
    },
    terminal: {
      background: '#1c1c1c', foreground: '#ececec', cursor: '#a996ff', selection: '#7c5cff61',
      ...ansi([
        '#2b2b2b', '#fb7185', '#4ade80', '#fbbf24', '#8ab4ff', '#a996ff', '#7dd3fc', '#ececec',
        '#8f8f8f', '#fda4af', '#86efac', '#fde68a', '#b4ccff', '#c4b8ff', '#bae6fd', '#ffffff'
      ])
    }
  },
  {
    id: 'midnight',
    builtIn: true,
    name: 'Midnight',
    style: { font: 'System', depth: 'flat', density: 'compact', chatTextSize: 14 },
    mode: 'dark',
    colors: {
      bg: '#0f1420', sidebar: '#0b0f19', panel: '#151b29', raised: '#1b2333',
      line: '#1e2636', lineStrong: '#2b3548', text: '#e2e8f5', muted: '#a6b0c3', faint: '#7c879c',
      accent: '#22d3ee', accentText: '#67e8f9', accentFill: '#0891b2', accentFillHover: '#0e7490',
      onAccent: '#ffffff', terminal: '#0f1420', ok: '#4ade80', warn: '#fbbf24', err: '#fb7185',
      info: '#7dd3fc', selection: '#1b2333', hover: '#141a27', frame: '#080b12',
      userBubble: '#1c3849', codeBlock: '#0c101b', diffAdd: '#4ade801f', diffDel: '#fb71851f'
    },
    terminal: {
      background: '#0f1420', foreground: '#e2e8f5', cursor: '#67e8f9', selection: '#22d3ee4d',
      ...ansi([
        '#1e2636', '#fb7185', '#4ade80', '#fbbf24', '#7aa2f7', '#c4a7ff', '#67e8f9', '#e2e8f5',
        '#7c879c', '#fda4af', '#86efac', '#fde68a', '#a5c0ff', '#ddd0ff', '#a5f3fc', '#ffffff'
      ])
    }
  },
  {
    id: 'clay',
    builtIn: true,
    name: 'Clay',
    style: { depth: 'deep', density: 'spacious', chatTextSize: 15, frameGradient: true },
    mode: 'dark',
    colors: {
      bg: '#1f1b18', sidebar: '#191613', panel: '#26211d', raised: '#2e2823',
      line: '#2f2924', lineStrong: '#3f3730', text: '#f0e9e1', muted: '#c2b6a8', faint: '#968a7d',
      accent: '#d97757', accentText: '#eba184', accentFill: '#c8643f', accentFillHover: '#b05533',
      onAccent: '#ffffff', terminal: '#1f1b18', ok: '#8fcf7a', warn: '#f2b84b', err: '#f07a7a',
      info: '#8ec5d6', selection: '#2e2823', hover: '#26211d', frame: '#12100e',
      userBubble: '#433129', codeBlock: '#1a1714', diffAdd: '#8fcf7a1f', diffDel: '#f07a7a1f'
    },
    terminal: {
      background: '#1f1b18', foreground: '#f0e9e1', cursor: '#eba184', selection: '#d977574d',
      ...ansi([
        '#2f2924', '#f07a7a', '#8fcf7a', '#f2b84b', '#8fb3e0', '#d9a0c8', '#8ec5d6', '#e8dfd4',
        '#968a7d', '#f7a1a1', '#b2e0a2', '#f7d08a', '#b3cdef', '#e8c0dc', '#b4dce8', '#fffaf3'
      ])
    }
  },
  {
    id: 'daylight',
    builtIn: true,
    name: 'Daylight',
    style: { radius: 'medium', depth: 'soft', density: 'comfortable' },
    mode: 'light',
    colors: {
      bg: '#ffffff', sidebar: '#f9f9f8', panel: '#ffffff', raised: '#efefed',
      line: '#e7e7e4', lineStrong: '#d4d4d0', text: '#1f1f1f', muted: '#4a4a4a', faint: '#6b6b6b',
      accent: '#7c5cff', accentText: '#5a3de0', accentFill: '#6a4cf0', accentFillHover: '#5a3de0',
      onAccent: '#ffffff', terminal: '#ffffff', ok: '#15803d', warn: '#a16207', err: '#be123c',
      info: '#0369a1', selection: '#ececea', hover: '#f2f2f0', frame: '#e8e8e7',
      userBubble: '#e4e0ef', codeBlock: '#fafafa', diffAdd: '#15803d1a', diffDel: '#be123c1a'
    },
    terminal: {
      background: '#ffffff', foreground: '#1f1f1f', cursor: '#5a3de0', selection: '#5a3de038',
      ...ansi([
        '#1f1f1f', '#be123c', '#15803d', '#a16207', '#1d4ed8', '#5a3de0', '#0369a1', '#d4d4d0',
        '#6b6b6b', '#e11d48', '#16a34a', '#ca8a04', '#2563eb', '#6d4cf0', '#0284c7', '#4a4a4a'
      ])
    }
  },
  {
    id: 'paper',
    builtIn: true,
    name: 'Paper',
    style: { border: 'thick', depth: 'flat', monoFont: 'IBM Plex Mono', chatTextSize: 15 },
    mode: 'light',
    colors: {
      bg: '#fbf8f1', sidebar: '#f3eee3', panel: '#fffdf8', raised: '#ece5d6',
      line: '#e6dfcf', lineStrong: '#d3c9b5', text: '#2b2620', muted: '#574f44', faint: '#7a7063',
      accent: '#2f5fb3', accentText: '#244c94', accentFill: '#2f5fb3', accentFillHover: '#244c94',
      onAccent: '#ffffff', terminal: '#fbf8f1', ok: '#2f7d32', warn: '#9a6700', err: '#b42318',
      info: '#1f6f8b', selection: '#ece5d6', hover: '#f4efe4', frame: '#e8e1d2',
      userBubble: '#d9d8d2', codeBlock: '#f5f0e6', diffAdd: '#2f7d321a', diffDel: '#b423181a'
    },
    terminal: {
      background: '#fbf8f1', foreground: '#2b2620', cursor: '#244c94', selection: '#2f5fb338',
      ...ansi([
        '#2b2620', '#b42318', '#2f7d32', '#9a6700', '#2f5fb3', '#8a3fa0', '#1f6f8b', '#d3c9b5',
        '#7a7063', '#d1361f', '#3c9a40', '#b98100', '#4876c9', '#a457bb', '#2a88a8', '#574f44'
      ])
    }
  }
]

/** The themes a new install starts with (Carbon; Graphite in #175); existing configs keep theirs. */
export const NEW_INSTALL_THEME_ID: Record<ThemeName, string> = {
  dark: 'carbon',
  light: 'carbon-light'
}

/** The theme a mode falls back to when the picked one is gone. */
export const DEFAULT_THEME_ID: Record<ThemeName, string> = { dark: 'wraith', light: 'daylight' }

/** The picked theme for a mode, or that mode's default when it is missing or the wrong mode. */
export function pickTheme(themes: readonly AppTheme[], id: string, mode: ThemeName): AppTheme {
  const t = themes.find((x) => x.id === id && x.mode === mode)
  return t ?? themes.find((x) => x.id === DEFAULT_THEME_ID[mode])!
}

// ---- Accent override -----------------------------------------------------------------

export interface AccentColors {
  accent: string
  accentText: string
  accentFill: string
  accentFillHover: string
  onAccent: string
}

// prettier-ignore
export const ACCENT_PRESETS: Record<AccentName, Record<ThemeName, AccentColors>> = {
  violet: {
    dark: { accent: '#7c5cff', accentText: '#a996ff', accentFill: '#6a4cf0', accentFillHover: '#5a3de0', onAccent: '#ffffff' },
    light: { accent: '#7c5cff', accentText: '#5a3de0', accentFill: '#6a4cf0', accentFillHover: '#5a3de0', onAccent: '#ffffff' }
  },
  blue: {
    dark: { accent: '#3b82f6', accentText: '#93c5fd', accentFill: '#2563eb', accentFillHover: '#1d4ed8', onAccent: '#ffffff' },
    light: { accent: '#3b82f6', accentText: '#1d4ed8', accentFill: '#2563eb', accentFillHover: '#1d4ed8', onAccent: '#ffffff' }
  },
  teal: {
    dark: { accent: '#14b8a6', accentText: '#5eead4', accentFill: '#0f766e', accentFillHover: '#115e59', onAccent: '#ffffff' },
    light: { accent: '#14b8a6', accentText: '#0f766e', accentFill: '#0f766e', accentFillHover: '#115e59', onAccent: '#ffffff' }
  },
  amber: {
    dark: { accent: '#f59e0b', accentText: '#fcd34d', accentFill: '#f59e0b', accentFillHover: '#d97706', onAccent: '#1c1403' },
    light: { accent: '#f59e0b', accentText: '#b45309', accentFill: '#f59e0b', accentFillHover: '#d97706', onAccent: '#1c1403' }
  },
  rose: {
    dark: { accent: '#f43f5e', accentText: '#fda4af', accentFill: '#e11d48', accentFillHover: '#be123c', onAccent: '#ffffff' },
    light: { accent: '#f43f5e', accentText: '#be123c', accentFill: '#e11d48', accentFillHover: '#be123c', onAccent: '#ffffff' }
  }
}

/** A theme with an accent laid over it (`theme` keeps its own). */
export function withAccent(t: ThemeFile, accent: AccentName | 'theme'): ThemeFile {
  if (accent === 'theme') return t
  const a = ACCENT_PRESETS[accent][t.mode]
  // The bubble is tinted by the accent: mixed again from the new one.
  const { userBubble: _bubble, ...colors } = t.colors
  return {
    ...t,
    colors: { ...colors, ...a },
    // The terminal cursor and selection follow the accent too.
    terminal: {
      ...t.terminal,
      cursor: a.accentText,
      selection: `${a.accent}${t.mode === 'dark' ? '61' : '38'}`
    }
  }
}

// ---- Theme → CSS variables -------------------------------------------------------------

/** Status colors a theme file may leave out, taken from the default theme of its mode. */
const BASE_STATUS: Record<ThemeName, Record<'ok' | 'warn' | 'err' | 'info', string>> = {
  dark: { ok: '#4ade80', warn: '#fbbf24', err: '#fb7185', info: '#7dd3fc' },
  light: { ok: '#15803d', warn: '#a16207', err: '#be123c', info: '#0369a1' }
}

/**
 * Every CSS variable a theme sets. Colors the file leaves out are mixed from the ones it
 * gives (bg, text, accent), so a three-color theme still looks finished.
 */
export function themeVars(t: ThemeFile): Record<string, string> {
  const dark = t.mode === 'dark'
  const mix = (a: string, pct: number, b: string): string =>
    `color-mix(in srgb, ${a} ${pct}%, ${b})`
  const derived: Record<ThemeColorName, string> = {
    bg: t.colors.bg,
    text: t.colors.text,
    accent: t.colors.accent,
    sidebar: mix('var(--bg)', dark ? 88 : 97, dark ? '#000' : 'var(--tx)'),
    panel: mix('var(--bg)', 95, 'var(--tx)'),
    raised: mix('var(--bg)', 90, 'var(--tx)'),
    line: mix('var(--bg)', 89, 'var(--tx)'),
    lineStrong: mix('var(--bg)', 80, 'var(--tx)'),
    muted: mix('var(--tx)', 76, 'var(--bg)'),
    faint: mix('var(--tx)', 56, 'var(--bg)'),
    accentText: mix('var(--acc)', dark ? 65 : 78, dark ? '#fff' : '#000'),
    accentFill: 'var(--acc)',
    accentFillHover: mix('var(--acc)', 85, '#000'),
    onAccent: '#ffffff',
    terminal: 'var(--bg)',
    ...BASE_STATUS[t.mode],
    selection: mix('var(--bg)', 90, 'var(--tx)'),
    hover: mix('var(--bg)', 95, 'var(--tx)'),
    frame: mix('var(--bg2)', dark ? 78 : 93, '#000'),
    userBubble: mix('var(--acc)', 12, 'var(--raise)'),
    codeBlock: mix('var(--bg2)', 75, 'var(--bg)'),
    diffAdd: mix('var(--ok)', 10, 'transparent'),
    diffDel: mix('var(--err)', 10, 'transparent')
  }
  const vars: Record<string, string> = {}
  for (const [name, cssVar] of Object.entries(THEME_COLOR_VARS))
    vars[cssVar] = t.colors[name as ThemeColorName] ?? derived[name as ThemeColorName]
  // The rest of tokens.css follows from those.
  Object.assign(vars, {
    '--selr': 'var(--line2)',
    '--hover-line': mix('var(--fa)', 70, 'var(--bg)'),
    '--scrim': dark ? 'rgba(0, 0, 0, 0.55)' : 'rgba(0, 0, 0, 0.25)',
    '--banner-bg': mix('var(--warn)', 9, 'var(--bg)'),
    '--banner-line': mix('var(--warn)', 45, 'transparent'),
    '--banner-title': mix('var(--warn)', 65, 'var(--tx)'),
    '--logo-line': mix('var(--fa)', 75, 'var(--bg)'),
    '--empty-line': 'var(--line2)',
    '--mini-hover': mix('var(--acc)', 45, 'var(--bg)'),
    '--solid': 'var(--tx)',
    '--solid-h': mix('var(--tx)', 80, dark ? '#fff' : '#000'),
    '--on-solid': 'var(--bg2)'
  })
  Object.assign(vars, styleVars(t))
  return vars
}

const SHADOWS: Record<
  (typeof THEME_DEPTH)[number],
  Record<ThemeName, [card: string, pop: string]>
> = {
  flat: {
    dark: ['none', '0 0 0 1px var(--line2)'],
    light: ['none', '0 0 0 1px var(--line2)']
  },
  soft: {
    dark: [
      '0 6px 24px -14px rgba(0, 0, 0, 0.55)',
      '0 16px 40px -12px rgba(0, 0, 0, 0.45), 0 0 0 1px var(--line2)'
    ],
    light: [
      '0 4px 18px -12px rgba(0, 0, 0, 0.25)',
      '0 16px 40px -12px rgba(0, 0, 0, 0.18), 0 0 0 1px var(--line2)'
    ]
  },
  deep: {
    dark: [
      '0 14px 36px -12px rgba(0, 0, 0, 0.75)',
      '0 24px 56px -12px rgba(0, 0, 0, 0.6), 0 0 0 1px var(--line2)'
    ],
    light: [
      '0 10px 30px -12px rgba(0, 0, 0, 0.32)',
      '0 22px 50px -14px rgba(0, 0, 0, 0.28), 0 0 0 1px var(--line2)'
    ]
  }
}

/** A theme's style as CSS variables (motion is the `data-motion` attribute, see App). */
export function styleVars(t: ThemeFile): Record<string, string> {
  const s = t.style ?? {}
  const [card, pop] = SHADOWS[s.depth ?? 'soft'][t.mode]
  return {
    '--font-ui': UI_FONTS[s.font ?? 'Geist'],
    '--font-mono': MONO_FONTS[s.monoFont ?? 'JetBrains Mono'],
    '--chat-size': `${s.chatTextSize ?? 14.5}px`,
    '--rs': String(THEME_RADIUS[s.radius ?? 'medium']),
    '--bw': THEME_BORDER[s.border ?? 'thin'],
    '--dens': String(THEME_DENSITY[s.density ?? 'comfortable']),
    '--shadow-card': card,
    '--shadow-pop': pop,
    '--frame-img': s.frameGradient
      ? `radial-gradient(120% 80% at 0% 0%, color-mix(in srgb, var(--acc) ${t.mode === 'dark' ? 10 : 7}%, transparent), transparent 60%)`
      : 'none'
  }
}

/** How long motion takes, as a factor on every duration. */
export const MOTION_TIME = { on: '1', faster: '0.5' } as const

/**
 * Variables only an Appearance option sets: without it the stylesheet's own fallback applies
 * (`var(--code-size, 12.5px)`), so the app removes them when the option goes back to default.
 */
export const OPTION_ONLY_VARS = ['--font-code', '--code-size'] as const

/** The Appearance options that replace the theme's own style ('theme' leaves it alone). */
export function styleOverrides(
  p: Pick<
    Prefs,
    'uiFont' | 'uiDensity' | 'uiCorners' | 'chatTextSize' | 'codeFont' | 'codeTextSize'
  >
): Record<string, string> {
  return {
    ...(p.uiFont === 'theme' ? {} : { '--font-ui': UI_FONTS[p.uiFont] }),
    ...(p.uiDensity === 'theme' ? {} : { '--dens': String(THEME_DENSITY[p.uiDensity]) }),
    ...(p.uiCorners === 'theme' ? {} : { '--rs': String(THEME_RADIUS[p.uiCorners]) }),
    ...(p.chatTextSize ? { '--chat-size': `${p.chatTextSize}px` } : {}),
    // Code in chats: code blocks, inline code and the steps' commands and diffs.
    ...(p.codeFont === 'theme' ? {} : { '--font-code': MONO_FONTS[p.codeFont] }),
    ...(p.codeTextSize ? { '--code-size': `${p.codeTextSize}px` } : {})
  }
}

/** The colors Appearance → Contrast moves, and how much of the move each one takes. */
const CONTRAST_VARS: readonly [string, number][] = [
  ['--mu', 1],
  ['--fa', 1],
  ['--line', 0.5],
  ['--line2', 0.5]
]

/**
 * Appearance → Contrast (`contrast`, percent): muted and faint text and the lines, mixed toward
 * the text color above 100 and toward the background below it, from the theme's own values in
 * `vars`. 100 changes nothing. Lines move half as far, so they stay lines.
 */
export function contrastVars(
  vars: Readonly<Record<string, string>>,
  contrast: number
): Record<string, string> {
  if (contrast === 100) return {}
  const toward = contrast > 100 ? 'var(--tx)' : 'var(--bg)'
  const k = Math.min(1, Math.abs(contrast - 100) / 100)
  const out: Record<string, string> = {}
  for (const [name, share] of CONTRAST_VARS) {
    const own = vars[name]
    if (!own) continue
    out[name] = `color-mix(in srgb, ${toward} ${Math.round(k * share * 100)}%, ${own})`
  }
  return out
}

/** `#rrggbb[aa]` → `rgba(…)`; xterm and color math want one form. */
export function hexToRgba(hex: string, a?: number): string {
  const n = parseInt(hex.slice(1, 7), 16)
  const own = hex.length === 9 ? parseInt(hex.slice(7), 16) / 255 : 1
  const al = Math.round((a ?? own) * 1000) / 1000
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${al})`
}

/** The terminal colors for a theme: its own, then ones made from its app colors. */
export function themeTerminal(t: ThemeFile): Required<ThemeTerminalColors> {
  const base = BUILT_IN_THEMES.find((x) => x.id === DEFAULT_THEME_ID[t.mode])!.terminal!
  const c = t.colors
  const status = { ...BASE_STATUS[t.mode], ...c }
  const bg = t.terminal?.background ?? c.terminal ?? c.bg
  return {
    ...(base as Required<ThemeTerminalColors>),
    // A theme that names its status colors gets them in the terminal too.
    red: status.err,
    green: status.ok,
    yellow: status.warn,
    cyan: status.info,
    magenta: c.accentText ?? c.accent,
    background: bg,
    foreground: c.text,
    cursor: c.accentText ?? c.accent,
    selection: `${c.accent.slice(0, 7)}${t.mode === 'dark' ? '61' : '38'}`,
    ...t.terminal
  }
}

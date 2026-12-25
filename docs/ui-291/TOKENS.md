# Design tokens for #291 (proposed with the mockup, `index.html`)

One set, used by every screen. Colours come from the theme file with today's formulas
(`crates/themes/src/theme.rs`, `contrast.rs`); the rest is new. The mockup computes them the same way,
so every built-in theme can be tried in it.

## Space, text, radius, time

| Token | Value | For |
|---|---|---|
| `s1`–`s7` | 2, 4, 8, 12, 16, 24, 32 px | gaps and padding; nothing in between |
| `row`, `row2` | 28, 44 px × density | one-line and two-line rows |
| `ctl`, `ctl-l` | 28, 32 px × density | buttons and fields |
| `bar`, `stat`, `rail` | 40, 24, 44 px | tab bar, status line, icon rail (30px buttons) |
| icons | 16, 14, 12 px | what stands before a name and buttons; small buttons; chevrons and details |
| `t-meta`, `t-ui`, `t-body`, `t-title`, `t-page` | 12, 13, 14, 16, 20 px | five text sizes; three weights |
| `t-code` | 13 px, or the Code text size | code, diffs, paths |
| `r1`, `r2`, `r3` | 4, 6, 10 px × corners | controls, rows and menus, panels and dialogs |
| `fast`, `mid`, `slow` | 120, 160, 200 ms × animations | hover, folds and tabs, panels and dialogs |
| `ease` | cubic-bezier(.2, 0, 0, 1) | everything that moves: position and opacity only |
| `lane` | 720 px, 960 px, full | the chat's text column |

## Colour

| Group | Tokens | From the theme file; without it |
|---|---|---|
| Surfaces | `frame`, `bg`, `panel`, `raised`, `code-bg`, `bubble` | `sidebar`, `bg`, `panel`, `raised`, `codeBlock`, `userBubble`; else mixed from `bg` and `text` as today |
| Lines | `line`, `line2` | `line`, `lineStrong`; else 11% and 20% of `text` in `bg` |
| Text | `tx`, `mu`, `fa`, `off` | `text`, `muted`, `faint`; `off` (disabled) is 42% of `text` |
| Fills | `fill`, `fill2`, `press`, `hover`, `selection` | `hover`, `selection`; the others are 6, 10.5 and 15% of `text` |
| Primary | `solid`, `solid-h`, `solid-p`, `on-solid` | `text` on `sidebar`: neutral, never the accent |
| State | `ok`, `warn`, `err`, `ok-dim`, `ok-lit` | `ok`, `warn`, `err`; else the mode's defaults |
| Accent | `accent-text`, `accent-fill`, `ring`, `focus-line` | `accentText`, `accentFill`; links, switches and focus only |
| Code | `add-bg`, `del-bg`, `dadd`, `ddel`, `c-kw`, `c-str`, `c-num`, `c-fn` | `diffAdd`, `diffDel`, the terminal's ANSI colours |

Every text colour is lifted until it has 4.5:1 on each surface it is drawn on (rings 3:1). A community
or user theme needs no change: a missing token gets the default above.

## Appearance options

| Option | With the tokens |
|---|---|
| Density, Corners, Animations | scale `row`/`ctl`, `r1`–`r3`, `fast`–`slow` (0 when the system asks for less motion) |
| Interface font, Code font, Code text size | start working |
| Chat width | sets `lane` |
| Contrast | moves `mu`, `fa` and the lines towards or away from the text |
| Sidebar: List, Cards, Compact | gone since 2026-12-25: always Cards |

## Goes

Fixed pixel sizes and colours inside views, per-screen copies of button, field, tab, row, menu and
dialog, and the frame gradient (`frameGradient` in a theme file is read and ignored).

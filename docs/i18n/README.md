# Interface languages (#287)

English is written in the code and is the key: `t!("Search accounts")`. The crate
`app-rs/crates/i18n` has the macros, the language list, plurals, dates and numbers. Texts are in
`app-rs/crates/i18n/locales/<area>/<language>.json`; `en.json` there lists each English text with
a note for the translator. A text nobody translated shows in English.

| Code | Name | Letters | State |
|---|---|---|---|
| `en` | English | bundled | source |
| `km` | ខ្មែរ | bundled (Noto Sans Khmer inside Geist) | Beta |
| `pt-BR` | Português (Brasil) | bundled | Beta |
| `id` | Bahasa Indonesia | bundled | Beta |
| `vi` | Tiếng Việt | bundled (Geist's own) | Beta |
| `es`, `fr`, `de` | Español, Français, Deutsch | bundled | Beta |
| `ja` | 日本語 | the system's, else a 9.2 MB download | Beta |
| `ko` | 한국어 | the system's, else a 9.5 MB download | Beta |
| `zh-CN` | 简体中文 | the system's, else a 16.9 MB download | Beta |

`FULL` in `crates/i18n/tests/catalog.rs` (`km`, `pt-BR`, `id`) must have every text: the test
`every_full_language_has_every_text_and_all_keep_the_placeholders` fails when one lacks a text. The
other seven have 133 texts (settings and the most used words); the rest shows in English there.

A system in any other language, Thai and Traditional Chinese included, gets English.

## In the code

| Write | For |
|---|---|
| `t!("Unpin {path}", path = p)` | a text; `&'static str` without values, else `String` |
| `tn!(n, "{n} account", "{n} accounts")` | a count; `{n}` is filled in and grouped |
| `tc!("button", "Open")` | an English word with two meanings; key `Open @button` |
| `t_rich!("Continue as {name}?", name = n)` | also where each value is, to style it |
| `mark!("Ask each time")`, then `tr(text)` | const tables: listed here, looked up when drawn; `mark!("state", "Open")` for two meanings |
| `num(n)`, `decimal(x, 1)`, `percent(n)` | numbers |
| `time(&t, clock)`, `day`, `date`, `long_date`, `day_time`, `weekday` | dates; `Clock::parse(pref)` |
| `crate::lang::placeholder(&input, t!("…"), window, cx)` | a text box's grey text, in `render`; takes a `String` too |
| `crate::lang::line_height(1.45)` | text of several lines: Khmer needs more |
| `crate::lang::fallbacks(div, cx)` | the outermost element of a window (Japanese, Korean, Chinese letters) |

- Whole sentences only: never join translated pieces, never build one from `if` parts.
- In a text with values write ’ and … themselves, never `\u{2019}`: the braces would read as a value.
  Never write ` | ` in a text without a count: it separates the two forms.
- The library crates use the same macros (`wraithgrid-i18n` is their dependency) for what a person
  reads. Take a fixed width from the longest translation, not from the English.
- Look the text up when it is drawn. A `String` kept in a view stays in the old language.
- Never translate, or compare with, a text used as an id, a config value or a match arm.
- What agents read stays English: prompts, the handoff, project memory, race and review requests.
  So do commands, CLI output, logs, names (Wraithgrid, Claude, Codex, plan names) and
  `wraithgrid` command-line answers, comments posted to GitHub, a team's board and orders, bot
  replies, tool names, release notes, model descriptions from a CLI, and the details a theme's or
  plugin's author reads in an error.
- Take the scan's guess off the list with `// i18n: no` at the end of the line. In a file whose
  const tables are drawn with `tr`, a line `// i18n: tables` leaves out the texts that are in
  `en.json` already; anywhere else a bare text is listed even when another file uses it.

## The tool

From `app-rs/`, `cargo run -q -p wraithgrid-i18n -- …`:

- `list [--counts] [path…]`: string literals that look like interface text and aren't translated
- `add <area> <path…>`: puts the texts those files use into `locales/<area>/en.json`
- `todo <language> [area]`: what a language lacks, as JSON with the notes

`cargo test -p wraithgrid-i18n` fails when a language lacks a text or a plural form, a `{name}`
differs from the English, a text has no note, or a listed text is no longer in the code.

## Translating

1. Read the language's file here: its style and its terms. One word is used everywhere.
2. Look at the screen the texts are on, and at each note. Translate the sentence's meaning.
3. Keep it as short as the English where the note says so; look at it in the app at 420px and
   150% zoom.
4. A new term goes into the glossary first.

## Reviewing a language

A fluent speaker uses the app in the language, corrects the files, and reads every screen. Then
the language comes out of `Lang::beta` (`crates/i18n/src/lang.rs`), and this table and its
glossary say who reviewed it and when. Until then Settings marks it Beta.

## Fonts

`scripts/build-ui-fonts.py` builds the bundled fonts from pinned sources. Khmer is merged into
Geist instead of set as a fallback, because GPUI measures lines letter by letter in the first
font. The downloads (`crates/core/src/ui_fonts.rs`) come from a fixed address, are checked by
SHA-256 and kept in `<userData>/fonts`; only choosing the language, or the button beside it,
starts one, and the interface stays English until it is done.

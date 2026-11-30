import fs from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
import { DEFAULT_PREFS, PREFS, parsePrefs } from '@shared/prefs'
import { defaultConfig, parseConfig } from '@shared/schema'

describe('settings options (#174)', () => {
  it('keeps allowed values and defaults the rest', () => {
    const p = parsePrefs({
      paneStyle: 'cards',
      warnAt: 81,
      statusBar: 'yes',
      termLineHeight: 120,
      quietFrom: 'much too long',
      other: 1
    })
    expect(p).toMatchObject({
      paneStyle: 'cards',
      warnAt: 80,
      statusBar: false,
      termLineHeight: 120
    })
    expect(p.quietFrom).toBe('22:00')
    expect(p).not.toHaveProperty('other')
    for (const bad of [undefined, null, 3, [], 'x']) expect(parsePrefs(bad)).toEqual(DEFAULT_PREFS)
  })

  it('a config without them, or with nonsense, still loads', () => {
    const c = JSON.parse(JSON.stringify(defaultConfig()))
    for (const prefs of [undefined, 'x', { paneStyle: 9 }]) {
      c.settings.prefs = prefs
      const r = parseConfig(c)
      expect(r.ok && r.config.settings.prefs).toEqual(DEFAULT_PREFS)
    }
  })

  it('app-rs has the same table', () => {
    const rust = fs.readFileSync(
      path.resolve(__dirname, '../../app-rs/crates/core/src/prefs.rs'),
      'utf8'
    )
    const rows = Object.fromEntries(
      [...rust.matchAll(/^ {4}\("(\w+)", (.+)\),$/gm)].map((m) => [m[1], m[2]])
    )
    const q = (s: string): string => `"${s}"`
    const want = Object.fromEntries(
      Object.entries(PREFS).map(([k, p]) => [
        k,
        p.kind === 'bool'
          ? `Bool(${p.def})`
          : p.kind === 'one'
            ? `One(&[${p.of.map(q).join(', ')}])`
            : p.kind === 'num'
              ? `Num(${p.def}, &[${p.of.join(', ')}])`
              : p.kind === 'int'
                ? `Int(${p.min}, ${p.max}, ${p.def})`
                : `Text(${p.max}, ${q(p.def)})`
      ])
    )
    expect(rows).toEqual(want)
  })
})

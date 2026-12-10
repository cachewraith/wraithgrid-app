import { describe, expect, it } from 'vitest'
import { contrastIssues, contrastRatio, passingColor } from '@shared/contrast'
import { BUILT_IN_THEMES } from '@shared/themes'

describe('contrast (#24 theme editor)', () => {
  it('measures WCAG ratios', () => {
    expect(contrastRatio('#000000', '#ffffff')).toBeCloseTo(21, 0)
    expect(contrastRatio('#ffffff', '#ffffff')).toBeCloseTo(1, 5)
    expect(contrastRatio('#767676', '#ffffff')).toBeGreaterThanOrEqual(4.5)
  })

  it('finds a nearby color that passes', () => {
    const fix = passingColor('#7a6f64', '#1f1b18', 4.5)
    expect(contrastRatio(fix, '#1f1b18')).toBeGreaterThanOrEqual(4.5)
    expect(
      contrastRatio(passingColor('#cccccc', '#ffffff', 4.5), '#ffffff')
    ).toBeGreaterThanOrEqual(4.5)
  })

  it('flags only the theme’s own pairs that fall short, with a fix', () => {
    const t = {
      name: 'x',
      mode: 'dark' as const,
      colors: { bg: '#1f1b18', text: '#f0e9e1', accent: '#d97757', faint: '#3a332d' }
    }
    const issues = contrastIssues(t)
    expect(issues.map((i) => i.fg)).toEqual(['faint'])
    expect(contrastRatio(issues[0]!.fix, '#1f1b18')).toBeGreaterThanOrEqual(4.5)
  })

  it('the #175 themes and Carbon pass every check', () => {
    const own = BUILT_IN_THEMES.filter((t) => t.id.startsWith('wg-') || t.id.startsWith('carbon'))
    expect(own).toHaveLength(8)
    for (const t of own) expect(contrastIssues(t), t.id).toEqual([])
  })

  it('flags faint hints that fall short on menus and dialogs', () => {
    const t = {
      name: 'x',
      mode: 'light' as const,
      colors: {
        bg: '#ffffff',
        text: '#111111',
        accent: '#1f4fd6',
        faint: '#71717a',
        raised: '#e4e4e7'
      }
    }
    expect(contrastIssues(t).map((i) => [i.fg, i.bg])).toEqual([['faint', 'raised']])
  })

  it('Carbon keeps hints and status words readable on a selected sidebar row', () => {
    // lane.css: a selected row is the text color at 11% over the sidebar.
    const over = (fg: string, pct: number, bg: string): string => {
      const c = (h: string, i: number): number => parseInt(h.slice(1 + i * 2, 3 + i * 2), 16)
      const v = [0, 1, 2].map((i) => Math.round(c(fg, i) * pct + c(bg, i) * (1 - pct)))
      return `#${v.map((x) => x.toString(16).padStart(2, '0')).join('')}`
    }
    for (const t of BUILT_IN_THEMES.filter((x) => x.id.startsWith('carbon'))) {
      const c = t.colors as Record<string, string>
      const row = over(c.text!, 0.11, c.sidebar!)
      for (const k of ['faint', 'ok', 'warn', 'err'])
        expect(contrastRatio(c[k]!, row), `${t.id} ${k}`).toBeGreaterThanOrEqual(4.5)
    }
  })

  it('the built-ins pass for body text', () => {
    for (const t of BUILT_IN_THEMES)
      expect(
        contrastIssues(t).filter((i) => i.fg === 'text'),
        t.id
      ).toEqual([])
  })
})

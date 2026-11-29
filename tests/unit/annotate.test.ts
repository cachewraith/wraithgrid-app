// Preview annotations (#171): the page's messages are checked, markers stay on the image and
// the chat gets one readable block per note.
import { describe, expect, it } from 'vitest'
import {
  annotationReport,
  elementTag,
  markerSpots,
  parsePickerMessage,
  PICKER_CONSOLE_PREFIX,
  pickerConsoleMessage,
  type Annotation,
  type PickedElement
} from '@shared/annotate'
import { previewCaptureFrameArgs } from '@shared/ipc-contract'
import { previewReport } from '@shared/preview'

const el = (over: Partial<PickedElement> = {}): PickedElement => ({
  selector: 'button.btn.primary',
  tag: 'button',
  id: '',
  classes: ['btn', 'primary'],
  text: 'Buy now',
  rect: { x: 120.4, y: 340, width: 96, height: 32 },
  styles: { 'font-size': '14px', color: 'rgb(255, 255, 255)', padding: '6px 12px' },
  source: 'src/Plans.tsx:12:5 in <Plans>',
  ...over
})

describe('picker messages', () => {
  it('takes what the picker sends', () => {
    const pick = { type: 'pick', key: 'a1-x', el: el(), viewport: { width: 1024, height: 640 } }
    expect(parsePickerMessage(pick)).toEqual(pick)
    const frame = {
      type: 'frame',
      viewport: { width: 1024, height: 640 },
      hover: { rect: { x: 0, y: 0, width: 10, height: 10 }, label: 'a  10×10' },
      rects: { 'a1-x': { x: 1, y: 2, width: 3, height: 4 }, 'a2-y': null }
    }
    expect(parsePickerMessage(frame)).toEqual(frame)
    expect(parsePickerMessage({ type: 'hello' })).toEqual({ type: 'hello' })
  })

  it('refuses anything else and caps what the page can make long', () => {
    for (const bad of [
      null,
      'pick',
      { type: 'eval', code: 'x' },
      { type: 'pick', key: 'bad key!', el: el(), viewport: { width: 1, height: 1 } },
      { type: 'pick', key: 'k', el: { ...el(), selector: '' }, viewport: { width: 1, height: 1 } },
      {
        type: 'pick',
        key: 'k',
        el: el({ rect: { x: NaN, y: 0, width: 1, height: 1 } }),
        viewport: { width: 1, height: 1 }
      },
      { type: 'frame', viewport: { width: 0, height: 1 }, hover: null, rects: {} }
    ])
      expect(parsePickerMessage(bad), JSON.stringify(bad)).toBeNull()
    const long = parsePickerMessage({
      type: 'pick',
      key: 'k',
      el: el({ text: 'x'.repeat(5000), classes: Array.from({ length: 40 }, (_, i) => `c${i}`) }),
      viewport: { width: 1, height: 1 }
    })
    expect(long?.type === 'pick' && long.el.text.length).toBe(200)
    expect(long?.type === 'pick' && long.el.classes.length).toBe(12)
  })

  it('reads the picker’s console lines (Electron) and nothing else', () => {
    const line = PICKER_CONSOLE_PREFIX + JSON.stringify({ type: 'started' })
    expect(pickerConsoleMessage(line)).toEqual({ type: 'started' })
    expect(pickerConsoleMessage('{"type":"started"}')).toBeNull()
    expect(pickerConsoleMessage(PICKER_CONSOLE_PREFIX + '{nope')).toBeNull()
  })
})

describe('markerSpots', () => {
  it('scales boxes and keeps badges inside the image', () => {
    const spots = markerSpots(
      [
        { n: 1, rect: { x: 100, y: 50, width: 40, height: 20 } },
        { n: 2, rect: { x: 0, y: 0, width: 30, height: 30 } },
        { n: 3, rect: null },
        { n: 4, rect: { x: 5000, y: 0, width: 10, height: 10 } }
      ],
      2,
      { width: 800, height: 600 },
      12
    )
    expect(spots.map((s) => s.n)).toEqual([1, 2])
    expect(spots[0]).toEqual({
      n: 1,
      box: { x: 200, y: 100, width: 80, height: 40 },
      cx: 200,
      cy: 100
    })
    expect([spots[1]!.cx, spots[1]!.cy]).toEqual([13, 13])
  })
})

describe('annotationReport', () => {
  const notes: Annotation[] = [
    { key: 'a', comment: 'Make this bigger\nand blue', el: el() },
    {
      key: 'b',
      comment: '',
      el: el({
        selector: 'section:nth-of-type(2) > h2.title',
        tag: 'h2',
        id: 'help',
        classes: ['title'],
        text: 'Help\n  "quoted"',
        styles: {},
        source: null
      })
    }
  ]

  it('has one numbered block per note, then the page’s problems', () => {
    const r = annotationReport({
      url: 'http://127.0.0.1:5173/annotate?x=1',
      viewport: { width: 1024, height: 640 },
      annotations: notes,
      errors: ['BOOM'],
      failed: [{ method: 'GET', url: 'http://127.0.0.1:5173/missing.png', result: '404' }],
      shot: true
    })
    expect(r.label).toBe('Preview /annotate?x=1 · 2 notes · 1 console error · 1 failed request')
    expect(r.text).toBe(
      [
        'Annotated preview of http://127.0.0.1:5173/annotate?x=1 (viewport 1024×640): 2 notes, numbered as in the screenshot.',
        '',
        '1. Make this bigger',
        '   and blue',
        '   Element: <button class="btn primary">',
        '   Selector: button.btn.primary',
        '   Text: "Buy now"',
        '   Box: x 120, y 340, 96×32 (CSS px in the viewport)',
        '   Styles: font-size 14px; color rgb(255, 255, 255); padding 6px 12px',
        '   Source: src/Plans.tsx:12:5 in <Plans>',
        '',
        '2. (no comment)',
        '   Element: <h2 id="help" class="title">',
        '   Selector: section:nth-of-type(2) > h2.title',
        '   Text: "Help \\"quoted\\""',
        '   Box: x 120, y 340, 96×32 (CSS px in the viewport)',
        '',
        'Console errors:',
        '  BOOM',
        'Failed requests:',
        '  GET /missing.png → 404'
      ].join('\n')
    )
  })

  it('says when there is no screenshot', () => {
    const r = annotationReport({
      url: 'nope',
      viewport: null,
      annotations: [notes[0]!],
      errors: [],
      failed: [],
      shot: false
    })
    expect(r.text.split('\n')[0]).toBe('Annotated preview of nope: 1 note (no screenshot).')
    expect(r.text).toContain('Console errors: none\nFailed requests: none')
  })

  it('keeps page text from forging lines or tags', () => {
    expect(elementTag({ tag: 'div><script', id: 'a"\nb', classes: [] })).toBe(
      '<divscript id="a\\" b">'
    )
  })

  it('leaves the plain preview report as it was', () => {
    const r = previewReport({ url: 'http://localhost:3000/', size: null, errors: [], failed: [] })
    expect(r.text).toBe(
      'Preview of http://localhost:3000/\nConsole errors: none\nFailed requests: none'
    )
  })
})

describe('preview:captureFrame args', () => {
  it('takes a box in the window and refuses others', () => {
    const ok = { x: 0, y: 36.5, width: 900, height: 600, viewportWidth: 1440 }
    expect(previewCaptureFrameArgs.parse(ok)).toEqual(ok)
    for (const bad of [
      { ...ok, x: -1 },
      { ...ok, width: 0 },
      { ...ok, viewportWidth: 0 },
      { ...ok, height: 1e9 },
      { ...ok, y: Infinity },
      { x: 0, y: 0 }
    ])
      expect(previewCaptureFrameArgs.safeParse(bad).success, JSON.stringify(bad)).toBe(false)
  })
})

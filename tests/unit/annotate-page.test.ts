// Preview annotations (#171): the in-page picker on a fixture page (happy-dom). Selectors must
// name the clicked element and nothing else; the injected script must stand alone.
// Type-checked by tsconfig.web.json (DOM types), not the node project.
import { Window } from 'happy-dom'
import { afterEach, describe, expect, it } from 'vitest'
import {
  annDescribe,
  annFind,
  annSelector,
  annSource,
  annStable,
  pickerInjection,
  pickerSource
} from '../../src/renderer/lib/annotate-page'
import {
  PICKER_CONSOLE_PREFIX,
  parsePickerMessage,
  pickerConsoleMessage,
  type PickerMessage
} from '@shared/annotate'

const PAGE = `
<header id="top"><nav><a href="/">Home</a><a href="/two" id="two">Two</a></nav></header>
<main>
  <section class="card">
    <h2 class="title">Plans</h2>
    <button class="btn primary">Buy now</button>
    <button class="btn">Later</button>
  </section>
  <section class="card css-1x2y3z4">
    <h2 class="title">Help</h2>
    <p>First <b>bold</b></p>
    <p>Second <b>bold</b></p>
    <button class="btn">Ask</button>
    <input name="email" placeholder="you@example.com" value="secret@x.com">
    <div data-testid="promo"><span>Promo</span></div>
  </section>
  <ul><li>one</li><li>two</li><li>three</li></ul>
  <div id=":r1:"><span class="Button_label__a1B2c">gen</span></div>
  <div><div><span>deep</span></div></div><div><div><span>deep</span></div></div>
</main>`

let win: Window
const page = (html = PAGE) => {
  win = new Window({ url: 'http://localhost:5173/' })
  win.document.body.innerHTML = html
  return win.document as unknown as Document
}
afterEach(() => win?.close())

describe('annSelector', () => {
  it('names every element of the fixture page alone', () => {
    const doc = page()
    const all = Array.from(doc.body.querySelectorAll('*'))
    expect(all.length).toBeGreaterThan(25)
    for (const el of all) {
      const sel = annSelector(el)
      const found = doc.querySelectorAll(sel)
      expect(found.length, sel).toBe(1)
      expect(found[0], sel).toBe(el)
      expect(annFind(doc, sel)).toBe(el)
    }
  })

  it('prefers short, stable names', () => {
    const doc = page()
    const q = (s: string) => doc.querySelector(s)!
    expect(annSelector(q('#two'))).toBe('#two')
    expect(annSelector(q('button.primary'))).toBe('button.btn.primary')
    expect(annSelector(q('[data-testid="promo"]'))).toBe('div[data-testid="promo"]')
    expect(annSelector(q('input'))).toBe('input[name="email"]')
    expect(annSelector(q('li:nth-child(2)'))).toBe('li:nth-of-type(2)')
    expect(annSelector(q('nav a'))).toBe('a:nth-of-type(1)')
    expect(annSelector(q('p + p > b'))).toBe('p:nth-of-type(2) > b')
  })

  it('skips generated ids and classes', () => {
    const doc = page()
    const sel = annSelector(doc.querySelector('.Button_label__a1B2c')!)
    expect(sel).not.toContain(':r1:')
    expect(sel).not.toContain('Button_label')
    expect(doc.querySelector(sel)!.textContent).toBe('gen')
    expect(annSelector(doc.querySelectorAll('section')[1]!)).not.toContain('css-1x2y3z4')
    expect(annStable('btn-primary')).toBe(true)
    expect(annStable('css-1x2y3z4')).toBe(false)
    expect(annStable('ember1234')).toBe(false)
    expect(annStable(':r1:')).toBe(false)
  })

  it('steps into shadow roots', () => {
    const doc = page('<div id="host"></div>')
    const host = doc.getElementById('host')!
    const root = host.attachShadow({ mode: 'open' })
    root.innerHTML = '<p>a</p><p class="x">b</p>'
    const el = root.querySelector('.x')!
    const sel = annSelector(el)
    expect(sel).toBe('#host >>> p.x')
    expect(annFind(doc, sel)).toBe(el)
  })
})

describe('annDescribe', () => {
  it('reads tag, classes, text, box and styles; never a field value', () => {
    const doc = page()
    const btn = doc.querySelector('button.primary') as HTMLElement
    btn.style.padding = '6px 12px'
    btn.style.margin = '0px'
    btn.style.color = 'rgb(255, 255, 255)'
    const d = annDescribe(btn)
    expect(d).toMatchObject({
      selector: 'button.btn.primary',
      tag: 'button',
      id: '',
      classes: ['btn', 'primary'],
      text: 'Buy now'
    })
    expect(d.rect).toEqual(expect.objectContaining({ x: expect.any(Number) }))
    expect(d.styles.padding).toBe('6px 12px')
    expect(d.styles.margin).toBe('0px')
    expect(d.styles.color).toBe('rgb(255, 255, 255)')
    const input = annDescribe(doc.querySelector('input')!)
    expect(input.text).toBe('you@example.com')
    expect(JSON.stringify(input)).not.toContain('secret@x.com')
  })

  it('finds React and Vue source hints', () => {
    const doc = page('<button>a</button><button>b</button><div><i>c</i></div>')
    const [a, b] = Array.from(doc.querySelectorAll('button'))
    function SaveButton() {}
    Object.assign(a!, {
      __reactFiber$x1: {
        type: 'button',
        _debugSource: { fileName: 'src/Save.tsx', lineNumber: 12, columnNumber: 5 },
        return: { type: SaveButton }
      }
    })
    expect(annSource(a!)).toBe('src/Save.tsx:12:5 in <SaveButton>')
    Object.assign(b!, {
      __reactFiber$x2: {
        type: 'button',
        _debugStack: {
          stack:
            'Error: react-stack-top-frame\n at jsxDEV (http://localhost:5173/node_modules/.vite/deps/react_jsx-dev-runtime.js?v=1:250:30)\n at App (http://localhost:5173/src/App.tsx?t=17:25:7)'
        },
        return: { type: function App() {} }
      }
    })
    expect(annSource(b!)).toBe(
      'src/App.tsx:25 (from the dev build, may be a few lines off) in <App>'
    )
    const div = doc.querySelector('div')!
    Object.assign(div, {
      __vueParentComponent: { type: { __file: '/p/src/Card.vue', __name: 'Card' } }
    })
    expect(annSource(doc.querySelector('i')!)).toBe('/p/src/Card.vue (<Card>)')
    expect(annSource(doc.createElement('span'))).toBeNull()
  })
})

describe('the injected picker', () => {
  // Runs the script as the page would, from its source text alone.
  const inject = (doc: Document) => {
    const msgs: PickerMessage[] = []
    const run = new Function('window', 'post', pickerSource()) as (
      w: unknown,
      post: (m: PickerMessage) => void
    ) => (cmd: unknown) => void
    const handle = run(win, (m) => msgs.push(JSON.parse(JSON.stringify(m)) as PickerMessage))
    return { msgs, handle, doc }
  }

  it('picks on click while started, and leaves clicks alone once stopped', () => {
    const { msgs, handle, doc } = inject(page())
    let clicks = 0
    const link = doc.getElementById('two')!
    link.addEventListener('click', () => clicks++)
    handle({ type: 'start' })
    expect(msgs.some((m) => m.type === 'started')).toBe(true)
    expect(doc.querySelector('style')?.textContent).toContain('crosshair')
    const opts = { bubbles: true, cancelable: true, composed: true, button: 0 }
    const W = win as unknown as { PointerEvent: typeof PointerEvent; MouseEvent: typeof MouseEvent }
    link.dispatchEvent(new W.PointerEvent('pointerdown', opts))
    const click = new W.MouseEvent('click', opts)
    link.dispatchEvent(click)
    expect(clicks).toBe(0)
    expect(click.defaultPrevented).toBe(true)
    const pick = msgs.find((m) => m.type === 'pick')
    expect(pick?.type === 'pick' && pick.el.selector).toBe('#two')

    handle({ type: 'stop' })
    expect(doc.querySelector('style')).toBeNull()
    const again = new W.MouseEvent('click', opts)
    link.dispatchEvent(again)
    expect(clicks).toBe(1)
    expect(again.defaultPrevented).toBe(false)
  })

  it('says when a frame is the pointer moving over the page, not a box changing', () => {
    const { msgs, handle, doc } = inject(page())
    handle({ type: 'start' })
    const W = win as unknown as { PointerEvent: typeof PointerEvent }
    const last = () => parsePickerMessage(msgs.filter((m) => m.type === 'frame').pop())
    const send = (type: string) =>
      doc
        .getElementById('two')!
        .dispatchEvent(new W.PointerEvent(type, { bubbles: true, composed: true }))
    send('pointermove')
    expect(last()).toMatchObject({ moved: true, hover: { label: expect.stringMatching(/#two/) } })
    handle({ type: 'track', items: [{ key: 'k1', selector: 'button.btn.primary' }] })
    expect(last()).toMatchObject({ hover: { label: expect.stringMatching(/#two/) } })
    expect(last()).not.toHaveProperty('moved')
    // Back onto the same element counts too; a layout shift's pointerover doesn't.
    send('pointermove')
    expect(last()).toHaveProperty('moved', true)
    handle({ type: 'measure' })
    send('pointerover')
    expect(last()).not.toHaveProperty('moved')
    handle({ type: 'stop' })
  })

  it('tracks notes by selector across a new document', () => {
    const { msgs, handle } = inject(page())
    handle({
      type: 'track',
      items: [
        { key: 'k1', selector: 'button.btn.primary' },
        { key: 'k2', selector: '#gone' }
      ]
    })
    const frame = msgs.filter((m) => m.type === 'frame').pop()
    expect(frame?.type === 'frame' && Object.keys(frame.rects)).toEqual(['k1', 'k2'])
    expect(frame?.type === 'frame' && frame.rects.k1).not.toBeNull()
    expect(frame?.type === 'frame' && frame.rects.k2).toBeNull()
  })

  it('wraps commands for Electron with console messages', () => {
    const js = pickerInjection({ type: 'start' }, PICKER_CONSOLE_PREFIX)
    page()
    const lines: string[] = []
    const w = win as unknown as { console: Console; eval: (s: string) => unknown }
    w.console.debug = (s: string) => void lines.push(s)
    w.eval(js)
    w.eval(pickerInjection({ type: 'measure' }, PICKER_CONSOLE_PREFIX))
    const got = lines.map(pickerConsoleMessage)
    expect(got.map((m) => m?.type)).toEqual(['started', 'frame', 'frame'])
  })
})

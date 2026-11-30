// Preview annotations (#171): the picker that runs inside the preview's page. It never draws:
// it reports what is under the pointer, what was clicked (selector, text, box, styles, source
// hint) and where the noted elements are now; the app draws the highlight, the markers and
// the comment boxes over the page. It is injected as source text (`pickerSource`), so every
// function here must stand alone: no imports, no module-level values, only each other by name.
// Electron runs it with executeJavaScript in the <webview>; Tauri's frame loader
// (desktop-rs/src/ipc/preview-frame.js) runs it in the <iframe>, and only on local pages.
import type { AnnotateRect, PickedElement, PickerCommand, PickerMessage } from '@shared/annotate'

/** CSS.escape, with a fallback for pages (and tests) without it. */
export function annEscape(s: string): string {
  if (typeof CSS !== 'undefined' && typeof CSS.escape === 'function') return CSS.escape(s)
  return s
    .replace(/[^\w-]/g, (c) => '\\' + c)
    .replace(/^(-?)(\d)/, (_m, d, n) => d + '\\3' + n + ' ')
}

/** An id or class a person wrote, not one a tool generated (hashes, counters, React's useId). */
export function annStable(name: string): boolean {
  if (!name || name.length > 40 || !/^[A-Za-z_][\w-]*$/.test(name)) return false
  if (/\d{3,}/.test(name)) return false
  if (/^(css|sc|jsx|svelte|emotion|chakra|mui|tw|ember|ng)-/i.test(name) && /\d/.test(name))
    return false
  // CSS modules: `Button_primary__a1B2c`.
  if (/__[A-Za-z0-9]{4,}$/.test(name) && /\d/.test(name)) return false
  return true
}

/** A CSS selector that matches `el` alone in its document (or shadow root, after ` >>> `). */
export function annSelector(el: Element): string {
  const root = el.getRootNode() as Document | ShadowRoot
  const only = (sel: string, target: Element): boolean => {
    try {
      const all = root.querySelectorAll(sel)
      return all.length === 1 && all[0] === target
    } catch {
      return false
    }
  }
  // The element's own name in the document: a stable unique id, or a test attribute.
  const anchor = (node: Element): string | null => {
    const tag = annEscape(node.localName)
    if (node.id && annStable(node.id)) {
      const sel = '#' + annEscape(node.id)
      if (only(sel, node)) return sel
    }
    for (const attr of ['data-testid', 'data-test', 'data-cy', 'data-qa', 'name']) {
      const v = node.getAttribute(attr)
      if (!v || v.length > 80) continue
      if (attr === 'name' && !/^(input|select|textarea|button|form)$/.test(node.localName)) continue
      const sel = tag + '[' + attr + '=' + JSON.stringify(v) + ']'
      if (only(sel, node)) return sel
    }
    return null
  }
  // A step that no sibling matches too: tag, two stable classes, nth-of-type when needed.
  const step = (node: Element): string => {
    const tag = annEscape(node.localName)
    let sel = tag
    const classes = Array.from(node.classList).filter(annStable).slice(0, 2)
    for (const c of classes) sel += '.' + annEscape(c)
    const parent = node.parentElement
    if (!parent) return sel
    const same = Array.from(parent.children).filter((c) => c.localName === node.localName)
    const clash = same.some((c) => {
      if (c === node) return false
      try {
        return c.matches(sel)
      } catch {
        return true
      }
    })
    if (clash) sel += ':nth-of-type(' + (same.indexOf(node) + 1) + ')'
    return sel
  }
  const prefix =
    root.nodeType === 11 && (root as ShadowRoot).host
      ? annSelector((root as ShadowRoot).host) + ' >>> '
      : ''
  const own = anchor(el)
  if (own) return prefix + own
  const parts: string[] = []
  let node: Element | null = el
  while (node) {
    if (node !== el) {
      const a = anchor(node)
      // A unique ancestor and steps unique among their siblings: unique.
      if (a) return prefix + [a, ...parts].join(' > ')
    }
    parts.unshift(step(node))
    const sel = parts.join(' > ')
    if (only(sel, el)) return prefix + sel
    node = node.parentElement
  }
  return prefix + parts.join(' > ')
}

/** The element a selector from `annSelector` names, or null. */
export function annFind(doc: Document, selector: string): Element | null {
  let scope: Document | ShadowRoot = doc
  let found: Element | null = null
  for (const part of selector.split(' >>> ')) {
    try {
      found = scope.querySelector(part)
    } catch {
      return null
    }
    if (!found) return null
    if (found.shadowRoot) scope = found.shadowRoot
  }
  return found
}

/** Where the element was written, if the dev build says: React's fiber, Vue's component. */
export function annSource(el: Element): string | null {
  const bag = el as unknown as Record<string, unknown>
  const fiberKey = Object.keys(bag).find(
    (k) => k.startsWith('__reactFiber$') || k.startsWith('__reactInternalInstance$')
  )
  if (fiberKey) {
    interface Fiber {
      type?: unknown
      return?: Fiber | null
      _debugSource?: { fileName?: string; lineNumber?: number; columnNumber?: number } | null
      _debugStack?: { stack?: string } | null
    }
    let name = ''
    let at = ''
    let fiber = bag[fiberKey] as Fiber | null
    for (let i = 0; fiber && i < 40; i++, fiber = fiber.return ?? null) {
      if (!name && typeof fiber.type === 'function') {
        const t = fiber.type as { displayName?: string; name?: string }
        name = t.displayName || t.name || ''
      }
      if (!at && fiber._debugSource && fiber._debugSource.fileName) {
        const s = fiber._debugSource
        at = s.fileName + ':' + (s.lineNumber ?? 0) + (s.columnNumber ? ':' + s.columnNumber : '')
      }
      // React 19 keeps no _debugSource, only the stack where the element was made.
      if (!at && fiber._debugStack && typeof fiber._debugStack.stack === 'string') {
        const re = /(https?:\/\/[^\s()@]+?):(\d+):(\d+)/g
        let m: RegExpExecArray | null
        while ((m = re.exec(fiber._debugStack.stack))) {
          const url = m[1] ?? ''
          if (
            /\/node_modules\/|\/\.vite\/|\/@vite\/|\/@react-refresh|react-dom|jsx-dev-runtime/.test(
              url
            )
          )
            continue
          let path = url
          try {
            path = new URL(url).pathname.replace(/^\//, '')
          } catch {
            // As is.
          }
          at = path + ':' + m[2] + ' (from the dev build, may be a few lines off)'
          break
        }
      }
      if (name && at) break
    }
    if (at) return at + (name ? ' in <' + name + '>' : '')
    return name ? 'React component <' + name + '>' : null
  }
  for (let node: Element | null = el, i = 0; node && i < 20; node = node.parentElement, i++) {
    const n = node as unknown as Record<string, unknown>
    // Vue 3: the component a node belongs to; `__file` in dev builds.
    const vue3 = n.__vueParentComponent as
      { type?: { __file?: string; name?: string; __name?: string } } | undefined
    if (vue3 && vue3.type) {
      const t = vue3.type
      const name = t.name || t.__name || ''
      if (t.__file) return t.__file + (name ? ' (<' + name + '>)' : '')
      if (name) return 'Vue component <' + name + '>'
    }
    // Vue 2.
    const vue2 = n.__vue__ as { $options?: { __file?: string; name?: string } } | undefined
    if (vue2 && vue2.$options) {
      const o = vue2.$options
      if (o.__file) return o.__file + (o.name ? ' (<' + o.name + '>)' : '')
      if (o.name) return 'Vue component <' + o.name + '>'
    }
  }
  return null
}

/** What the report says about a clicked element. */
export function annDescribe(el: Element): PickedElement {
  const win = el.ownerDocument.defaultView
  const r = el.getBoundingClientRect()
  const cs = win ? win.getComputedStyle(el) : null
  const get = (k: string): string => (cs ? cs.getPropertyValue(k) : '').trim()
  // `8px 16px` for four sides the CSS way.
  const sides = (k: string): string => {
    const [t, rt, b, l] = ['top', 'right', 'bottom', 'left'].map((s) => get(k + '-' + s) || '0px')
    if (t === rt && t === b && t === l) return t ?? ''
    if (t === b && rt === l) return t + ' ' + rt
    if (rt === l) return t + ' ' + rt + ' ' + b
    return t + ' ' + rt + ' ' + b + ' ' + l
  }
  const styles: Record<string, string> = {}
  const put = (k: string, v: string): void => {
    if (v) styles[k] = v.length > 120 ? v.slice(0, 117) + '…' : v
  }
  put('font-family', get('font-family'))
  put('font-size', get('font-size'))
  put('font-weight', get('font-weight'))
  put('line-height', get('line-height'))
  put('color', get('color'))
  const bg = get('background-color')
  if (bg && bg !== 'transparent' && bg !== 'rgba(0, 0, 0, 0)') put('background', bg)
  put('margin', sides('margin'))
  put('padding', sides('padding'))
  put('display', get('display'))
  const radius = get('border-top-left-radius')
  if (radius && radius !== '0px') put('border-radius', radius)
  // A field's text is what someone typed (maybe a password): its placeholder instead.
  const field = /^(input|textarea|select)$/.test(el.localName)
  const raw = field
    ? el.getAttribute('placeholder') || el.getAttribute('aria-label') || ''
    : ((el as HTMLElement).innerText ?? el.textContent ?? '')
  const text = raw.replace(/\s+/g, ' ').trim()
  const round = (v: number) => Math.round(v * 10) / 10
  return {
    selector: annSelector(el),
    tag: el.localName,
    id: el.id || '',
    classes: Array.from(el.classList).slice(0, 12),
    text: text.length > 200 ? text.slice(0, 199) + '…' : text,
    rect: { x: round(r.left), y: round(r.top), width: round(r.width), height: round(r.height) },
    styles,
    source: annSource(el)
  }
}

/**
 * The picker: while started, hovering reports the element under the pointer and a click pins
 * it instead of doing what the page would do; stopped, the page behaves as before. Returns
 * the command handler.
 */
export function annPicker(
  win: Window,
  post: (m: PickerMessage) => void
): (cmd: PickerCommand) => void {
  const doc = win.document
  let on = false
  let hover: Element | null = null
  let tracked: Record<string, { el: Element | null; selector: string }> = {}
  let style: HTMLStyleElement | null = null
  let raf = 0
  let sent = ''
  let count = 0
  const round = (v: number) => Math.round(v * 10) / 10
  const box = (el: Element): AnnotateRect => {
    const r = el.getBoundingClientRect()
    return { x: round(r.left), y: round(r.top), width: round(r.width), height: round(r.height) }
  }
  const viewport = () => ({ width: win.innerWidth, height: win.innerHeight })
  const label = (el: Element): string => {
    let s = el.localName
    if (el.id) s += '#' + el.id
    else
      Array.from(el.classList)
        .slice(0, 2)
        .forEach((c) => (s += '.' + c))
    const r = el.getBoundingClientRect()
    return s.slice(0, 80) + '  ' + Math.round(r.width) + '×' + Math.round(r.height)
  }
  const target = (e: Event): Element | null => {
    const path = typeof e.composedPath === 'function' ? e.composedPath() : []
    let t = (path[0] ?? e.target) as Node | null
    while (t && t.nodeType !== 1) t = t.parentNode
    if (!t || t === doc.documentElement) return null
    return t as Element
  }
  const frame = (force: boolean, moved?: boolean): void => {
    const rects: Record<string, AnnotateRect | null> = {}
    for (const k of Object.keys(tracked)) {
      const t = tracked[k]!
      // Gone (a re-render, hot reload): found again by its selector.
      if (!t.el || !t.el.isConnected) t.el = annFind(doc, t.selector)
      rects[k] = t.el ? box(t.el) : null
    }
    const msg: PickerMessage = {
      type: 'frame',
      viewport: viewport(),
      hover: hover && hover.isConnected ? { rect: box(hover), label: label(hover) } : null,
      rects
    }
    const json = JSON.stringify(msg)
    if (!force && json === sent) return
    sent = json
    post(moved ? { ...msg, moved: true } : msg)
  }
  const loop = (): void => {
    if (!on) return
    frame(false)
    raf = win.requestAnimationFrame(loop)
  }
  const block = (e: Event): void => {
    e.preventDefault()
    e.stopPropagation()
    e.stopImmediatePropagation()
  }
  const onOver = (e: Event): void => {
    hover = target(e)
    frame(false)
  }
  // Every move is reported (the app hid the highlight while the pointer was outside the page;
  // a guest page isn't always told it left). Not `pointerover`: when the layout shifts, the
  // browser sends one for where it last saw the pointer, also after it left.
  const onMove = (e: Event): void => {
    hover = target(e)
    frame(true, true)
  }
  const onOut = (e: Event): void => {
    if (!(e as MouseEvent).relatedTarget) hover = null
  }
  const onDown = (e: Event): void => {
    block(e)
    if ((e as MouseEvent).button !== 0) return
    const el = target(e)
    if (!el || el === doc.body) return
    const key = 'a' + ++count + '-' + Date.now().toString(36)
    const info = annDescribe(el)
    tracked[key] = { el, selector: info.selector }
    post({ type: 'pick', key, el: info, viewport: viewport() })
  }
  const onKey = (e: Event): void => {
    if ((e as KeyboardEvent).key !== 'Escape') return
    block(e)
    post({ type: 'escape' })
  }
  // What a click would do on the page: all of it is held back while picking.
  const held = ['mousedown', 'mouseup', 'click', 'dblclick', 'auxclick', 'pointerup', 'submit']
  const start = (): void => {
    if (!on) {
      on = true
      win.addEventListener('pointerover', onOver, true)
      win.addEventListener('pointermove', onMove, true)
      win.addEventListener('pointerout', onOut, true)
      win.addEventListener('pointerdown', onDown, true)
      win.addEventListener('keydown', onKey, true)
      for (const t of held) win.addEventListener(t, block, true)
      style = doc.createElement('style')
      style.setAttribute('data-wraithgrid-annotate', '')
      style.textContent =
        '*,*::before,*::after{cursor:crosshair!important;user-select:none!important}'
      ;(doc.head || doc.documentElement).appendChild(style)
      raf = win.requestAnimationFrame(loop)
    }
    post({ type: 'started' })
    frame(true)
  }
  const stop = (): void => {
    if (!on) return
    on = false
    hover = null
    win.cancelAnimationFrame(raf)
    win.removeEventListener('pointerover', onOver, true)
    win.removeEventListener('pointermove', onMove, true)
    win.removeEventListener('pointerout', onOut, true)
    win.removeEventListener('pointerdown', onDown, true)
    win.removeEventListener('keydown', onKey, true)
    for (const t of held) win.removeEventListener(t, block, true)
    if (style) style.remove()
    style = null
  }
  return (cmd) => {
    if (!cmd || typeof cmd !== 'object') return
    if (cmd.type === 'start') start()
    else if (cmd.type === 'stop') stop()
    else if (cmd.type === 'track') {
      const next: typeof tracked = {}
      for (const it of Array.isArray(cmd.items) ? cmd.items.slice(0, 50) : []) {
        if (!it || typeof it.key !== 'string' || typeof it.selector !== 'string') continue
        const had = tracked[it.key]
        next[it.key] =
          had && had.el && had.el.isConnected ? had : { el: null, selector: it.selector }
      }
      tracked = next
      frame(true)
    } else if (cmd.type === 'measure') frame(true)
  }
}

/** The functions the page needs, as one script body taking `post`: returns the handler. */
export function pickerSource(): string {
  const parts = [annEscape, annStable, annSelector, annFind, annSource, annDescribe]
  return (
    parts.map((f) => f.toString()).join('\n') +
    '\nreturn (' +
    annPicker.toString() +
    ')(window, post)'
  )
}

/** Electron: what executeJavaScript runs in the <webview> to hand the picker a command (the
 *  picker is set up on first use; its messages go out as console lines with `prefix`). */
export function pickerInjection(cmd: PickerCommand, prefix: string): string {
  return (
    '(function(){var w=window;if(!w.__wraithgridAnnotate){var d=console.debug.bind(console);' +
    'w.__wraithgridAnnotate=(function(post){' +
    pickerSource() +
    '})(function(m){d(' +
    JSON.stringify(prefix) +
    '+JSON.stringify(m))})}w.__wraithgridAnnotate(' +
    JSON.stringify(cmd) +
    ')})()'
  )
}

// The preview's agent tools (#281) in the page: lists its elements, clicks, fills, presses keys,
// scrolls and looks for text. Rust runs this file with one command per call and reads the JSON it
// returns. It runs in a script world of its own (preview_view/world.rs): it shares the page's
// DOM, not its globals, so the page can't call it, patch what it uses or see what it returns.
// Password values never leave it: they are left out, replaced where the page repeats them, and
// covered for the screenshot.
(function (cmd) {
  const LINES = 400;
  const CHARS = 24000;
  const HIDDEN = '••••';
  const NAMED_SECRET = /pass(word|wd|code|phrase)|passwor[tr]|\bpwd\b|\bpin\b|\bcvv\b|\bcvc\b|\botp\b/i;
  const KEPT = /\b(current-password|new-password|one-time-code|cc-csc)\b/i;
  const TEXTY = /^(text|search|email|url|tel|password|number|date|month|week|time|datetime-local|color|range|)$/;

  // ---- What stays between calls, for this document ----------------------------------------

  // Its own property only: an element with that id would answer to the bare name.
  const state = Object.hasOwn(window, '__wgAgent') ? window.__wgAgent : (window.__wgAgent = { byRef: new Map(), refOf: new WeakMap(), secret: new WeakSet(), values: new Map(), next: 1, watched: new WeakSet(), covered: [], ring: null });

  // Also when an answer got lost on its way: a number is given once.
  cmd.next = Math.max(cmd.next || 1, state.next);

  const isInput = (el) => el && el.localName === 'input';
  // A field that was a password once stays one: "Show password" turns it into a text field.
  const watch = (root) => {
    if (state.watched.has(root)) return;
    state.watched.add(root);
    new MutationObserver((list) => {
      for (const m of list) {
        if (m.type === 'attributes') {
          if (String(m.oldValue).toLowerCase() === 'password' || m.target.type === 'password') state.secret.add(m.target);
        } else for (const n of m.addedNodes) if (n.nodeType === 1) markIn(n);
      }
    }).observe(root, { subtree: true, childList: true, attributes: true, attributeFilter: ['type'], attributeOldValue: true });
  };
  const markIn = (root) => {
    if (isInput(root) && root.type === 'password') state.secret.add(root);
    if (root.querySelectorAll) for (const el of root.querySelectorAll('input[type=password i]')) state.secret.add(el);
  };

  const frameDoc = (el) => {
    try { return el.contentDocument && el.contentDocument.documentElement ? el.contentDocument : null; } catch { return null; }
  };

  // Every document and open shadow root reachable from the page.
  const roots = () => {
    const out = [];
    const add = (root) => {
      out.push(root);
      watch(root);
      markIn(root);
      for (const el of root.querySelectorAll('*')) {
        if (el.shadowRoot) add(el.shadowRoot);
        else if (el.localName === 'iframe' || el.localName === 'frame') { const d = frameDoc(el); if (d) add(d); }
      }
    };
    add(document);
    return out;
  };

  const win = (el) => el.ownerDocument.defaultView || window;
  const attr = (el, name) => el.getAttribute(name) || '';

  const labelOf = (el) => {
    if (!el.labels || !el.labels.length) return '';
    // Without the controls inside it: a select's options are not its name.
    const words = (n) => n.nodeType === 3 ? n.data : n.nodeType !== 1 || /^(select|textarea|button|script|style)$/.test(n.localName) ? '' : [...n.childNodes].map(words).join('');
    return [...el.labels].map(words).join(' ');
  };

  const isSecret = (el) => {
    if (!isInput(el) && el.localName !== 'textarea') return false;
    if (el.type === 'password' || state.secret.has(el)) return true;
    if (!TEXTY.test(el.type) && el.localName === 'input') return false;
    if (KEPT.test(attr(el, 'autocomplete'))) return true;
    if (NAMED_SECRET.test([el.name, el.id, attr(el, 'aria-label'), attr(el, 'placeholder'), labelOf(el)].join(' ').replace(/[_-]/g, ' '))) return true;
    const style = win(el).getComputedStyle(el);
    return !!style.webkitTextSecurity && style.webkitTextSecurity !== 'none';
  };

  // What a password field held stays a secret when the page empties or removes it, and on the
  // next page: Rust keeps these (`secrets` in the answer, never passed on) and gives them back.
  const remember = (el) => {
    const v = el.value;
    if (!v || v.trim().length < 3) return;
    const had = state.values.get(el) || [];
    const last = had[had.length - 1] || '';
    if (last.startsWith(v)) return;
    if (v.startsWith(last)) had.pop();
    had.push(v);
    state.values.set(el, had.slice(-5));
  };
  if (!state.listens) {
    state.listens = true;
    window.addEventListener('input', (e) => { const el = e.composedPath()[0]; if (el && /^(input|textarea)$/.test(el.localName) && isSecret(el)) remember(el); }, true);
  }

  const all = roots();
  const secretFields = [];
  for (const root of all) for (const el of root.querySelectorAll('input,textarea')) if (isSecret(el)) { secretFields.push(el); remember(el); }
  const secrets = [...new Set([...state.values.values()].flat().concat(cmd.secrets || []))].sort((a, b) => b.length - a.length);
  const clean = (text) => {
    let out = String(text);
    for (const s of secrets) for (const form of [s, encodeURIComponent(s)]) out = out.split(form).join(HIDDEN);
    return out;
  };
  const line = (text, max) => {
    const one = clean(String(text || '')).replace(/[\s\u0000-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2066-\u2069]+/g, ' ').trim();
    return one.length > max ? one.slice(0, max - 1) + '…' : one;
  };

  const visible = (el) => {
    if (el === state.ring) return false;
    if (el.checkVisibility) { if (!el.checkVisibility({ visibilityProperty: true, checkVisibilityCSS: true })) return false; }
    else { const s = win(el).getComputedStyle(el); if (s.display === 'none' || s.visibility !== 'visible') return false; }
    return true;
  };
  const hasBox = (el) => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; };

  // ---- Reading ----------------------------------------------------------------------------

  const ROLES = { a: 'link', button: 'button', select: 'select', textarea: 'textbox', summary: 'button', option: 'option' };
  const INPUTS = { checkbox: 'checkbox', radio: 'radio', button: 'button', submit: 'button', reset: 'button', image: 'button', range: 'slider', file: 'file', number: 'number box', search: 'searchbox', color: 'color' };
  const CONTROL = /^(button|link|checkbox|radio|switch|tab|menuitem|menuitemcheckbox|menuitemradio|option|combobox|listbox|textbox|searchbox|slider|spinbutton|treeitem|gridcell)$/;

  const roleOf = (el) => {
    const given = attr(el, 'role').split(' ')[0].toLowerCase();
    if (CONTROL.test(given)) return given;
    if (el.localName === 'input') return el.type === 'hidden' ? '' : INPUTS[el.type] || 'textbox';
    if (el.localName === 'a') return el.hasAttribute('href') ? 'link' : '';
    if (el.localName === 'option') return '';
    if (ROLES[el.localName]) return ROLES[el.localName];
    if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return 'textbox';
    if (el.hasAttribute('onclick')) return 'clickable';
    // A plain element a script listens on shows a hand pointer.
    if (el.localName !== 'label' && el.localName !== 'html' && el.localName !== 'body' && !el.closest('a[href],button,label,summary')) {
      const pointer = (e) => win(e).getComputedStyle(e).cursor === 'pointer';
      if (pointer(el) && !(el.parentElement && pointer(el.parentElement))) return 'clickable';
    }
    return '';
  };

  const nameOf = (el) => {
    const by = attr(el, 'aria-labelledby').split(/\s+/).filter(Boolean).map((id) => { const n = el.getRootNode().getElementById && el.getRootNode().getElementById(id); return n ? n.innerText || n.textContent : ''; }).join(' ');
    if (by.trim()) return by;
    if (attr(el, 'aria-label')) return attr(el, 'aria-label');
    if (el.localName === 'input' && /^(button|submit|reset)$/.test(el.type)) return el.value || (el.type === 'submit' ? 'Submit' : el.type === 'reset' ? 'Reset' : '');
    const label = labelOf(el);
    if (label.trim()) return label;
    if (/^(input|textarea|select)$/.test(el.localName)) return attr(el, 'placeholder') || attr(el, 'title') || el.name || '';
    if (el.isContentEditable) return attr(el, 'placeholder') || attr(el, 'title');
    const img = el.querySelector && el.querySelector('img[alt],svg title');
    return el.innerText || attr(el, 'title') || (img ? img.getAttribute('alt') || img.textContent : '');
  };

  const refFor = (el) => {
    let ref = state.refOf.get(el);
    if (!ref) { ref = 'e' + cmd.next++; state.refOf.set(el, ref); state.byRef.set(ref, new WeakRef(el)); state.next = cmd.next; }
    return ref;
  };

  const q = (text, max) => '"' + line(text, max).replace(/"/g, "'") + '"';

  const describe = (el, role) => {
    const notes = [];
    if (isSecret(el)) notes.push(el.value ? 'password, filled, value hidden' : 'password, empty');
    else if (role === 'checkbox' || role === 'radio' || role === 'switch') notes.push(el.checked || attr(el, 'aria-checked') === 'true' ? 'checked' : 'not checked');
    else if (el.localName === 'select') {
      const opts = [...el.options];
      notes.push('value ' + q(opts.filter((o) => o.selected).map((o) => o.label).join(', '), 100));
      notes.push('options ' + opts.slice(0, 20).map((o) => q(o.label, 60)).join(' ') + (opts.length > 20 ? ` and ${opts.length - 20} more` : ''));
    } else if (el.isContentEditable) notes.push('value ' + q(el.innerText, 200));
    else if (/^(input|textarea)$/.test(el.localName) && !/^(button|submit|reset|image|file)$/.test(el.type)) notes.push('value ' + q(el.value, 200));
    if (el.disabled || attr(el, 'aria-disabled') === 'true') notes.push('disabled');
    if (el.readOnly) notes.push('read-only');
    if (el.required) notes.push('required');
    if (el.willValidate && el.validity && !el.validity.valid && (el.value || state.tried)) notes.push('invalid: ' + line(el.validationMessage, 120));
    if (attr(el, 'aria-expanded')) notes.push(attr(el, 'aria-expanded') === 'true' ? 'open' : 'closed');
    if (attr(el, 'aria-selected') === 'true' || attr(el, 'aria-current') && attr(el, 'aria-current') !== 'false') notes.push('selected');
    if (role === 'link') notes.push('to ' + line(attr(el, 'href'), 200));
    return `${role} ${q(nameOf(el), 100)} [${refFor(el)}]` + (notes.length ? ' (' + notes.join('; ') + ')' : '');
  };

  const read = () => {
    const out = [];
    let text = '';
    let block = null;
    const until = Date.now() + 1500;
    let cut = false;
    const flush = () => { const t = line(text, 300); if (t) out.push('text ' + q(t, 300)); text = ''; };
    const visit = (node, quiet) => {
      if (cut) return;
      if (out.length > 5000 || Date.now() > until) { cut = true; return; }
      if (node.nodeType === 3) {
        if (quiet || !node.data.trim()) { if (!quiet && text) text += ' '; return; }
        let b = node.parentElement;
        while (b && b.parentElement && win(b).getComputedStyle(b).display.startsWith('inline')) b = b.parentElement;
        if (b !== block) { flush(); block = b; }
        text += node.data;
        return;
      }
      if (node.nodeType !== 1 || /^(script|style|noscript|template|head)$/.test(node.localName) || node === state.ring) return;
      const shows = visible(node);
      // `display: contents` and hidden parents of visible children are walked, not listed.
      if (!shows && win(node).getComputedStyle(node).display === 'none') return;
      const role = roleOf(node);
      if (role && shows && (hasBox(node) || node.localName === 'input' && labelOf(node))) {
        flush();
        out.push(describe(node, role));
        if (/^(select|textarea)$/.test(node.localName) || node.isContentEditable) return;
        quiet = true;
      } else if (node.localName === 'label' && node.control && visible(node.control)) {
        // Its words are the control's name.
        flush();
        quiet = true;
      } else if (/^h[1-6]$/.test(node.localName) && shows) {
        flush();
        out.push('heading ' + q(node.innerText, 200));
        quiet = true;
      } else if (node.localName === 'img' && shows && attr(node, 'alt')) {
        flush();
        out.push('image ' + q(attr(node, 'alt'), 100));
      } else if (node.localName === 'iframe' || node.localName === 'frame') {
        flush();
        const d = frameDoc(node);
        if (!d) { if (shows) out.push('frame ' + q(attr(node, 'title') || attr(node, 'src'), 200) + ' (another site: can\'t be read)'); return; }
        visit(d.documentElement, quiet);
        flush();
        return;
      } else if (node.localName === 'dialog' && node.open) { flush(); out.push('dialog, open:'); }
      if (node.shadowRoot) for (const c of node.shadowRoot.childNodes) visit(c, quiet);
      for (const c of node.childNodes) visit(c, quiet);
    };
    visit(document.documentElement, false);
    flush();
    const from = Math.max(0, (cmd.from || 1) - 1);
    const page = [];
    let size = 0;
    for (const l of out.slice(from, from + LINES)) { if ((size += l.length + 1) > CHARS) break; page.push(l); }
    return { lines: page, from: from + 1, total: out.length, cut };
  };

  // ---- Acting -----------------------------------------------------------------------------

  const fail = (error) => { throw { wg: error }; };
  const find = (ref) => {
    const held = state.byRef.get(ref);
    const el = held && held.deref();
    if (!el || !el.isConnected) fail(`There is no ${ref} on this page now. Read the page again for its elements.`);
    return el;
  };
  const usable = (el) => {
    if (el.disabled || attr(el, 'aria-disabled') === 'true' || el.closest('fieldset:disabled') && el.matches(':disabled')) fail('It is disabled.');
    if (!visible(el)) fail('It is not visible now. Read the page again.');
  };
  const say = (el) => { const role = roleOf(el) || el.localName; const n = line(nameOf(el), 60); return n ? `${role} “${n}”` : role; };

  // Where the agent acts, shown to the user for a moment; never in the way of the page.
  const ring = (el) => {
    unring();
    let r = el.getBoundingClientRect();
    let x = r.left, y = r.top;
    for (let w = win(el); w !== window && w.frameElement; w = w.parent) { const f = w.frameElement.getBoundingClientRect(); x += f.left + w.frameElement.clientLeft; y += f.top + w.frameElement.clientTop; }
    const d = document.createElement('div');
    d.setAttribute('aria-hidden', 'true');
    d.style.cssText = `all:initial;position:fixed;pointer-events:none;z-index:2147483647;left:${x - 3}px;top:${y - 3}px;width:${r.width + 6}px;height:${r.height + 6}px;box-sizing:border-box;border:2px solid ${cmd.color || '#3b82f6'};border-radius:6px`;
    document.documentElement.appendChild(d);
    state.ring = d;
    setTimeout(() => { if (state.ring === d) unring(); }, 900);
  };
  const unring = () => { if (state.ring) state.ring.remove(); state.ring = null; };

  const show = (el) => { el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' }); ring(el); };

  const press = (el) => {
    const r = el.getBoundingClientRect();
    const at = { bubbles: true, cancelable: true, composed: true, view: win(el), clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, button: 0 };
    const fire = (Type, name, more) => el.dispatchEvent(new Type(name, { ...at, ...more }));
    const P = window.PointerEvent || MouseEvent;
    const id = { pointerId: 1, isPrimary: true, pointerType: 'mouse' };
    fire(P, 'pointerover', id); fire(MouseEvent, 'mouseover', {});
    fire(P, 'pointermove', id); fire(MouseEvent, 'mousemove', {});
    fire(P, 'pointerdown', { ...id, buttons: 1 });
    if (fire(MouseEvent, 'mousedown', { buttons: 1, detail: 1 })) {
      const f = el.closest('a[href],button,input,select,textarea,summary,[tabindex],[contenteditable]');
      if (f && f.focus) f.focus({ preventScroll: true });
      else if (el.ownerDocument.activeElement && el.ownerDocument.activeElement.blur) el.ownerDocument.activeElement.blur();
    }
    fire(P, 'pointerup', id); fire(MouseEvent, 'mouseup', { detail: 1 });
    // A link for a new tab opens here: there is only this page.
    const a = el.closest('a[target]');
    const target = a && a.getAttribute('target');
    if (a) a.setAttribute('target', '_self');
    state.tried = true;
    if (el.click) el.click(); else fire(MouseEvent, 'click', { detail: 1 });
    if (a) a.setAttribute('target', target);
  };

  const click = () => {
    const el = find(cmd.ref);
    usable(el);
    const what = say(el);
    show(el);
    const r = el.getBoundingClientRect();
    const root = el.getRootNode();
    const hit = root.elementFromPoint && root.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    const label = hit && hit.closest && hit.closest('label');
    if (hit && hit !== el && !el.contains(hit) && !hit.contains(el) && !(label && label.control === el)) fail(`${what} is covered by ${say(hit)}: a click would land on that.`);
    press(el);
    return { did: 'Clicked ' + what };
  };

  const changed = (el, data, type) => {
    el.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true, data, inputType: type }));
  };

  const fill = () => {
    const el = find(cmd.ref);
    usable(el);
    const text = String(cmd.text);
    const what = say(el);
    if (el.readOnly) fail(`${what} is read-only.`);
    show(el);
    if (el.localName === 'select') {
      const want = text.trim().toLowerCase();
      const o = [...el.options].find((x) => x.value === text) || [...el.options].find((x) => x.label.trim().toLowerCase() === want || x.value.toLowerCase() === want);
      if (!o) fail(`${what} has no option ${q(text, 60)}. Its options: ${[...el.options].slice(0, 20).map((x) => q(x.label, 60)).join(' ')}.`);
      if (o.disabled) fail(`That option of ${what} is disabled.`);
      el.focus({ preventScroll: true });
      el.value = o.value;
      changed(el, null, 'insertReplacementText');
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return { did: `Chose “${line(o.label, 60)}” in ${what}` };
    }
    if (el.localName === 'input' && (el.type === 'checkbox' || el.type === 'radio')) {
      const on = /^(true|on|yes|1|checked)$/i.test(text.trim());
      if (!on && !/^(false|off|no|0|unchecked|)$/i.test(text.trim())) fail(`${what} takes "on" or "off".`);
      if (el.checked !== on) press(el);
      if (el.checked !== on) fail(`${what} did not change.`);
      return { did: `${on ? 'Checked' : 'Unchecked'} ${what}` };
    }
    const secret = isSecret(el);
    const done = () => ({ did: secret ? `Filled ${what} (password, not shown)` : `Filled ${what} with “${line(text, 60)}”` });
    if (el.isContentEditable) {
      el.focus({ preventScroll: true });
      const sel = win(el).getSelection();
      sel.selectAllChildren(el);
      if (!el.ownerDocument.execCommand(text ? 'insertText' : 'delete', false, text)) { el.textContent = text; changed(el, text, 'insertText'); }
      return done();
    }
    if (el.localName !== 'textarea' && !(el.localName === 'input' && TEXTY.test(el.type))) fail(`${what} can't be filled.`);
    el.focus({ preventScroll: true });
    // The page's own property hooks (React's value tracker) are in its world: they see a change.
    const max = el.maxLength > 0 ? el.maxLength : Infinity;
    const next = text.slice(0, max);
    el.value = next;
    if (next && !el.value) fail(`${what} doesn't take that value${/date|month|week|time/.test(el.type) ? ' (a date is like 2026-01-31, a time like 14:30)' : ''}.`);
    changed(el, next, 'insertText');
    el.dispatchEvent(new Event('change', { bubbles: true }));
    const r = done();
    if (next.length < text.length) r.did += ` (cut to its limit of ${max} characters)`;
    return r;
  };

  const focused = () => {
    let el = document.activeElement || document.body;
    for (;;) {
      if (el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
      else { const d = /^i?frame$/.test(el.localName) && frameDoc(el); if (d && d.activeElement) el = d.activeElement; else return el; }
    }
  };

  const KEYS = { Enter: 13, Tab: 9, Escape: 27, Backspace: 8, Delete: 46, ' ': 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, PageUp: 33, PageDown: 34, End: 35, Home: 36 };
  const editable = (el) => el.localName === 'textarea' || el.isContentEditable || el.localName === 'input' && TEXTY.test(el.type);

  const type = (el, data) => {
    if (el.disabled || el.readOnly) return;
    if (el.isContentEditable) { el.ownerDocument.execCommand(data === null ? 'delete' : 'insertText', false, data || ''); return; }
    let a = null, b = null;
    try { a = el.selectionStart; b = el.selectionEnd; } catch { /* no selection in this type */ }
    const v = el.value;
    if (a === null) { a = b = v.length; }
    if (data === null) { if (a === b) a = Math.max(0, a - 1); el.value = v.slice(0, a) + v.slice(b); } else { if (el.maxLength > 0 && v.length - (b - a) >= el.maxLength) return; el.value = v.slice(0, a) + data + v.slice(b); a += data.length; }
    try { el.setSelectionRange(a, a); } catch { /* the same */ }
    changed(el, data, data === null ? 'deleteContentBackward' : 'insertText');
  };

  const tab = (el, back) => {
    const doc = el.ownerDocument;
    const list = [...doc.querySelectorAll('a[href],button,input,select,textarea,summary,[tabindex],[contenteditable]')].filter((e) => e.tabIndex >= 0 && !e.disabled && e.type !== 'hidden' && visible(e));
    const at = list.indexOf(el);
    const to = list[(at + (back ? (at < 0 ? 0 : -1) : 1) + list.length) % list.length];
    if (to) to.focus();
  };

  const key = () => {
    const el = focused();
    const { key: k, ctrl: ctrlKey, shift: shiftKey, alt: altKey, meta: metaKey } = cmd;
    const code = KEYS[k] || (k.length === 1 ? k.toUpperCase().charCodeAt(0) : 0);
    const init = { key: k, code: k === ' ' ? 'Space' : /^[a-z]$/i.test(k) ? 'Key' + k.toUpperCase() : /^\d$/.test(k) ? 'Digit' + k : k.length > 1 ? k : '', keyCode: code, which: code, ctrlKey, shiftKey, altKey, metaKey, bubbles: true, cancelable: true, composed: true, view: win(el) };
    const where = el === el.ownerDocument.body ? 'the page' : say(el);
    if (el !== el.ownerDocument.body) ring(el);
    const plain = !ctrlKey && !altKey && !metaKey;
    let go = el.dispatchEvent(new KeyboardEvent('keydown', init));
    if (go && plain && (k.length === 1 || k === 'Enter')) go = el.dispatchEvent(new KeyboardEvent('keypress', init));
    if (go && plain) {
      if (k === 'Tab') tab(el, shiftKey);
      else if (k === 'Enter' && (el.localName === 'textarea' || el.isContentEditable)) type(el, '\n');
      else if (k === 'Enter' && el.localName === 'input' && el.form && !/^(button|submit|reset|image|file)$/.test(el.type)) {
        state.tried = true;
        const submit = [...el.form.elements].find((b) => (b.localName === 'button' || b.localName === 'input') && (b.type === 'submit' || b.type === 'image'));
        if (submit) { if (!submit.disabled) submit.click(); } else if ([...el.form.elements].filter(editable).length === 1) el.form.requestSubmit();
      } else if (k === 'Enter' && el.matches('a[href],button,summary,input')) press(el);
      else if (k === ' ' && el.matches('button,summary,input[type=checkbox],input[type=radio],input[type=submit],input[type=button]')) press(el);
      else if ((k === 'Backspace' || k === 'Delete') && editable(el)) type(el, null);
      else if (k.length === 1 && editable(el)) type(el, k);
      else if (k === 'Escape') { const d = el.closest('dialog[open]') || document.querySelector('dialog[open]:modal'); if (d && d.dispatchEvent(new Event('cancel', { cancelable: true }))) d.close(); }
    }
    if (el.isConnected) el.dispatchEvent(new KeyboardEvent('keyup', init));
    return { did: `Pressed ${cmd.label} in ${where}` };
  };

  const scroll = () => {
    unring();
    if (cmd.ref) { const el = find(cmd.ref); show(el); return { did: 'Scrolled to ' + say(el) }; }
    let box = document.scrollingElement || document.documentElement;
    if (box.scrollHeight <= box.clientHeight + 1) {
      // An app that scrolls inside: the largest scrolling part in view.
      let best = 0;
      for (const el of document.querySelectorAll('*')) {
        const area = el.clientWidth * el.clientHeight;
        if (area > best && el.scrollHeight > el.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(el).overflowY)) { best = area; box = el; }
      }
    }
    const step = box.clientHeight * 0.85;
    const top = { up: box.scrollTop - step, down: box.scrollTop + step, top: 0, bottom: box.scrollHeight }[cmd.to];
    box.scrollTo({ top, behavior: 'instant' });
    return { did: `Scrolled ${cmd.to === 'top' || cmd.to === 'bottom' ? 'to the ' + cmd.to : cmd.to}`, at: `${Math.round(box.scrollTop + box.clientHeight)} of ${box.scrollHeight} px shown` };
  };

  const has = () => {
    const want = cmd.text.replace(/\s+/g, ' ').trim().toLowerCase();
    const found = all.some((r) => { const b = r.body || r; const t = b.innerText !== undefined ? b.innerText : [...b.children].map((c) => c.innerText || '').join(' '); return clean(t).replace(/\s+/g, ' ').toLowerCase().includes(want); });
    return { found };
  };

  // Every password field and each repeat of its value goes blank for the screenshot.
  const cover = () => {
    unring();
    uncover();
    const hide = (el) => {
      state.covered.push([el, el.getAttribute('style')]);
      for (const p of ['color', '-webkit-text-fill-color']) el.style.setProperty(p, 'transparent', 'important');
      el.style.setProperty('text-shadow', 'none', 'important');
      el.style.setProperty('transition', 'none', 'important');
    };
    for (const el of secretFields) if (el.value) hide(el);
    if (secrets.length) for (const root of all) {
      const walk = (root.ownerDocument || root).createTreeWalker(root, NodeFilter.SHOW_TEXT);
      const found = new Set();
      while (walk.nextNode()) { const n = walk.currentNode; if (n.parentElement && secrets.some((s) => n.data.includes(s))) found.add(n.parentElement); }
      for (const el of root.querySelectorAll('input,textarea')) if (!secretFields.includes(el) && secrets.some((s) => el.value.includes(s))) found.add(el);
      found.forEach(hide);
    }
    return { covered: state.covered.length };
  };
  const uncover = () => {
    for (const [el, style] of state.covered) { if (style === null) el.removeAttribute('style'); else el.setAttribute('style', style); }
    state.covered = [];
    return {};
  };

  const scrub = () => ({ texts: cmd.texts.map((t) => clean(t)) });

  const run = { look: () => ({}), scrub, read, click, fill, key, scroll, has, cover, uncover }[cmd.do];
  let out;
  try { out = run(); } catch (e) { out = { error: e && e.wg ? clean(e.wg) : 'The page could not do that: ' + line(e && e.message || e, 200) }; }
  out.url = clean(location.href);
  out.title = line(document.title, 120);
  out.ready = document.readyState;
  out.next = cmd.next;
  // Filled in by the command itself just now, too.
  out.secrets = [...new Set([...state.values.values()].flat())];
  return JSON.stringify(out);
})

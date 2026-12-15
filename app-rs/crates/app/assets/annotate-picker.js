// The preview's Annotate picker (#171, #195), injected into the page: the body of a function taking
// `post` that returns the command handler. Plain JS edited here (it runs in the page); it began as
// src/renderer/lib/annotate-page.ts at tag react-reference-2.16.
function annEscape(s) {
  if (typeof CSS < "u" && typeof CSS.escape === "function")
    return CSS.escape(s);
  return s.replace(/[^\w-]/g, (c) => "\\" + c).replace(/^(-?)(\d)/, (_m, d, n) => d + "\\3" + n + " ");
}
function annStable(name) {
  if (!name || name.length > 40 || !/^[A-Za-z_][\w-]*$/.test(name))
    return !1;
  if (/\d{3,}/.test(name))
    return !1;
  if (/^(css|sc|jsx|svelte|emotion|chakra|mui|tw|ember|ng)-/i.test(name) && /\d/.test(name))
    return !1;
  if (/__[A-Za-z0-9]{4,}$/.test(name) && /\d/.test(name))
    return !1;
  return !0;
}
function annSelector(el) {
  const root = el.getRootNode(), only = (sel, target) => {
    try {
      const all = root.querySelectorAll(sel);
      return all.length === 1 && all[0] === target;
    } catch {
      return !1;
    }
  }, anchor = (node) => {
    const tag = annEscape(node.localName);
    if (node.id && annStable(node.id)) {
      const sel = "#" + annEscape(node.id);
      if (only(sel, node))
        return sel;
    }
    for (const attr of ["data-testid", "data-test", "data-cy", "data-qa", "name"]) {
      const v = node.getAttribute(attr);
      if (!v || v.length > 80)
        continue;
      if (attr === "name" && !/^(input|select|textarea|button|form)$/.test(node.localName))
        continue;
      const sel = tag + "[" + attr + "=" + JSON.stringify(v) + "]";
      if (only(sel, node))
        return sel;
    }
    return null;
  }, step = (node) => {
    let sel = annEscape(node.localName);
    const classes = Array.from(node.classList).filter(annStable).slice(0, 2);
    for (const c of classes)
      sel += "." + annEscape(c);
    const parent = node.parentElement;
    if (!parent)
      return sel;
    const same = Array.from(parent.children).filter((c) => c.localName === node.localName);
    if (same.some((c) => {
      if (c === node)
        return !1;
      try {
        return c.matches(sel);
      } catch {
        return !0;
      }
    }))
      sel += ":nth-of-type(" + (same.indexOf(node) + 1) + ")";
    return sel;
  }, prefix = root.nodeType === 11 && root.host ? annSelector(root.host) + " >>> " : "", own = anchor(el);
  if (own)
    return prefix + own;
  const parts = [];
  let node = el;
  while (node) {
    if (node !== el) {
      const a = anchor(node);
      if (a)
        return prefix + [a, ...parts].join(" > ");
    }
    parts.unshift(step(node));
    const sel = parts.join(" > ");
    if (only(sel, el))
      return prefix + sel;
    node = node.parentElement;
  }
  return prefix + parts.join(" > ");
}
function annFind(doc, selector) {
  let scope = doc, found = null;
  for (const part of selector.split(" >>> ")) {
    try {
      found = scope.querySelector(part);
    } catch {
      return null;
    }
    if (!found)
      return null;
    if (found.shadowRoot)
      scope = found.shadowRoot;
  }
  return found;
}
function annSource(el) {
  const bag = el, fiberKey = Object.keys(bag).find((k) => k.startsWith("__reactFiber$") || k.startsWith("__reactInternalInstance$"));
  if (fiberKey) {
    let name = "", at = "", fiber = bag[fiberKey];
    for (let i = 0;fiber && i < 40; i++, fiber = fiber.return ?? null) {
      if (!name && typeof fiber.type === "function") {
        const t = fiber.type;
        name = t.displayName || t.name || "";
      }
      if (!at && fiber._debugSource && fiber._debugSource.fileName) {
        const s = fiber._debugSource;
        at = s.fileName + ":" + (s.lineNumber ?? 0) + (s.columnNumber ? ":" + s.columnNumber : "");
      }
      if (!at && fiber._debugStack && typeof fiber._debugStack.stack === "string") {
        const re = /(https?:\/\/[^\s()@]+?):(\d+):(\d+)/g;
        let m;
        while (m = re.exec(fiber._debugStack.stack)) {
          const url = m[1] ?? "";
          if (/\/node_modules\/|\/\.vite\/|\/@vite\/|\/@react-refresh|react-dom|jsx-dev-runtime/.test(url))
            continue;
          let path = url;
          try {
            path = new URL(url).pathname.replace(/^\//, "");
          } catch {}
          at = path + ":" + m[2] + " (from the dev build, may be a few lines off)";
          break;
        }
      }
      if (name && at)
        break;
    }
    if (at)
      return at + (name ? " in <" + name + ">" : "");
    return name ? "React component <" + name + ">" : null;
  }
  for (let node = el, i = 0;node && i < 20; node = node.parentElement, i++) {
    const n = node, vue3 = n.__vueParentComponent;
    if (vue3 && vue3.type) {
      const t = vue3.type, name = t.name || t.__name || "";
      if (t.__file)
        return t.__file + (name ? " (<" + name + ">)" : "");
      if (name)
        return "Vue component <" + name + ">";
    }
    const vue2 = n.__vue__;
    if (vue2 && vue2.$options) {
      const o = vue2.$options;
      if (o.__file)
        return o.__file + (o.name ? " (<" + o.name + ">)" : "");
      if (o.name)
        return "Vue component <" + o.name + ">";
    }
  }
  return null;
}
function annDescribe(el) {
  const win = el.ownerDocument.defaultView, r = el.getBoundingClientRect(), cs = win ? win.getComputedStyle(el) : null, get = (k) => (cs ? cs.getPropertyValue(k) : "").trim(), sides = (k) => {
    const [t, rt, b, l] = ["top", "right", "bottom", "left"].map((s) => get(k + "-" + s) || "0px");
    if (t === rt && t === b && t === l)
      return t ?? "";
    if (t === b && rt === l)
      return t + " " + rt;
    if (rt === l)
      return t + " " + rt + " " + b;
    return t + " " + rt + " " + b + " " + l;
  }, styles = {}, put = (k, v) => {
    if (v)
      styles[k] = v.length > 120 ? v.slice(0, 117) + "\u2026" : v;
  };
  put("font-family", get("font-family"));
  put("font-size", get("font-size"));
  put("font-weight", get("font-weight"));
  put("line-height", get("line-height"));
  put("color", get("color"));
  const bg = get("background-color");
  if (bg && bg !== "transparent" && bg !== "rgba(0, 0, 0, 0)")
    put("background", bg);
  put("margin", sides("margin"));
  put("padding", sides("padding"));
  put("display", get("display"));
  const radius = get("border-top-left-radius");
  if (radius && radius !== "0px")
    put("border-radius", radius);
  const text = (/^(input|textarea|select)$/.test(el.localName) ? el.getAttribute("placeholder") || el.getAttribute("aria-label") || "" : el.innerText ?? el.textContent ?? "").replace(/\s+/g, " ").trim(), round = (v) => Math.round(v * 10) / 10;
  return {
    selector: annSelector(el),
    tag: el.localName,
    id: el.id || "",
    classes: Array.from(el.classList).slice(0, 12),
    text: text.length > 200 ? text.slice(0, 199) + "\u2026" : text,
    rect: { x: round(r.left), y: round(r.top), width: round(r.width), height: round(r.height) },
    styles,
    source: annSource(el)
  };
}
// Wraithgrid's own overlay (`[data-wg-annotate]`: the pins and the note's card) is not the
// page: its events are left alone, and it is never picked or highlighted.
function annOurs(e) {
  const path = typeof e.composedPath === "function" ? e.composedPath() : [];
  return path.some((n) => n && n.nodeType === 1 && n.hasAttribute("data-wg-annotate"));
}
return (function annPicker(win, post) {
  const doc = win.document;
  let on = !1, hover = null, tracked = {}, style = null, raf = 0, sent = "", count = 0;
  const round = (v) => Math.round(v * 10) / 10, box = (el) => {
    const r = el.getBoundingClientRect();
    return { x: round(r.left), y: round(r.top), width: round(r.width), height: round(r.height) };
  }, viewport = () => ({ width: win.innerWidth, height: win.innerHeight }), label = (el) => {
    let s = el.localName;
    if (el.id)
      s += "#" + el.id;
    else
      Array.from(el.classList).slice(0, 2).forEach((c) => s += "." + c);
    const r = el.getBoundingClientRect();
    return s.slice(0, 80) + "  " + Math.round(r.width) + "\xD7" + Math.round(r.height);
  }, target = (e) => {
    if (annOurs(e))
      return null;
    let t = (typeof e.composedPath === "function" ? e.composedPath() : [])[0] ?? e.target;
    while (t && t.nodeType !== 1)
      t = t.parentNode;
    if (!t || t === doc.documentElement)
      return null;
    return t;
  }, frame = (force, moved) => {
    const rects = {};
    for (const k of Object.keys(tracked)) {
      const t = tracked[k];
      if (!t.el || !t.el.isConnected)
        t.el = annFind(doc, t.selector);
      rects[k] = t.el ? box(t.el) : null;
    }
    const msg = {
      type: "frame",
      viewport: viewport(),
      hover: hover && hover.isConnected ? { rect: box(hover), label: label(hover) } : null,
      rects
    }, json = JSON.stringify(msg);
    if (!force && json === sent)
      return;
    sent = json;
    post(moved ? { ...msg, moved: !0 } : msg);
  }, loop = () => {
    if (!on)
      return;
    frame(!1);
    raf = win.requestAnimationFrame(loop);
  }, block = (e) => {
    if (annOurs(e))
      return;
    e.preventDefault();
    e.stopPropagation();
    e.stopImmediatePropagation();
  }, onOver = (e) => {
    hover = target(e);
    frame(!1);
  }, onMove = (e) => {
    hover = target(e);
    frame(!0, !0);
  }, onOut = (e) => {
    if (!e.relatedTarget)
      hover = null;
  }, onDown = (e) => {
    if (annOurs(e))
      return;
    block(e);
    if (e.button !== 0)
      return;
    const el = target(e);
    if (!el || el === doc.body)
      return;
    const key = "a" + ++count + "-" + Date.now().toString(36), info = annDescribe(el);
    tracked[key] = { el, selector: info.selector };
    post({ type: "pick", key, el: info, viewport: viewport() });
  }, onKey = (e) => {
    if (e.key !== "Escape" || annOurs(e))
      return;
    block(e);
    post({ type: "escape" });
  }, held = ["mousedown", "mouseup", "click", "dblclick", "auxclick", "pointerup", "submit"], start = () => {
    if (!on) {
      on = !0;
      win.addEventListener("pointerover", onOver, !0);
      win.addEventListener("pointermove", onMove, !0);
      win.addEventListener("pointerout", onOut, !0);
      win.addEventListener("pointerdown", onDown, !0);
      win.addEventListener("keydown", onKey, !0);
      for (const t of held)
        win.addEventListener(t, block, !0);
      style = doc.createElement("style");
      style.setAttribute("data-wraithgrid-annotate", "");
      style.textContent = "*,*::before,*::after{cursor:crosshair!important;user-select:none!important}";
      (doc.head || doc.documentElement).appendChild(style);
      raf = win.requestAnimationFrame(loop);
    }
    post({ type: "started" });
    frame(!0);
  }, stop = () => {
    if (!on)
      return;
    on = !1;
    hover = null;
    win.cancelAnimationFrame(raf);
    win.removeEventListener("pointerover", onOver, !0);
    win.removeEventListener("pointermove", onMove, !0);
    win.removeEventListener("pointerout", onOut, !0);
    win.removeEventListener("pointerdown", onDown, !0);
    win.removeEventListener("keydown", onKey, !0);
    for (const t of held)
      win.removeEventListener(t, block, !0);
    if (style)
      style.remove();
    style = null;
  };
  return (cmd) => {
    if (!cmd || typeof cmd !== "object")
      return;
    if (cmd.type === "start")
      start();
    else if (cmd.type === "stop")
      stop();
    else if (cmd.type === "track") {
      const next = {};
      for (const it of Array.isArray(cmd.items) ? cmd.items.slice(0, 50) : []) {
        if (!it || typeof it.key !== "string" || typeof it.selector !== "string")
          continue;
        const had = tracked[it.key];
        next[it.key] = had && had.el && had.el.isConnected ? had : { el: null, selector: it.selector };
      }
      tracked = next;
      frame(!0);
    } else if (cmd.type === "measure")
      frame(!0);
  };
})(window, post)

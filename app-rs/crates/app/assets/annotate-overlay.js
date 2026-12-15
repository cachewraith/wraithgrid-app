// The preview's Annotate overlay (#230; 2.16's AnnotateOverlay in PreviewAnnotate.tsx and
// ui.css `.pv-ann-*`), injected with the picker: the blue hover highlight with the element's
// tag, each note's red box and numbered pin (a click opens its note), and the open note's 280px
// card (number, `tag#id.c1.c2`, a 3-row "What should change here?", Remove, Done). A native
// webview covers anything the app draws over it, so all of it is drawn in the page, in a closed
// shadow root the page's styles can't reach, and so it is in the screenshot too.
// Plain JS: the body of a function taking (win, makePicker, send) and returning the command
// handler; `makePicker(post)` is annotate-picker.js, `send` posts a message to the app.
const doc = win.document;
const CARD_W = 280;
const CARD_H = 168;
let on = false;
let cap = false;
let frame = null;
let notes = [];
let open = null;
let card = null;
let trash = "";
const host = doc.createElement("div");
host.setAttribute("data-wg-annotate", "");
host.style.cssText =
  "all:initial;position:fixed;inset:0;display:block;pointer-events:none;z-index:2147483647";
const root = host.attachShadow({ mode: "closed" });
root.innerHTML =
  "<style>" +
  "*{box-sizing:border-box}" +
  ".hov{position:fixed;display:none;background:rgba(59,130,246,.16);outline:1px solid #3b82f6;border-radius:1px}" +
  ".tag{position:fixed;display:none;max-width:220px;padding:2px 6px;border-radius:4px;background:#111827;color:#e5e7eb;" +
  "font:10.5px/16px ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}" +
  ".box{position:fixed;outline:2px solid #f43f5e;background:rgba(244,63,94,.08)}" +
  ".box.on{outline-offset:1px;background:rgba(244,63,94,.14)}" +
  ".pin{position:fixed;width:24px;height:24px;margin:-12px 0 0 -12px;padding:0;border:2px solid #fff;border-radius:50%;" +
  "background:#f43f5e;color:#fff;font:700 12px/20px system-ui,sans-serif;text-align:center;box-shadow:0 1px 4px rgba(0,0,0,.4);" +
  "cursor:pointer;pointer-events:auto}" +
  ".pin:focus-visible{outline:2px solid #3b82f6;outline-offset:2px}" +
  ".card{position:fixed;width:" + CARD_W + "px;display:flex;flex-direction:column;gap:8px;padding:10px;border-radius:10px;" +
  "background:var(--panel,#262220);color:var(--tx,#eee);box-shadow:var(--shadow,0 8px 30px rgba(0,0,0,.4));" +
  "pointer-events:auto;cursor:auto;font:13px/1.5 system-ui,sans-serif;text-align:left}" +
  ".hd{display:flex;align-items:center;gap:8px;min-width:0;font-size:11.5px}" +
  ".num{flex:none;width:18px;height:18px;border-radius:50%;background:#f43f5e;color:#fff;font-size:11px;font-weight:700;" +
  "line-height:18px;text-align:center}" +
  ".what{min-width:0;color:var(--mu,#aaa);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;" +
  "font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}" +
  ".txt{color:var(--fa,#888)}" +
  "textarea{display:block;width:100%;margin:0;border:0;outline:0;border-radius:8px;background:var(--fill,rgba(255,255,255,.06));" +
  "color:var(--tx,#eee);padding:7px 9px;font:12.5px/1.45 system-ui,sans-serif;resize:none}" +
  "textarea::placeholder{color:var(--fa,#888)}" +
  "textarea:focus{background:var(--fill2,rgba(255,255,255,.1))}" +
  ".acts{display:flex;align-items:center;gap:6px}" +
  ".sp{flex:1}" +
  "button.btn{display:inline-flex;align-items:center;justify-content:center;gap:8px;min-height:32px;margin:0;padding:0 13px;" +
  "border:0;border-radius:8px;background:var(--fill,rgba(255,255,255,.06));color:var(--tx,#eee);" +
  "font:500 13px system-ui,sans-serif;cursor:pointer;white-space:nowrap}" +
  "button.btn:hover{background:var(--fill2,rgba(255,255,255,.1))}" +
  "button.btn.gh{background:transparent;color:var(--mu,#aaa)}" +
  "button.btn.gh:hover{background:var(--fill,rgba(255,255,255,.06));color:var(--tx,#eee)}" +
  "button.btn svg{width:14px;height:14px;flex:none}" +
  "</style><div class='hov'></div><span class='tag'></span><div class='marks'></div>";
const hov = root.querySelector(".hov");
const tag = root.querySelector(".tag");
const marks = root.querySelector(".marks");
const drawn = {};
const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), Math.max(lo, hi));
const place = (el, r) => {
  el.style.left = r.x + "px";
  el.style.top = r.y + "px";
  el.style.width = r.width + "px";
  el.style.height = r.height + "px";
};
const rectOf = (n) => (frame && frame.rects && frame.rects[n.key]) || null;

function mount() {
  if (!host.isConnected) (doc.body || doc.documentElement).appendChild(host);
}

function close() {
  if (card) card.remove();
  card = null;
  open = null;
  layout();
}

function openNote(key) {
  open = key;
  layout();
  if (card) card.querySelector("textarea").focus();
}

/** The open note's card, made again when another note opens (its text is kept in `notes`). */
function makeCard(n, i) {
  const c = doc.createElement("div");
  c.className = "card";
  c.setAttribute("role", "group");
  c.setAttribute("aria-label", "Note " + (i + 1));
  const hd = doc.createElement("div");
  hd.className = "hd";
  const num = doc.createElement("span");
  num.className = "num";
  num.textContent = String(i + 1);
  const what = doc.createElement("span");
  what.className = "what";
  what.title = n.selector;
  what.textContent = n.what;
  if (n.text) {
    const t = doc.createElement("span");
    t.className = "txt";
    t.textContent = " “" + n.text + "”";
    what.appendChild(t);
  }
  hd.append(num, what);
  const box = doc.createElement("textarea");
  box.rows = 3;
  box.placeholder = "What should change here?";
  box.setAttribute("aria-label", "Comment for note " + (i + 1));
  box.value = n.comment || "";
  box.addEventListener("input", () => {
    n.comment = box.value;
    send({ type: "comment", key: n.key, text: box.value });
  });
  box.addEventListener("keydown", (e) => {
    if (e.key === "Escape" || (e.key === "Enter" && !e.shiftKey && !e.isComposing)) {
      e.preventDefault();
      e.stopPropagation();
      close();
    }
  });
  const acts = doc.createElement("div");
  acts.className = "acts";
  const rm = doc.createElement("button");
  rm.type = "button";
  rm.className = "btn gh";
  if (trash) {
    const svg = doc.createElementNS("http://www.w3.org/2000/svg", "svg");
    for (const [k, v] of [["viewBox", "0 0 16 16"], ["fill", "none"], ["stroke", "currentColor"],
      ["stroke-width", "1.5"], ["stroke-linecap", "round"], ["stroke-linejoin", "round"]])
      svg.setAttribute(k, v);
    svg.innerHTML = trash;
    rm.appendChild(svg);
  }
  rm.appendChild(doc.createTextNode("Remove"));
  rm.addEventListener("click", () => {
    notes = notes.filter((x) => x.key !== n.key);
    send({ type: "remove", key: n.key });
    close();
  });
  const sp = doc.createElement("span");
  sp.className = "sp";
  const done = doc.createElement("button");
  done.type = "button";
  done.className = "btn";
  done.textContent = "Done";
  done.addEventListener("click", close);
  acts.append(rm, sp, done);
  c.append(hd, box, acts);
  c.dataset.key = n.key;
  return c;
}

/** Puts everything where the page's last frame says the elements are. */
function layout() {
  const W = win.innerWidth;
  const H = win.innerHeight;
  const show = on;
  const h = show && !cap && frame && frame.hover;
  hov.style.display = h ? "block" : "none";
  tag.style.display = h ? "block" : "none";
  if (h) {
    const r = frame.hover.rect;
    place(hov, r);
    tag.textContent = frame.hover.label;
    tag.style.left = clamp(r.x, 0, W - 220) + "px";
    tag.style.top = (r.y > 24 ? r.y - 22 : r.y + r.height + 4) + "px";
  }
  const keep = {};
  notes.forEach((n, i) => {
    const r = show ? rectOf(n) : null;
    if (!r) return;
    keep[n.key] = true;
    let d = drawn[n.key];
    if (!d) {
      const box = doc.createElement("div");
      box.className = "box";
      const pin = doc.createElement("button");
      pin.type = "button";
      pin.className = "pin";
      pin.addEventListener("click", (e) => {
        e.preventDefault();
        e.stopPropagation();
        if (open === n.key) close();
        else openNote(n.key);
      });
      marks.append(box, pin);
      d = drawn[n.key] = { box, pin };
    }
    place(d.box, r);
    d.box.className = open === n.key && !cap ? "box on" : "box";
    d.pin.style.left = clamp(r.x, 12, W - 12) + "px";
    d.pin.style.top = clamp(r.y, 12, H - 12) + "px";
    d.pin.textContent = String(i + 1);
    d.pin.title = n.comment || "No comment yet";
    d.pin.setAttribute("aria-label", "Note " + (i + 1) + (n.comment ? ": " + n.comment : ""));
  });
  for (const k of Object.keys(drawn)) {
    if (keep[k]) continue;
    drawn[k].box.remove();
    drawn[k].pin.remove();
    delete drawn[k];
  }
  const i = notes.findIndex((n) => n.key === open);
  if (i < 0 && open !== null) open = null;
  if (!show || cap || i < 0) {
    if (card) card.style.display = "none";
    if (i < 0 && card) {
      card.remove();
      card = null;
    }
    return;
  }
  const n = notes[i];
  if (!card || card.dataset.key !== n.key) {
    if (card) card.remove();
    card = makeCard(n, i);
    root.appendChild(card);
  }
  card.style.display = "flex";
  const r = rectOf(n);
  let left = 12;
  let top = 12;
  if (r) {
    const below = r.y + r.height + 10;
    top = below + CARD_H < H ? below : r.y - CARD_H - 10 > 0 ? r.y - CARD_H - 10 : clamp(r.y + 16, 8, H - CARD_H - 8);
    left = clamp(r.x, 8, W - CARD_W - 8);
  }
  card.style.left = left + "px";
  card.style.top = top + "px";
}

const go = makePicker((m) => {
  try {
    if (m.type === "frame") {
      frame = m;
      layout();
    } else if (m.type === "pick") {
      // Shown at once, before the page's next frame says where it is.
      frame = frame || { viewport: m.viewport, hover: null, rects: {} };
      frame.rects = Object.assign({}, frame.rects, { [m.key]: m.el.rect });
    } else if (m.type === "escape" && open !== null) {
      // Esc closes the open note first; the next one stops Annotate.
      close();
      return;
    }
  } catch (e) {}
  send(m);
});

return (c) => {
  if (!c || typeof c !== "object") return;
  if (c.type === "theme") {
    for (const k of ["panel", "tx", "mu", "fa", "fill", "fill2", "shadow"])
      if (typeof c[k] === "string") host.style.setProperty("--" + k, c[k]);
    if (typeof c.trash === "string") trash = c.trash;
    return;
  }
  if (c.type === "track") {
    const items = Array.isArray(c.items) ? c.items.slice(0, 50) : [];
    const had = {};
    for (const n of notes) had[n.key] = n;
    notes = items
      .filter((it) => it && typeof it.key === "string" && typeof it.selector === "string")
      .map((it) => ({
        key: it.key,
        selector: it.selector,
        what: String(it.what || ""),
        text: String(it.text || ""),
        // What is typed here wins over an older copy from the app.
        comment: had[it.key] ? had[it.key].comment : String(it.comment || ""),
      }));
    go({ type: "track", items: notes.map((n) => ({ key: n.key, selector: n.selector })) });
    if (typeof c.open === "string" && notes.some((n) => n.key === c.open)) openNote(c.open);
    else layout();
    return;
  }
  if (c.type === "capture") {
    cap = !!c.on;
    layout();
    return go({ type: "measure" });
  }
  if (c.type === "start") {
    on = true;
    mount();
  } else if (c.type === "stop") {
    on = false;
    if (card) card.remove();
    card = null;
    open = null;
    host.remove();
  }
  go(c);
};

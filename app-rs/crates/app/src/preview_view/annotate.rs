//! Preview Annotate (#195; the Tauri app's #171: `shared/annotate.ts`, `lib/annotate-page.ts`,
//! `PreviewAnnotate.tsx`): click elements of the preview's page to pin notes to them, then send
//! the notes, the page's problems and (on Linux) a screenshot with numbered markers to the chat.
//!
//! The page runs React's picker (`assets/annotate-picker.js`, generated from annotate-page.ts)
//! with a small overlay of our own: a native webview covers anything GPUI draws over it, so
//! the hover box and the numbered pins are drawn in the page (and so they are in the
//! screenshot); the notes' comments are typed in a bar under the page.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use wraithgrid_core::preview::{is_local_url, PreviewFailure};

use super::PreviewView;
use crate::a11y::A11y as _;

/// How many notes one page keeps.
pub const ANNOTATE_MAX: usize = 30;
const SELECTOR_MAX: usize = 600;
const TEXT_MAX: usize = 200;
const COMMENT_MAX: usize = 2000;
/// How long the page gets to answer `start`.
const START_WAIT: Duration = Duration::from_secs(3);

const PICKER: &str = include_str!("../../assets/annotate-picker.js");

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What the picker read off a clicked element (capped: the page is not ours).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picked {
    pub selector: String,
    pub tag: String,
    pub id: String,
    pub classes: Vec<String>,
    pub text: String,
    pub rect: Rect,
    pub styles: Vec<(String, String)>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub key: String,
    pub el: Picked,
}

#[derive(Debug, PartialEq)]
pub enum PickerMsg {
    Started,
    Escape,
    Pick { key: String, el: Box<Picked> },
    Frame { viewport: (f64, f64) },
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && n.abs() <= 1e6)
}

fn rect(v: &Value) -> Option<Rect> {
    let r = Rect {
        x: num(&v["x"])?,
        y: num(&v["y"])?,
        width: num(&v["width"])?,
        height: num(&v["height"])?,
    };
    (r.width >= 0. && r.height >= 0.).then_some(r)
}

fn valid_key(k: &str) -> bool {
    (1..=40).contains(&k.len())
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn picked(v: &Value) -> Option<Picked> {
    let selector = v["selector"].as_str()?;
    if selector.is_empty() || selector.chars().count() > SELECTOR_MAX {
        return None;
    }
    let s = |k: &str, n: usize| cut(v[k].as_str().unwrap_or_default(), n);
    Some(Picked {
        selector: selector.to_string(),
        tag: s("tag", 40),
        id: s("id", 120),
        classes: v["classes"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .take(12)
                    .map(|c| cut(c, 80))
                    .collect()
            })
            .unwrap_or_default(),
        text: s("text", TEXT_MAX),
        rect: rect(&v["rect"])?,
        styles: v["styles"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|v| (cut(k, 40), cut(v, 160))))
                    .take(16)
                    .collect()
            })
            .unwrap_or_default(),
        source: v["source"].as_str().map(|s| cut(s, 400)),
    })
}

/// A message from the page's picker, checked; None for anything else.
pub fn parse_msg(v: &Value) -> Option<PickerMsg> {
    match v["type"].as_str()? {
        "started" | "hello" => Some(PickerMsg::Started),
        "escape" => Some(PickerMsg::Escape),
        "pick" => {
            let key = v["key"].as_str().filter(|k| valid_key(k))?;
            Some(PickerMsg::Pick {
                key: key.to_string(),
                el: Box::new(picked(&v["el"])?),
            })
        }
        "frame" => {
            let vp = &v["viewport"];
            Some(PickerMsg::Frame {
                viewport: (num(&vp["width"]).filter(|w| *w > 0.)?, num(&vp["height"])?),
            })
        }
        _ => None,
    }
}

/// One line, quoted: page text can't start lines of its own in the report.
fn quoted(s: &str, max: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    serde_json::to_string(&cut(&one, max)).unwrap_or_default()
}

/// `<button id="save" class="btn primary">`.
pub fn element_tag(el: &Picked) -> String {
    let tag: String = el
        .tag
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let id = if el.id.is_empty() {
        String::new()
    } else {
        format!(" id={}", quoted(&el.id, 120))
    };
    let cls = if el.classes.is_empty() {
        String::new()
    } else {
        format!(" class={}", quoted(&el.classes.join(" "), 300))
    };
    format!(
        "<{}{id}{cls}>",
        if tag.is_empty() { "element" } else { &tag }
    )
}

/// `https://h:3000/a?b` → `/a?b`.
fn path_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    match rest.find('/') {
        Some(i) => rest[i..].split('#').next().unwrap_or("/").to_string(),
        None => "/".into(),
    }
}

/// The report's console errors and failed requests (`problemLines`).
pub fn problem_lines(errors: &[String], failed: &[PreviewFailure]) -> Vec<String> {
    let mut lines = vec![if errors.is_empty() {
        "Console errors: none".to_string()
    } else {
        "Console errors:".into()
    }];
    for e in errors {
        lines.push(format!(
            "  {}",
            cut(&e.split_whitespace().collect::<Vec<_>>().join(" "), 500)
        ));
    }
    lines.push(if failed.is_empty() {
        "Failed requests: none".into()
    } else {
        "Failed requests:".into()
    });
    for f in failed {
        let at = if is_local_url(&f.url) {
            path_of(&f.url)
        } else {
            f.url.clone()
        };
        lines.push(format!("  {} {at} → {}", f.method, f.result));
    }
    lines
}

/// What "Send to chat" says (`annotationReport`): the chip's label and the text.
pub fn annotation_report(
    url: &str,
    viewport: Option<(f64, f64)>,
    notes: &[(Note, String)],
    errors: &[String],
    failed: &[PreviewFailure],
    shot: bool,
) -> (String, String) {
    let n = |k: usize, one: &str| format!("{k} {one}{}", if k == 1 { "" } else { "s" });
    let vp = viewport
        .map(|(w, h)| format!(" (viewport {}×{})", w.round(), h.round()))
        .unwrap_or_default();
    let mut lines = vec![format!(
        "Annotated preview of {url}{vp}: {}{}",
        n(notes.len(), "note"),
        if shot {
            ", numbered as in the screenshot."
        } else {
            " (no screenshot)."
        }
    )];
    for (i, (note, comment)) in notes.iter().enumerate() {
        let el = &note.el;
        let comment = cut(comment.trim(), COMMENT_MAX);
        lines.push(String::new());
        let mut parts = if comment.is_empty() {
            vec!["(no comment)".to_string()]
        } else {
            comment.lines().map(str::to_string).collect()
        };
        let first = parts.remove(0);
        lines.push(format!("{}. {first}", i + 1));
        for l in parts {
            lines.push(format!("   {l}"));
        }
        lines.push(format!("   Element: {}", element_tag(el)));
        lines.push(format!(
            "   Selector: {}",
            cut(
                &el.selector.split_whitespace().collect::<Vec<_>>().join(" "),
                SELECTOR_MAX
            )
        ));
        if !el.text.is_empty() {
            lines.push(format!("   Text: {}", quoted(&el.text, TEXT_MAX)));
        }
        let r = el.rect;
        lines.push(format!(
            "   Box: x {}, y {}, {}×{} (CSS px in the viewport)",
            r.x.round(),
            r.y.round(),
            r.width.round(),
            r.height.round()
        ));
        let styles = el
            .styles
            .iter()
            .map(|(k, v)| format!("{k} {}", v.split_whitespace().collect::<Vec<_>>().join(" ")))
            .collect::<Vec<_>>()
            .join("; ");
        if !styles.is_empty() {
            lines.push(format!("   Styles: {styles}"));
        }
        if let Some(src) = &el.source {
            lines.push(format!(
                "   Source: {}",
                src.split_whitespace().collect::<Vec<_>>().join(" ")
            ));
        }
    }
    lines.push(String::new());
    lines.extend(problem_lines(errors, failed));
    let label = format!(
        "Preview {} · {} · {} · {}",
        path_of(url),
        n(notes.len(), "note"),
        n(errors.len(), "console error"),
        n(failed.len(), "failed request")
    );
    (label, lines.join("\n"))
}

/// The page's side: the picker, our overlay (hover box, numbered pins, capture mode) and the
/// way messages come back (`window.ipc`); then `cmd`. Set up once per document.
pub fn injection(cmd: &Value) -> String {
    format!(
        r#"(function(){{var w=window;if(!w.__wgAnn){{
var keys=[],cap=false,layer=document.createElement('div');
layer.setAttribute('data-wg-annotate','');
layer.style.cssText='position:fixed;inset:0;pointer-events:none;z-index:2147483647;font:600 13px system-ui,sans-serif';
function put(){{if(!layer.isConnected)(document.body||document.documentElement).appendChild(layer);}}
function el(css,text){{var d=document.createElement('div');d.style.cssText='position:fixed;box-sizing:border-box;'+css;if(text)d.textContent=text;layer.appendChild(d);return d;}}
function draw(m){{if(m.type!=='frame')return;put();layer.textContent='';
keys.forEach(function(k,i){{var r=m.rects&&m.rects[k];if(!r)return;
el('left:'+r.x+'px;top:'+r.y+'px;width:'+r.width+'px;height:'+r.height+'px;border:2px solid #f43f5e;background:rgba(244,63,94,.10)');
el('left:'+Math.max(0,r.x-12)+'px;top:'+Math.max(0,r.y-12)+'px;width:24px;height:24px;border-radius:12px;background:#f43f5e;color:#fff;border:2px solid #fff;display:flex;align-items:center;justify-content:center;box-shadow:0 1px 4px rgba(0,0,0,.35)',String(i+1));}});
if(m.hover&&!cap){{var h=m.hover.rect;el('left:'+h.x+'px;top:'+h.y+'px;width:'+h.width+'px;height:'+h.height+'px;border:1.5px dashed #f43f5e');
el('left:'+h.x+'px;top:'+Math.max(0,h.y-22)+'px;padding:2px 6px;border-radius:4px;background:#f43f5e;color:#fff;font-size:11px;white-space:nowrap',m.hover.label);}}}}
var post=function(m){{try{{draw(m)}}catch(e){{}}window.ipc.postMessage(JSON.stringify({{wgAnnotate:m}}));}};
var go=(function(post){{{PICKER}}})(post);
w.__wgAnn=function(c){{if(c.type==='track')keys=(c.items||[]).map(function(i){{return i.key}});
if(c.type==='capture'){{cap=!!c.on;return go({{type:'measure'}});}}
if(c.type==='stop'){{layer.remove();}}return go(c);}};}}
w.__wgAnn({cmd});}})();"#,
        cmd = cmd
    )
}

/// The notes and where Annotate is (`useAnnotate`).
#[derive(Default)]
pub(super) struct Annotate {
    pub on: bool,
    /// None while the page hasn't answered `start`; Some(false) when it can't be reached.
    pub ready: Option<bool>,
    pub notes: Vec<Note>,
    pub comments: HashMap<String, Entity<InputState>>,
    pub viewport: Option<(f64, f64)>,
    pub sending: bool,
}

impl PreviewView {
    fn page_eval(&self, js: &str, cx: &App) {
        if let Some(w) = &self.webview {
            let _ = w.read(cx).raw().evaluate_script(js);
        }
    }

    fn picker(&self, cmd: Value, cx: &App) {
        self.page_eval(&injection(&cmd), cx);
    }

    fn track(&self, cx: &App) {
        let items: Vec<Value> = self
            .ann
            .notes
            .iter()
            .map(|n| json!({ "key": n.key, "selector": n.el.selector }))
            .collect();
        self.picker(json!({ "type": "track", "items": items }), cx);
    }

    /// Annotate on: the picker starts in the page (again on every new document).
    pub(super) fn annotate_begin(&mut self, cx: &mut Context<Self>) {
        self.ann.ready = None;
        self.picker(json!({ "type": "start" }), cx);
        self.track(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(START_WAIT).await;
            let _ = this.update(cx, |this, cx| {
                if this.ann.on && this.ann.ready.is_none() {
                    this.ann.ready = Some(false);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn annotate_toggle(&mut self, cx: &mut Context<Self>) {
        self.ann.on = !self.ann.on;
        if self.ann.on {
            self.annotate_begin(cx);
        } else {
            self.picker(json!({ "type": "stop" }), cx);
        }
        cx.notify();
    }

    /// A message from the page (`{wgAnnotate: …}`).
    pub(super) fn annotate_msg(&mut self, v: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = parse_msg(v) else { return };
        match m {
            PickerMsg::Started => self.ann.ready = Some(true),
            PickerMsg::Escape => {
                self.ann.on = false;
                self.picker(json!({ "type": "stop" }), cx);
            }
            PickerMsg::Frame { viewport } => self.ann.viewport = Some(viewport),
            PickerMsg::Pick { key, el } => {
                if self.ann.notes.len() >= ANNOTATE_MAX
                    || self.ann.notes.iter().any(|n| n.key == key)
                {
                    return;
                }
                let input = cx
                    .new(|cx| InputState::new(window, cx).placeholder("What should change here?"));
                // The page had the keyboard (it was clicked): the note's field gets it.
                if let Some(w) = &self.webview {
                    let _ = w.read(cx).raw().focus_parent();
                }
                window.focus(&input.focus_handle(cx), cx);
                self.ann.comments.insert(key.clone(), input);
                self.ann.notes.push(Note { key, el: *el });
                self.track(cx);
            }
        }
        cx.notify();
    }

    fn annotate_remove(&mut self, key: &str, cx: &mut Context<Self>) {
        self.ann.notes.retain(|n| n.key != key);
        self.ann.comments.remove(key);
        self.track(cx);
        cx.notify();
    }

    fn annotate_clear(&mut self, cx: &mut Context<Self>) {
        self.ann.notes.clear();
        self.ann.comments.clear();
        self.track(cx);
        cx.notify();
    }

    /// Send to chat: the screenshot with the pins (Linux), the notes and the page's problems.
    fn annotate_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ann.sending || self.ann.notes.is_empty() {
            return;
        }
        self.ann.sending = true;
        // The pins stay, the pointer's box goes for the picture.
        self.picker(json!({ "type": "capture", "on": true }), cx);
        let shot = self.snapshot(cx);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let png = match shot {
                Some(rx) => rx.await.ok().flatten(),
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.picker(json!({ "type": "capture", "on": false }), cx);
                let url = if this.at.is_empty() {
                    this.url.clone().unwrap_or_default()
                } else {
                    this.at.clone()
                };
                let notes: Vec<(Note, String)> = this
                    .ann
                    .notes
                    .iter()
                    .map(|n| {
                        let c = this
                            .ann
                            .comments
                            .get(&n.key)
                            .map(|i| i.read(cx).value().to_string())
                            .unwrap_or_default();
                        (n.clone(), c)
                    })
                    .collect();
                let (label, text) = annotation_report(
                    &url,
                    this.ann.viewport,
                    &notes,
                    &this.errors,
                    &this.failed,
                    png.is_some(),
                );
                cx.emit(super::PreviewViewEvent::Annotated { label, text, png });
                // Sent: the notes go, Annotate stops (`finish`).
                this.ann.sending = false;
                this.ann.notes.clear();
                this.ann.comments.clear();
                this.ann.on = false;
                this.picker(json!({ "type": "stop" }), cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The page as shown, as PNG (Linux: webkit2gtk's snapshot; elsewhere the notes go as text).
    #[cfg(target_os = "linux")]
    fn snapshot(&self, cx: &App) -> Option<futures::channel::oneshot::Receiver<Option<Vec<u8>>>> {
        use webkit2gtk::WebViewExt as _;
        use wry::WebViewExtUnix as _;
        let w = self.webview.as_ref()?;
        let view = w.read(cx).raw().webview();
        let (tx, rx) = futures::channel::oneshot::channel();
        view.snapshot(
            webkit2gtk::SnapshotRegion::Visible,
            webkit2gtk::SnapshotOptions::NONE,
            None::<&gio::Cancellable>,
            move |r| {
                let png = r.ok().and_then(|surface| {
                    let image = cairo::ImageSurface::try_from(surface).ok()?;
                    let mut out = Vec::new();
                    image.write_to_png(&mut out).ok()?;
                    Some(out)
                });
                let _ = tx.send(png);
            },
        );
        Some(rx)
    }

    #[cfg(not(target_os = "linux"))]
    fn snapshot(&self, _: &App) -> Option<futures::channel::oneshot::Receiver<Option<Vec<u8>>>> {
        None
    }

    /// The toolbar's "Annotate" toggle, its count when there are notes.
    pub(super) fn annotate_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let on = self.ann.on;
        let n = self.ann.notes.len();
        div()
            .id("annotate")
            .a11y_button("Annotate")
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .h(px(26.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(6.))
            .text_size(px(12.5))
            .cursor_pointer()
            .when(on, |d| d.bg(theme.secondary))
            .hover(|d| d.bg(theme.secondary))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(
                    "Click elements of the page to comment on them, then send the notes to the chat",
                )
                .build(window, cx)
            })
            .child(crate::icons::react("Annotate", px(14.), theme.muted_foreground).map_or_else(
                || div().into_any_element(),
                |s| s.into_any_element(),
            ))
            .child("Annotate")
            .when(n > 0, |d| {
                d.child(
                    div()
                        .px(px(5.))
                        .rounded_full()
                        .bg(theme.foreground.opacity(0.12))
                        .text_size(px(11.))
                        .child(n.to_string()),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| this.annotate_toggle(cx)))
            .into_any_element()
    }

    /// The bar under the page while Annotate is on or has notes (`AnnotateBar` + the notes).
    pub(super) fn annotate_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ann.on && self.ann.notes.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let mu = theme.muted_foreground;
        let n = self.ann.notes.len();
        let status = match (self.ann.on, self.ann.ready) {
            (true, None) => "Starting Annotate…".to_string(),
            (true, Some(false)) => {
                "Annotate can\u{2019}t reach this page (it may block injected scripts).".into()
            }
            (_, _) if n == 0 => {
                "Click an element to annotate it; Esc stops. Links and buttons don\u{2019}t react meanwhile.".into()
            }
            _ => format!(
                "{n} {}. Click another element to add one; Esc stops.",
                if n == 1 { "note" } else { "notes" }
            ),
        };
        let rows: Vec<AnyElement> = self
            .ann
            .notes
            .iter()
            .enumerate()
            .map(|(i, note)| {
                let key = note.key.clone();
                let label = {
                    let mut s = note.el.tag.clone();
                    if !note.el.id.is_empty() {
                        s.push_str(&format!("#{}", note.el.id));
                    } else if let Some(c) = note.el.classes.first() {
                        s.push_str(&format!(".{c}"));
                    }
                    if !note.el.text.is_empty() {
                        s.push_str(&format!(" “{}”", cut(&note.el.text, 40)));
                    }
                    s
                };
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(20.))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(0xf43f5e))
                            .text_color(white())
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child((i + 1).to_string()),
                    )
                    .child(
                        div()
                            .w(px(180.))
                            .flex_none()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(mu)
                            .font_family(crate::terminal::mono(cx))
                            .child(label),
                    )
                    .children(
                        self.ann
                            .comments
                            .get(&note.key)
                            .map(|i| div().flex_1().min_w_0().child(Input::new(i))),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ann-rm-{}", note.key)))
                            .a11y_button("Remove")
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .text_size(px(12.))
                            .text_color(mu)
                            .cursor_pointer()
                            .hover(|d| d.bg(theme.secondary))
                            .child("Remove")
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.annotate_remove(&key, cx)),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        let sending = self.ann.sending;
        Some(
            div()
                .flex_none()
                .max_h(px(220.))
                .p(px(10.))
                .border_t_1()
                .border_color(theme.border)
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .text_color(mu)
                                .child(status),
                        )
                        .when(n > 0, |d| {
                            d.child(
                                div()
                                    .id("ann-clear")
                                    .a11y_button("Clear")
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .text_size(px(12.5))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme.secondary))
                                    .child("Clear")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.annotate_clear(cx)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("ann-send")
                                    .a11y_button("Send to chat")
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .bg(theme.primary)
                                    .text_color(theme.primary_foreground)
                                    .cursor_pointer()
                                    .child(if sending {
                                        "Sending…"
                                    } else {
                                        "Send to chat"
                                    })
                                    .when(!sending, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.annotate_send(window, cx)
                                        }))
                                    }),
                            )
                        }),
                )
                .child(
                    div()
                        .id("ann-notes")
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .overflow_y_scroll()
                        .children(rows),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        annotation_report, element_tag, parse_msg, problem_lines, Note, Picked, PickerMsg, Rect,
    };
    use serde_json::json;
    use wraithgrid_core::preview::PreviewFailure;

    fn el() -> Picked {
        Picked {
            selector: "#save".into(),
            tag: "button".into(),
            id: "save".into(),
            classes: vec!["btn".into(), "primary".into()],
            text: "Save   now".into(),
            rect: Rect {
                x: 10.4,
                y: 20.,
                width: 80.,
                height: 32.6,
            },
            styles: vec![("color".into(), "rgb(0, 0, 0)".into())],
            source: Some("src/App.tsx:12".into()),
        }
    }

    #[test]
    fn messages_are_checked() {
        assert_eq!(
            parse_msg(&json!({"type": "started"})),
            Some(PickerMsg::Started)
        );
        let pick = json!({"type": "pick", "key": "n1", "el": {
            "selector": "#save", "tag": "button", "id": "save", "classes": ["btn"], "text": "Save",
            "rect": {"x": 1, "y": 2, "width": 3, "height": 4}, "styles": {}, "source": null}});
        assert!(matches!(parse_msg(&pick), Some(PickerMsg::Pick { .. })));
        let mut bad = pick.clone();
        bad["key"] = json!("no spaces allowed");
        assert_eq!(parse_msg(&bad), None);
        let mut bad = pick;
        bad["el"]["rect"]["width"] = json!(-1);
        assert_eq!(parse_msg(&bad), None);
        assert_eq!(parse_msg(&json!({"type": "nope"})), None);
    }

    #[test]
    fn the_report_as_in_annotate_ts() {
        assert_eq!(
            element_tag(&el()),
            r#"<button id="save" class="btn primary">"#
        );
        let notes = vec![(
            Note {
                key: "n1".into(),
                el: el(),
            },
            "Make it green\nand bigger".into(),
        )];
        let failed = vec![PreviewFailure {
            method: "GET".into(),
            url: "http://localhost:3000/api/x?y=1".into(),
            result: "404".into(),
        }];
        let (label, text) = annotation_report(
            "http://localhost:3000/settings",
            Some((1280., 720.)),
            &notes,
            &[],
            &failed,
            true,
        );
        assert_eq!(
            label,
            "Preview /settings · 1 note · 0 console errors · 1 failed request"
        );
        assert!(text.starts_with(
            "Annotated preview of http://localhost:3000/settings (viewport 1280×720): 1 note, numbered as in the screenshot."
        ));
        assert!(text.contains("\n1. Make it green\n   and bigger\n   Element: <button id=\"save\" class=\"btn primary\">"));
        assert!(text.contains("   Text: \"Save now\""));
        assert!(text.contains("   Box: x 10, y 20, 80×33 (CSS px in the viewport)"));
        assert!(text.contains("   Source: src/App.tsx:12"));
        assert!(text.ends_with("Console errors: none\nFailed requests:\n  GET /api/x?y=1 → 404"));
        assert_eq!(
            problem_lines(&[], &[]),
            vec!["Console errors: none", "Failed requests: none"]
        );
    }
}

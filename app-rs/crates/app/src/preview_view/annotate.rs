//! Preview Annotate (#195; the Tauri app's #171: `shared/annotate.ts`, `lib/annotate-page.ts`,
//! `PreviewAnnotate.tsx`): click elements of the preview's page to pin notes to them, then send
//! the notes, the page's problems and a screenshot with the numbered markers to the chat.
//!
//! The page runs the picker (`assets/annotate-picker.js`, plain JS kept as the source since #211)
//! inside an overlay of our own (`assets/annotate-overlay.js`): a native webview covers anything
//! GPUI draws over it, so the hover highlight, the numbered pins and each note's card (#230) are
//! drawn in the page, and so the pins are in the screenshot (`shot.rs`).

use crate::tokens::cpx;
use std::collections::HashMap;
use std::time::Duration;
use wraithgrid_i18n::{t, tn};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use wraithgrid_core::preview::{is_local_url, PreviewFailure};

use super::PreviewView;

/// How many notes one page keeps.
pub const ANNOTATE_MAX: usize = 30;
const SELECTOR_MAX: usize = 600;
const TEXT_MAX: usize = 200;
const COMMENT_MAX: usize = 2000;
/// How long the page gets to answer `start`.
const START_WAIT: Duration = Duration::from_secs(3);

/// How long the webview gets to hand over its screenshot.
const SHOT_WAIT: Duration = Duration::from_secs(5);

const PICKER: &str = include_str!("../../assets/annotate-picker.js");
const OVERLAY: &str = include_str!("../../assets/annotate-overlay.js");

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
    Pick {
        key: String,
        el: Box<Picked>,
    },
    Frame {
        viewport: (f64, f64),
    },
    /// What was typed in a note's card.
    Comment {
        key: String,
        text: String,
    },
    /// A note's card's Remove.
    Remove {
        key: String,
    },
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
        "comment" => Some(PickerMsg::Comment {
            key: v["key"].as_str().filter(|k| valid_key(k))?.to_string(),
            text: cut(v["text"].as_str()?, COMMENT_MAX),
        }),
        "remove" => Some(PickerMsg::Remove {
            key: v["key"].as_str().filter(|k| valid_key(k))?.to_string(),
        }),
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

/// The note's line in its card (`NoteCard`'s `what` and text): `button#save`, `div.card.big`,
/// and the element's first 40 characters of text.
pub fn note_label(el: &Picked) -> (String, String) {
    let mut what = el.tag.clone();
    if !el.id.is_empty() {
        what.push('#');
        what.push_str(&el.id);
    } else if !el.classes.is_empty() {
        what.push('.');
        what.push_str(
            &el.classes
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join("."),
        );
    }
    (what, cut(&el.text, 40))
}

/// A colour as CSS (`rgba(…)`), for the overlay drawn in the page.
pub(super) fn css(c: Hsla) -> String {
    let c = c.to_rgb();
    format!(
        "rgba({},{},{},{:.3})",
        (c.r * 255.).round(),
        (c.g * 255.).round(),
        (c.b * 255.).round(),
        c.a
    )
}

/// The page's side: the overlay (`assets/annotate-overlay.js`: hover highlight, pins, the
/// note's card, capture mode) around the picker, and the way messages come back
/// (`window.ipc`); then `cmd`. Set up once per document.
pub fn injection(cmd: &Value) -> String {
    format!(
        "(function(){{var w=window;if(!w.__wgAnn){{\
var send=function(m){{try{{window.ipc.postMessage(JSON.stringify({{wgAnnotate:m}}))}}catch(e){{}}}};\
w.__wgAnn=(function(win,makePicker,send){{\n{OVERLAY}\n}})(window,function(post){{\n{PICKER}\n}},send);}}\
w.__wgAnn({cmd});}})();"
    )
}

/// The notes and where Annotate is (`useAnnotate`); the open note's card lives in the page.
#[derive(Default)]
pub(super) struct Annotate {
    pub on: bool,
    /// None while the page hasn't answered `start`; Some(false) when it can't be reached.
    pub ready: Option<bool>,
    pub notes: Vec<Note>,
    /// What was typed in each note's card, as the page last said.
    pub comments: HashMap<String, String>,
    pub viewport: Option<(f64, f64)>,
    pub sending: bool,
}

impl PreviewView {
    fn page_eval(&self, js: &str, cx: &App) {
        if let Some(w) = self.page.as_ref().and_then(|p| p.raw(cx)) {
            let _ = w.evaluate_script(js);
        }
    }

    pub(super) fn picker(&self, cmd: Value, cx: &App) {
        self.page_eval(&injection(&cmd), cx);
    }

    /// The notes to the page, with the note whose card opens (`open`).
    fn track(&self, open: Option<&str>, cx: &App) {
        let items: Vec<Value> = self
            .ann
            .notes
            .iter()
            .map(|n| {
                let (what, text) = note_label(&n.el);
                json!({
                    "key": n.key,
                    "selector": n.el.selector,
                    "what": what,
                    "text": text,
                    "comment": self.ann.comments.get(&n.key).cloned().unwrap_or_default(),
                })
            })
            .collect();
        self.picker(json!({ "type": "track", "items": items, "open": open }), cx);
    }

    /// The card's colours (`.pv-ann-card`: `--panel`, `--tx`, `--shadow-pop` …) and its
    /// Remove icon, from the app's theme.
    fn theme_cmd(cx: &App) -> Value {
        let t = cx.theme();
        let edge = css(t.foreground.opacity(0.1));
        let shadow = if t.mode.is_dark() {
            format!("0 0 0 .5px {edge},0 4px 12px rgba(0,0,0,.16),0 24px 60px -14px rgba(0,0,0,.5)")
        } else {
            format!("0 0 0 1px {edge},0 3px 10px rgba(0,0,0,.06),0 24px 56px -16px rgba(0,0,0,.22)")
        };
        json!({
            "type": "theme",
            "panel": css(t.popover),
            "tx": css(t.foreground),
            "mu": css(t.muted_foreground),
            "fa": css(t.muted_foreground.opacity(0.72)),
            "fill": css(t.foreground.opacity(0.06)),
            "fill2": css(t.foreground.opacity(0.105)),
            "shadow": shadow,
            "trash": crate::icons_svg::icon_body("Trash").unwrap_or_default(),
        })
    }

    /// Annotate on: the picker starts in the page (again on every new document).
    pub(super) fn annotate_begin(&mut self, cx: &mut Context<Self>) {
        self.ann.ready = None;
        self.picker(Self::theme_cmd(cx), cx);
        self.picker(json!({ "type": "start" }), cx);
        self.track(None, cx);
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
    pub(super) fn annotate_msg(&mut self, v: &Value, cx: &mut Context<Self>) {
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
                self.ann.notes.push(Note {
                    key: key.clone(),
                    el: *el,
                });
                // Its card opens in the page, its box focused (the page has the keyboard).
                self.track(Some(&key), cx);
            }
            PickerMsg::Comment { key, text } => {
                if self.ann.notes.iter().any(|n| n.key == key) {
                    self.ann.comments.insert(key, text);
                }
            }
            PickerMsg::Remove { key } => return self.annotate_remove(&key, cx),
        }
        cx.notify();
    }

    fn annotate_remove(&mut self, key: &str, cx: &mut Context<Self>) {
        self.ann.notes.retain(|n| n.key != key);
        self.ann.comments.remove(key);
        self.track(None, cx);
        cx.notify();
    }

    fn annotate_clear(&mut self, cx: &mut Context<Self>) {
        self.ann.notes.clear();
        self.ann.comments.clear();
        self.track(None, cx);
        cx.notify();
    }

    /// The page as shown, as PNG (`api.preview.capture`), with the notes' boxes and pins in it
    /// but not the pointer's highlight or an open card; None where the platform can't (then
    /// the report goes as text). `then` gets it on the UI thread.
    pub(super) fn capture_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<Vec<u8>>, &mut Context<Self>) + 'static,
    ) {
        let marked = self.ann.on;
        if marked {
            self.picker(json!({ "type": "capture", "on": true }), cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            // The page draws once without the highlight and the card first.
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let Ok(rx) = this.update(cx, |this, cx| {
                let page = this.page.as_ref()?.raw(cx)?;
                super::shot::capture(page)
            }) else {
                return;
            };
            let png = match rx {
                Some(rx) => {
                    let timer = cx.background_executor().timer(SHOT_WAIT);
                    match futures::future::select(rx, Box::pin(timer)).await {
                        futures::future::Either::Left((r, _)) => r.ok().flatten(),
                        futures::future::Either::Right(_) => None,
                    }
                }
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                if marked {
                    this.picker(json!({ "type": "capture", "on": false }), cx);
                }
                then(this, png, cx);
            });
        })
        .detach();
    }

    /// Send to chat: the screenshot with the pins, the notes and the page's problems.
    fn annotate_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ann.sending || self.ann.notes.is_empty() {
            return;
        }
        self.ann.sending = true;
        self.capture_page(window, cx, |this, png, cx| {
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
                    let c = this.ann.comments.get(&n.key).cloned().unwrap_or_default();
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
            this.track(None, cx);
            this.picker(json!({ "type": "stop" }), cx);
            cx.notify();
        });
        cx.notify();
    }

    /// The toolbar's "Annotate" toggle, its count when there are notes.
    pub(super) fn annotate_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let on = self.ann.on;
        let n = self.ann.notes.len();
        // `.btn.gh.pv-ann-btn` (`.on`: the selection fill), with `.pv-ann-count`.
        crate::page::btn(
            "annotate",
            t!("Annotate"),
            Some("Annotate"),
            crate::page::Btn::Ghost,
            false,
            true,
            cx,
        )
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .when(on, |d| d.bg(theme.list_active).text_color(theme.foreground))
        .tooltip(|window, cx| {
            crate::tooltip::tip(t!(
                "Click elements of the page to comment on them, then send the notes to the chat"
            ))
            .build(window, cx)
        })
        .when(n > 0, |d| {
            d.child(
                div()
                    .id("pv-ann-count")
                    .aria_label(tn!(n, "{n} note", "{n} notes"))
                    .min_w(cpx(16.))
                    .px(cpx(4.))
                    .rounded(crate::tokens::r2())
                    .bg(rgb(0xf43f5e))
                    .text_color(white())
                    .font_family(crate::terminal::mono(cx))
                    .text_size(cpx(12.))
                    .line_height(cpx(16.))
                    .text_center()
                    .child(n.to_string()),
            )
        })
        .on_click(cx.listener(|this, _, _, cx| this.annotate_toggle(cx)))
        .into_any_element()
    }

    /// `AnnotateBar`: under the toolbar while Annotate is on: what to do, Clear, Send to chat.
    pub(super) fn annotate_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ann.on {
            return None;
        }
        let theme = cx.theme().clone();
        let n = self.ann.notes.len();
        let failed = self.ann.ready == Some(false);
        let status = match self.ann.ready {
            Some(false) => {
                t!("Annotate can\u{2019}t reach this page (it may block injected scripts).")
                    .to_string()
            }
            None => t!("Starting Annotate…").into(),
            _ if n == 0 => t!(
                "Click an element to annotate it; Esc stops. Links and buttons \
                            don\u{2019}t react meanwhile."
            )
            .into(),
            _ => tn!(
                n,
                "{n} note. Click another element to add one; Esc stops.",
                "{n} notes. Click another element to add one; Esc stops."
            ),
        };
        let sending = self.ann.sending;
        let can_send = n > 0 && !sending;
        Some(
            div()
                .id("pv-ann-bar")
                .role(Role::Status)
                .flex_none()
                .flex()
                .items_center()
                .gap(cpx(8.))
                .pl(cpx(14.))
                .pr(cpx(8.))
                .py(cpx(6.))
                .border_b_1()
                .border_color(theme.foreground.opacity(0.08))
                .text_size(cpx(12.))
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .when(failed, |d| {
                            d.font_family(crate::terminal::mono(cx))
                                .text_size(cpx(12.))
                                .text_color(theme.danger)
                        })
                        .child(status),
                )
                .when(n > 0, |d| {
                    d.child(
                        crate::page::btn(
                            "ann-clear",
                            t!("Clear"),
                            None,
                            crate::page::Btn::Ghost,
                            false,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.annotate_clear(cx))),
                    )
                })
                .child(
                    crate::page::btn(
                        "ann-send",
                        if sending {
                            t!("Sending…")
                        } else {
                            t!("Send to chat")
                        },
                        None,
                        crate::page::Btn::Primary,
                        false,
                        can_send,
                        cx,
                    )
                    .when(can_send, |d| {
                        d.on_click(
                            cx.listener(|this, _, window, cx| this.annotate_send(window, cx)),
                        )
                    }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        annotation_report, element_tag, injection, note_label, parse_msg, problem_lines, Note,
        Picked, PickerMsg, Rect,
    };
    use serde_json::json;
    use wraithgrid_core::preview::PreviewFailure;

    #[test]
    fn the_cards_line_as_in_note_card() {
        // `tag#id` when it has an id, else `tag.c1.c2`; the text cut at 40 characters.
        assert_eq!(
            note_label(&el()),
            ("button#save".into(), "Save   now".into())
        );
        let mut e = el();
        e.id.clear();
        e.classes = vec!["a".into(), "b".into(), "c".into()];
        e.text = "x".repeat(60);
        let (what, text) = note_label(&e);
        assert_eq!(what, "button.a.b");
        assert_eq!(text.chars().count(), 40);
        e.classes.clear();
        assert_eq!(note_label(&e).0, "button");
    }

    #[test]
    fn card_messages_are_checked() {
        assert_eq!(
            parse_msg(&json!({"type": "comment", "key": "a1-x", "text": "Make it green"})),
            Some(PickerMsg::Comment {
                key: "a1-x".into(),
                text: "Make it green".into()
            })
        );
        // A long comment is cut; a bad key or a missing text is refused.
        let long = "y".repeat(5000);
        match parse_msg(&json!({"type": "comment", "key": "k", "text": long})) {
            Some(PickerMsg::Comment { text, .. }) => assert_eq!(text.chars().count(), 2000),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            parse_msg(&json!({"type": "comment", "key": "bad key", "text": "t"})),
            None
        );
        assert_eq!(parse_msg(&json!({"type": "comment", "key": "k"})), None);
        assert_eq!(
            parse_msg(&json!({"type": "remove", "key": "k"})),
            Some(PickerMsg::Remove { key: "k".into() })
        );
        assert_eq!(parse_msg(&json!({"type": "remove", "key": 3})), None);
    }

    #[test]
    fn the_overlay_wraps_the_picker_once_per_document() {
        let js = injection(&json!({"type": "start"}));
        assert!(js.starts_with("(function(){var w=window;if(!w.__wgAnn){"));
        assert!(js.contains("attachShadow({ mode: \"closed\" })"));
        assert!(js.contains("function annPicker(win, post)"));
        assert!(js.ends_with("w.__wgAnn({\"type\":\"start\"});})();"));
    }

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

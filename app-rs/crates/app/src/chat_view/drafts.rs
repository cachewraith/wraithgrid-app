//! Drafts and the prompt stash (`lib/drafts.ts`, `lib/stash.ts`, `StashMenu.tsx`).
//!
//! A chat's unsent box (its text and reply quotes) is kept next to its saved view, as
//! `<chats>/<pane id>.draft.json`: written a moment after each change, read when the chat
//! opens, removed on send and when the chat is gone for good. Ctrl+S (⌘S) in the box sets
//! its text aside in the stash, one list for every chat (`<chats>/stash.list.json`, newest
//! first); with an empty box it lists them, to put one back. Neither name can be a view's: a
//! pane id has no dot.

use crate::tokens::cpx;
use std::path::{Path, PathBuf};
use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use wraithgrid_chat::compose::{Quote, QUOTES_MAX};

use super::ChatView;
use crate::a11y::A11y as _;

pub const DRAFT_DELAY: Duration = Duration::from_millis(300);
pub const STASH_MAX: usize = 20;
/// One stashed prompt at most this long (characters).
pub const STASH_TEXT_MAX: usize = 100_000;
const STASH_FILE: &str = "stash.list.json";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub quotes: Vec<Quote>,
}

impl Draft {
    fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.quotes.is_empty()
    }
}

/// The draft's file, or None for a pane id that is not a plain token.
fn draft_file(dir: &Path, pane_id: &str) -> Option<PathBuf> {
    let ok = (1..=64).contains(&pane_id.len())
        && pane_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ok.then(|| dir.join(format!("{pane_id}.draft.json")))
}

/// Written whole under another name, then moved over the old one.
fn write_atomic(file: &Path, data: &str) -> std::io::Result<()> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("x");
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// The saved draft, or None when there is none (or it can't be read).
pub fn load_draft(dir: &Path, pane_id: &str) -> Option<Draft> {
    let raw = std::fs::read_to_string(draft_file(dir, pane_id)?).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let text = v["text"].as_str().unwrap_or("").to_string();
    let quotes = v["quotes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|q| {
            Some(Quote {
                text: q["text"].as_str()?.to_string(),
                trimmed: q["trimmed"].as_bool()?,
            })
        })
        .take(QUOTES_MAX)
        .collect();
    let d = Draft { text, quotes };
    (!d.is_empty()).then_some(d)
}

/// Saves it; an empty draft removes the file.
pub fn save_draft(dir: &Path, pane_id: &str, d: &Draft) {
    let Some(file) = draft_file(dir, pane_id) else {
        return;
    };
    if d.is_empty() {
        let _ = std::fs::remove_file(file);
        return;
    }
    let data = json!({
        "text": d.text,
        "quotes": d.quotes.iter().map(|q| json!({"text": q.text, "trimmed": q.trimmed})).collect::<Vec<_>>(),
    });
    if let Err(e) = write_atomic(&file, &data.to_string()) {
        eprintln!("[wraithgrid] could not save the draft of {pane_id}: {e}");
    }
}

/// The chat is gone for good: its draft goes with its view.
pub fn delete_draft(dir: &Path, pane_id: &str) {
    if let Some(file) = draft_file(dir, pane_id) {
        let _ = std::fs::remove_file(file);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stashed {
    pub id: String,
    pub text: String,
    pub at: i64,
}

pub fn read_stash(dir: &Path) -> Vec<Stashed> {
    let Ok(raw) = std::fs::read_to_string(dir.join(STASH_FILE)) else {
        return Vec::new();
    };
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            Some(Stashed {
                id: s["id"].as_str()?.to_string(),
                text: s["text"].as_str()?.to_string(),
                at: s["at"].as_i64()?,
            })
        })
        .filter(|s| !s.text.trim().is_empty())
        .take(STASH_MAX)
        .collect()
}

fn write_stash(dir: &Path, list: &[Stashed]) {
    let file = dir.join(STASH_FILE);
    if list.is_empty() {
        let _ = std::fs::remove_file(file);
        return;
    }
    let data: Vec<_> = list
        .iter()
        .map(|s| json!({"id": s.id, "text": s.text, "at": s.at}))
        .collect();
    if let Err(e) = write_atomic(&file, &serde_json::Value::from(data).to_string()) {
        eprintln!("[wraithgrid] could not save the stash: {e}");
    }
}

/// Puts `text` first (the same text already there moves up); the oldest past the limit go.
pub fn push_stash(dir: &Path, text: &str, now: i64) -> Vec<Stashed> {
    let body: String = text.chars().take(STASH_TEXT_MAX).collect();
    if body.trim().is_empty() {
        return read_stash(dir);
    }
    let id = format!(
        "{now:x}{:04x}",
        (now as u64).wrapping_mul(2_654_435_761) & 0xffff
    );
    let mut list = vec![Stashed {
        id,
        text: body.clone(),
        at: now,
    }];
    list.extend(read_stash(dir).into_iter().filter(|s| s.text != body));
    list.truncate(STASH_MAX);
    write_stash(dir, &list);
    list
}

pub fn drop_stash(dir: &Path, id: &str) -> Vec<Stashed> {
    let list: Vec<Stashed> = read_stash(dir).into_iter().filter(|s| s.id != id).collect();
    write_stash(dir, &list);
    list
}

/// Takes one out to put back in the box: its text and the list left, or None when it is gone.
pub fn take_stash(dir: &Path, id: &str) -> Option<(String, Vec<Stashed>)> {
    let text = read_stash(dir).into_iter().find(|s| s.id == id)?.text;
    Some((text, drop_stash(dir, id)))
}

/// One line for the list: the first non-blank line, cut.
pub fn stash_label(text: &str, max: usize) -> String {
    let t = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if t.chars().count() > max {
        format!("{}…", t.chars().take(max - 1).collect::<String>())
    } else {
        t.to_string()
    }
}

/// `now`, `5m`, `3h`, `2d`, `4w`.
fn ago(then: i64, now: i64) -> String {
    let s = ((now - then) / 1000).max(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=604_799 => format!("{}d", s / 86_400),
        _ => format!("{}w", s / 604_800),
    }
}

/// The chord as this platform writes it.
pub fn stash_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘S"
    } else {
        "Ctrl+S"
    }
}

/// The draft being written, and the stash's list while it is open (with the row picked).
#[derive(Default)]
pub(super) struct Drafts {
    /// The draft as last saved or loaded: no write when it is the same.
    saved: Draft,
    _save: Option<Task<()>>,
    pub stash: Option<(Vec<Stashed>, usize)>,
}

impl ChatView {
    /// What was left unsent in this chat last time, back in the box.
    pub(super) fn load_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = load_draft(&self.views_dir, &self.pane_id) else {
            return;
        };
        self.x.quotes = d.quotes.clone();
        self.drafts.saved = d.clone();
        self.set_box(d.text, None, window, cx);
    }

    fn draft_now(&self, cx: &App) -> Draft {
        Draft {
            text: self.composer.read(cx).value().to_string(),
            quotes: self.x.quotes.clone(),
        }
    }

    /// After a change to the box or its quotes: the draft is written a moment later.
    pub(super) fn draft_changed(&mut self, cx: &mut Context<Self>) {
        let d = self.draft_now(cx);
        if d == self.drafts.saved {
            self.drafts._save = None;
            return;
        }
        self.drafts._save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAFT_DELAY).await;
            let _ = this.update(cx, |this, cx| this.flush_draft(cx));
        }));
    }

    /// Writes the draft now if it changed (a closing pane, the window going).
    pub fn flush_draft(&mut self, cx: &App) {
        self.drafts._save = None;
        let d = self.draft_now(cx);
        if d != self.drafts.saved {
            save_draft(&self.views_dir, &self.pane_id, &d);
            self.drafts.saved = d;
        }
    }

    /// Sent: nothing pending is written after it, and the file goes.
    pub(super) fn clear_draft(&mut self) {
        self.drafts._save = None;
        self.drafts.saved = Draft::default();
        delete_draft(&self.views_dir, &self.pane_id);
    }

    /// Ctrl+S (⌘S): the box's text set aside; with an empty box, the stash's list.
    pub fn stash_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        if text.trim().is_empty() {
            if self.drafts.stash.is_some() {
                self.drafts.stash = None;
            } else {
                self.close_popovers(cx);
                self.menu = None;
                self.drafts.stash = Some((read_stash(&self.views_dir), 0));
            }
        } else {
            push_stash(&self.views_dir, &text, wraithgrid_usage::now_ms());
            self.x.history = Default::default();
            self.set_box(String::new(), None, window, cx);
        }
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    /// One taken back: it goes after whatever was typed since the list opened.
    pub(super) fn unstash(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let got = take_stash(&self.views_dir, id);
        self.drafts.stash = None;
        if let Some((text, _)) = got {
            let typed = self.composer.read(cx).value().to_string();
            let next = if typed.trim().is_empty() {
                text
            } else {
                format!("{typed}\n\n{text}")
            };
            self.x.dismissed = Some(next.clone());
            self.set_box(next, None, window, cx);
        }
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    /// ↑ / ↓ / Enter / Esc / Tab while the list is open. True when taken.
    pub(super) fn stash_nav(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((list, at)) = &mut self.drafts.stash else {
            return false;
        };
        let n = list.len();
        match key {
            "down" if n > 0 => *at = (*at + 1) % n,
            "up" if n > 0 => *at = (*at + n - 1) % n,
            "enter" if n > 0 => {
                let id = list[(*at).min(n - 1)].id.clone();
                self.unstash(&id, window, cx);
            }
            "escape" | "tab" => self.drafts.stash = None,
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The stash's list above the box (`stash-pop`): each prompt's first line and age, ×
    /// deletes; a line on how to use it when empty.
    pub(super) fn stash_menu(&self, max_h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (list, at) = self.drafts.stash.as_ref()?;
        let theme = cx.theme().clone();
        let now = wraithgrid_usage::now_ms();
        let group = SharedString::from("stash-row");
        let rows = list.iter().enumerate().map(|(i, s)| {
            let (pick, del) = (s.id.clone(), s.id.clone());
            let on = i == *at;
            // The whole prompt as its title, cut at 400 characters (`StashMenu.tsx`).
            let tip: SharedString = if s.text.chars().count() > 400 {
                format!("{}…", s.text.chars().take(400).collect::<String>())
            } else {
                s.text.clone()
            }
            .into();
            div()
                .id(SharedString::from(format!("stash-{}", s.id)))
                .group(group.clone())
                .role(Role::MenuItem)
                .aria_label(stash_label(&s.text, 80))
                .aria_selected(on)
                .relative()
                .h(cpx(30.))
                .pl_2()
                .pr(cpx(34.))
                .flex()
                .items_center()
                .gap_2()
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .when(on, |d| d.bg(theme.foreground.opacity(0.07)))
                .child(crate::motion::glow(
                    None,
                    theme.foreground.opacity(0.07),
                    rems(0.375),
                ))
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(stash_label(&s.text, 80)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(ago(s.at, now)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("stash-x-{}", s.id)))
                        .a11y_button(t!(
                            "Delete stashed prompt: {what}",
                            what = stash_label(&s.text, 40)
                        ))
                        .cursor_pointer()
                        .absolute()
                        .right(cpx(4.))
                        .top(cpx(4.))
                        .size(cpx(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(crate::tokens::r2())
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .opacity(0.)
                        .group_hover(group.clone(), |d| d.opacity(1.))
                        .child(crate::motion::glow(None, theme.muted, crate::tokens::r2()))
                        .hover(|d| d.text_color(theme.foreground))
                        .tooltip(|window, cx| crate::tooltip::tip(t!("Delete")).build(window, cx))
                        .child(super::ic::ic("Close", 12., theme.muted_foreground))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let left = drop_stash(&this.views_dir, &del);
                            if let Some((l, at)) = &mut this.drafts.stash {
                                *at = (*at).min(left.len().saturating_sub(1));
                                *l = left;
                            }
                            cx.notify();
                        })),
                )
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some((_, at)) = this.drafts.stash.as_mut().filter(|(_, at)| *at != i) {
                        *at = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.unstash(&pick, window, cx)))
        });
        let body = if list.is_empty() {
            div()
                .px_2()
                .pt(cpx(6.))
                .pb_2()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(t!(
                    "Nothing stashed. {stash_hint} in the message box sets its text aside.",
                    stash_hint = stash_hint()
                ))
                .into_any_element()
        } else {
            div().flex().flex_col().children(rows).into_any_element()
        };
        Some(
            super::pickers::pop_frame("stash-pop", 420., cx)
                // Never past the pane: over the box, or under it (#260).
                .max_h(px(max_h))
                .role(Role::Dialog)
                .aria_label(t!("Stashed prompts"))
                .child(
                    div()
                        .px_2()
                        .pt_1()
                        .pb_1()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(t!("Stashed prompts"))
                        .child(
                            div()
                                .px_1()
                                .rounded(crate::tokens::r1())
                                .border_1()
                                .border_color(theme.border)
                                .child(stash_hint()),
                        ),
                )
                .child(body)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wg-drafts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_draft_comes_back_and_an_empty_one_goes() {
        let d = dir("draft");
        let draft = Draft {
            text: "half a thought".into(),
            quotes: vec![Quote {
                text: "quoted".into(),
                trimmed: false,
            }],
        };
        save_draft(&d, "p-1", &draft);
        assert_eq!(load_draft(&d, "p-1"), Some(draft));
        assert!(d.join("p-1.draft.json").exists());
        save_draft(&d, "p-1", &Draft::default());
        assert!(load_draft(&d, "p-1").is_none());
        assert!(!d.join("p-1.draft.json").exists());
        // Not a pane id: nothing is written.
        save_draft(
            &d,
            "../x",
            &Draft {
                text: "x".into(),
                quotes: vec![],
            },
        );
        assert!(load_draft(&d, "../x").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_stash_keeps_the_newest_first_once_each() {
        let d = dir("stash");
        push_stash(&d, "first", 1_000);
        push_stash(&d, "  ", 1_500);
        push_stash(&d, "second", 2_000);
        let list = push_stash(&d, "first", 3_000);
        assert_eq!(
            list.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
        for i in 0..30 {
            push_stash(&d, &format!("p{i}"), 4_000 + i);
        }
        assert_eq!(read_stash(&d).len(), STASH_MAX);
        let top = read_stash(&d)[0].clone();
        let (text, left) = take_stash(&d, &top.id).unwrap();
        assert_eq!(text, "p29");
        assert_eq!(left.len(), STASH_MAX - 1);
        assert!(take_stash(&d, &top.id).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn labels_are_the_first_line() {
        assert_eq!(stash_label("\n  fix the bug  \nmore", 80), "fix the bug");
        assert_eq!(stash_label("abcdef", 4), "abc…");
        assert_eq!(ago(0, 30_000), "now");
        assert_eq!(ago(0, 7_200_000), "2h");
    }
}

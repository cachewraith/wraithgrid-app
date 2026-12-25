//! The Changes panel's Pull request tab (`GitReview.tsx`), read through the user's own `gh`: the
//! branch's pull request (state, base ← head, description, checks, reviews, comments). It asks
//! gh only when its tab is open, and again on Refresh; without gh (or signed out, or not a
//! GitHub remote) a one-line note says why. Links open in the browser, never in the app. The
//! issues are in `tasks.rs`.

use crate::tokens::cpx;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_i18n::{mark, t, tr};

use wraithgrid_git::{gh_cli, CheckState, GhComment, GhState, GitCli, PrLookup, PrState, PrView};

use super::ui::{self, z, Btn, Pal};
use super::{now_ms, ChangesPanel, Load};

/// `gh`, found on the PATH the app runs with (the login shell's).
pub fn gh() -> GitCli {
    gh_cli(std::env::var("PATH").ok())
}

/// Why the tab has nothing from gh, in one line; None when gh was asked (`ghNote`).
pub fn gh_note(gh: GhState, issues: bool) -> Option<String> {
    match gh {
        GhState::Ready => None,
        GhState::Missing => Some(t!("gh isn\u{2019}t installed, so {issues} can\u{2019}t be read here.", issues = if issues { t!("issues") } else { t!("the pull request") })),
        GhState::SignedOut => Some(
            t!("gh isn\u{2019}t signed in (gh auth status failed). Run gh auth login in a terminal.")
                .into(),
        ),
        GhState::NotGithub => Some(t!("This repository\u{2019}s remote isn\u{2019}t on GitHub, so there are no {issues} to read.", issues = if issues { t!("issues") } else { t!("pull requests") })),
    }
}

fn pr_state_label(s: PrState) -> &'static str {
    match s {
        PrState::Open => t!("Open"),
        PrState::Draft => t!("Draft"),
        PrState::Merged => t!("Merged"),
        PrState::Closed => t!("Closed"),
    }
}

fn check_label(s: CheckState) -> &'static str {
    match s {
        CheckState::Pass => t!("Passed"),
        CheckState::Fail => t!("Failed"),
        CheckState::Pending => t!("Running"),
        CheckState::Skipped => t!("Skipped"),
        CheckState::Neutral => t!("Neutral"),
    }
}

/// `approved` → `Approved`; `changes-requested` → `Changes requested` (`stateWords`).
pub fn state_words(s: &str) -> String {
    let t = s.replace('-', " ");
    let mut c = t.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// "2 failed · 1 running · 5 passed": failures first, then what still runs (`checkSummary`).
pub fn check_summary(states: &[CheckState]) -> String {
    [
        (CheckState::Fail, mark!("failed")),
        (CheckState::Pending, mark!("running")),
        (CheckState::Pass, mark!("passed")),
        (CheckState::Skipped, mark!("skipped")),
        (CheckState::Neutral, mark!("neutral")),
    ]
    .iter()
    .filter_map(|(s, w)| {
        let n = states.iter().filter(|x| *x == s).count();
        (n > 0).then(|| format!("{n} {}", tr(w)))
    })
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// An ISO time from gh as milliseconds, or None when it is empty or unreadable (`ghTime`).
pub fn gh_time(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|t| t.timestamp_millis())
}

pub struct Review {
    pr: Option<Load<Result<PrLookup, String>>>,
    /// Bumped by the pull request's own Refresh, and by a change to it.
    pub(super) pr_nonce: u64,
    pub(super) fix: super::checks::Fix,
    pub(super) threads: super::threads::Threads,
    pub(super) merge: super::merge::Merge,
}

impl Review {
    /// GitHub answered, and the branch has no pull request.
    pub(super) fn none_yet(&self) -> bool {
        let answer = self.pr.as_ref().and_then(|l| l.value.as_ref());
        answer.is_some_and(|r| r.as_ref().is_ok_and(|l| l.pr.is_none()))
    }

    pub fn new() -> Review {
        Review {
            pr: None,
            pr_nonce: 0,
            fix: Default::default(),
            threads: Default::default(),
            merge: Default::default(),
        }
    }

    pub fn reset(&mut self) {
        self.pr = None;
        self.fix.reset();
        self.threads.reset();
        self.merge.reset();
    }

    /// The pull request on screen and the key it was asked under.
    pub(super) fn shown_pr(&self) -> Option<(&str, &PrView)> {
        let l = self.pr.as_ref()?;
        let pr = l.value.as_ref()?.as_ref().ok()?.pr.as_ref()?;
        Some((&l.key, pr))
    }

    /// A newer answer to the same question.
    pub(super) fn show_pr(&mut self, found: Result<PrLookup, String>) {
        if let Some(l) = self.pr.as_mut() {
            l.value = Some(found);
        }
    }
}

/// Whether a link in someone else's text is a web page.
fn web_page(url: &str) -> bool {
    let start = |s: &str| {
        url.get(..s.len())
            .is_some_and(|u| u.eq_ignore_ascii_case(s))
    };
    start("https://") || start("http://")
}

/// Starts `job` for `key` unless that key is already loaded or loading in `slot`.
pub(super) fn fetch<T: Send + 'static>(
    this: &mut ChangesPanel,
    key: String,
    slot: fn(&mut ChangesPanel) -> &mut Option<Load<T>>,
    job: impl FnOnce() -> T + Send + 'static,
    cx: &mut Context<ChangesPanel>,
) {
    if slot(this).as_ref().is_some_and(|l| l.key == key) {
        return;
    }
    *slot(this) = Some(Load {
        key: key.clone(),
        value: None,
    });
    cx.spawn(async move |this, cx| {
        let v = cx.background_spawn(async move { job() }).await;
        let _ = this.update(cx, |this, cx| {
            // A later read may have filled it already (`reload_pr`).
            let ours = |l: &&mut Load<T>| l.key == key && l.value.is_none();
            if let Some(l) = slot(this).as_mut().filter(ours) {
                l.value = Some(v);
                // The pull request is followed by its threads and merge state.
                this.ensure_loads(cx);
                cx.notify();
            }
        });
    })
    .detach();
}

fn pr_slot(p: &mut ChangesPanel) -> &mut Option<Load<Result<PrLookup, String>>> {
    &mut p.review.pr
}

impl ChangesPanel {
    pub(super) fn ensure_review(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        let base = format!("{}:{}", cwd.display(), self.nonce);
        match self.tab {
            super::Tab::Pr => {
                let key = format!("{base}:{:?}:{}", self.status.branch, self.review.pr_nonce);
                fetch(self, key, pr_slot, move || super::merge::read_pr(&cwd), cx);
                self.ensure_work(cx);
            }
            super::Tab::Tasks => self.ensure_tasks(cx),
            _ => {}
        }
    }

    /// A markdown block, its state kept per text.
    pub(super) fn md(&mut self, text: &str, cx: &mut Context<Self>) -> TextView {
        self.md_at("", text, cx)
    }

    /// The same for text that may be on the page twice: `place` tells them apart.
    pub(super) fn md_at(&mut self, place: &str, text: &str, cx: &mut Context<Self>) -> TextView {
        let state = self
            .markdown
            .entry(format!("{place}{text}"))
            .or_insert_with(|| cx.new(|cx| TextViewState::markdown(text, cx)))
            .clone();
        // Other people's words: a link opens only as a web page, never as a file or an app.
        TextView::new(&state)
            .selectable(true)
            .on_link_click(|url, _, _, cx| {
                if web_page(url) {
                    cx.open_url(url);
                }
            })
    }

    pub(super) fn scroll_page(&self, id: &'static str, content: impl IntoElement) -> AnyElement {
        div()
            .id(id)
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .p(z(10.))
            .child(content)
            .into_any_element()
    }

    pub(super) fn pr_body(
        &mut self,
        p: &Pal,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = |text: String| {
            div()
                .flex_1()
                .p(z(10.))
                .child(ui::empty(text, p))
                .into_any_element()
        };
        let Some(r) = self.review.pr.as_ref().and_then(|l| l.value.as_ref()) else {
            return page(t!("Asking GitHub\u{2026}").into());
        };
        let lookup = match r {
            Err(e) => return page(e.clone()),
            Ok(l) => l.clone(),
        };
        if let Some(note) = gh_note(lookup.gh, false) {
            return page(note);
        }
        let Some(pr) = lookup.pr else {
            return page(t!(
                "No pull request for {branch} yet. Pull request below makes one.",
                branch = self.status.branch.as_deref().unwrap_or(t!("this branch"))
            ));
        };
        let content = self.pull_request(&pr, p, cx);
        self.scroll_page("gr-pr", content)
    }

    fn open_button(&self, id: &'static str, url: &str, p: &Pal) -> Option<Stateful<Div>> {
        if url.is_empty() {
            return None;
        }
        let url = url.to_string();
        let tip = SharedString::from(url.clone());
        Some(
            ui::btn(id, t!("Open on GitHub"), Btn::Plain, true, p)
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .on_click(move |_, _, cx| cx.open_url(&url)),
        )
    }

    fn pull_request(&mut self, pr: &PrView, p: &Pal, cx: &mut Context<Self>) -> Div {
        let now = now_ms();
        let state_color = match pr.state {
            PrState::Open => p.ok,
            PrState::Draft => p.mu,
            PrState::Merged => p.acc,
            PrState::Closed => p.err,
        };
        let desc = if pr.body.trim().is_empty() {
            ui::hint(t!("No description."), false, p).into_any_element()
        } else {
            self.md(&pr.body, cx).into_any_element()
        };
        let checks = (!pr.checks.is_empty()).then(|| {
            let states: Vec<CheckState> = pr.checks.iter().map(|c| c.state).collect();
            let fix = self.fix_all(pr, p, cx);
            let rows = pr.checks.iter().enumerate().map(|(i, c)| {
                let color = match c.state {
                    CheckState::Pass => p.ok,
                    CheckState::Fail => p.err,
                    CheckState::Pending => p.cy,
                    _ => p.fa,
                };
                let url = c.url.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .min_h(z(28.))
                    .when(i > 0, |d| d.border_t_1().border_color(p.hair))
                    .child(div().flex_none().size(z(7.)).rounded_full().bg(color))
                    .child({
                        let name = SharedString::from(c.name.clone());
                        div()
                            .id(SharedString::from(format!("gr-cname-{i}")))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .tooltip(move |window, cx| {
                                crate::tooltip::tip(name.clone()).build(window, cx)
                            })
                            .child(c.name.clone())
                    })
                    .child(
                        div()
                            .flex_none()
                            .text_size(z(12.))
                            .text_color(
                                if matches!(c.state, CheckState::Skipped | CheckState::Neutral) {
                                    p.fa
                                } else {
                                    color
                                },
                            )
                            .child(check_label(c.state)),
                    )
                    .children(self.fix_one(i, pr, p, cx))
                    .when_some(url, |d, url| {
                        d.child(
                            ui::btn(
                                SharedString::from(format!("gr-check-{i}")),
                                t!("Details"),
                                Btn::Ghost,
                                true,
                                p,
                            )
                            .tooltip({
                                let tip = SharedString::from(url.clone());
                                move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx)
                            })
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    })
            });
            section(t!("Checks"), pr.checks.len(), p)
                .child(ui::hint(check_summary(&states), false, p))
                .child(fix)
                .child(div().flex().flex_col().children(rows))
        });
        let decision_color = match pr.review_decision.as_deref() {
            Some("approved") => p.ok,
            Some("changes-requested") => p.err,
            Some("review-required") => p.warn,
            _ => p.mu,
        };
        let reviews: Vec<AnyElement> = pr
            .reviews
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let color = match r.state.as_str() {
                    "approved" => p.ok,
                    "changes-requested" => p.err,
                    _ => p.fa,
                };
                let body = (!r.body.trim().is_empty()).then(|| self.md(&r.body, cx));
                div()
                    .py(z(6.))
                    .when(i > 0, |d| d.border_t_1().border_color(p.hair))
                    .child(meta_line(
                        format!("gr-rev-{i}"),
                        &r.author,
                        Some(
                            div()
                                .text_color(color)
                                .child(format!("\u{b7} {}", state_words(&r.state))),
                        ),
                        gh_time(&r.at),
                        now,
                        p,
                    ))
                    .children(body)
                    .into_any_element()
            })
            .collect();
        let comments = self.comments(&pr.comments, now, p, cx);
        let threads = self.threads_section(p, cx);
        let refresh = ui::icon_btn("gr-refresh", "Restart", t!("Refresh"), true, p).on_click(
            cx.listener(|this, _, _, cx| {
                this.review.pr_nonce += 1;
                this.ensure_review(cx);
                cx.notify();
            }),
        );
        div()
            .flex()
            .flex_col()
            .gap(z(10.))
            .px(z(4.))
            .py(cpx(2.))
            .text_size(z(13.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(z(8.))
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(z(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(state_color)
                            .child(pr_state_label(pr.state)),
                    )
                    .child(title_line(&pr.title, pr.number, p)),
            )
            .child(
                div()
                    .id("gr-refs")
                    .flex()
                    .min_w(px(0.))
                    .truncate()
                    .font_family(crate::fonts::mono())
                    .text_size(z(12.))
                    .text_color(p.mu)
                    .tooltip({
                        let tip = SharedString::from(t!(
                            "{head} into {base}",
                            head = pr.head,
                            base = pr.base
                        ));
                        move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx)
                    })
                    .child(format!("{} \u{2190} {}", pr.base, pr.head))
                    .when(pr.mergeable.as_deref() == Some("conflicting"), |d| {
                        d.child(
                            div()
                                .text_color(p.warn)
                                .child(format!(" {}", t!("\u{b7} has conflicts"))),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(z(6.))
                    .children(self.open_button("gr-open", &pr.url, p))
                    .children(self.state_buttons(p, cx))
                    .child(refresh),
            )
            .children(self.merge_section(p, cx))
            .child(section(t!("Description"), 0, p).child(desc))
            .child(checks.unwrap_or_else(|| {
                let none = ui::hint(t!("No checks on this pull request."), false, p);
                section(t!("Checks"), 0, p).child(none)
            }))
            .children(threads)
            .child(
                section(t!("Reviews"), pr.reviews.len(), p)
                    .child(
                        div()
                            .mb(z(6.))
                            .text_size(z(12.))
                            .text_color(decision_color)
                            .child(
                                pr.review_decision
                                    .as_deref()
                                    .map(state_words)
                                    .unwrap_or_else(|| t!("No review decision").into()),
                            ),
                    )
                    .children(reviews),
            )
            .child(section(t!("Comments"), pr.comments.len(), p).child(comments))
    }

    /// "ann · 3h" over each comment's markdown, or "No comments."
    fn comments(
        &mut self,
        list: &[GhComment],
        now: i64,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if list.is_empty() {
            return ui::hint(t!("No comments."), false, p).into_any_element();
        }
        let items: Vec<AnyElement> = list
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let body = (!c.body.trim().is_empty()).then(|| self.md(&c.body, cx));
                div()
                    .py(z(6.))
                    .when(i > 0, |d| d.border_t_1().border_color(p.hair))
                    .child(meta_line(
                        format!("gr-com-{i}"),
                        &c.author,
                        None,
                        gh_time(&c.at),
                        now,
                        p,
                    ))
                    .children(body)
                    .into_any_element()
            })
            .collect();
        div().flex().flex_col().children(items).into_any_element()
    }
}

/// `.gr-sec`: a hairline, a small heading with its count, then the content.
pub(super) fn section(title: &'static str, n: usize, p: &Pal) -> Div {
    div()
        .flex()
        .flex_col()
        .pt(z(8.))
        .border_t_1()
        .border_color(p.hair)
        .child(
            div()
                .flex()
                .items_center()
                .gap(z(6.))
                .mb(z(6.))
                .text_size(z(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.mu)
                .child(title)
                .when(n > 0, |d| {
                    d.child(
                        div()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(p.fa)
                            .child(n.to_string()),
                    )
                }),
        )
}

/// A comment's full date and time, as Settings → Clock has it (its `title`).
fn full_time(at: i64) -> String {
    use chrono::TimeZone as _;
    let h12 = crate::chat_view::prefs::clock() == "12h";
    chrono::Local
        .timestamp_millis_opt(at)
        .single()
        .map_or_else(String::new, |d| {
            d.format(if h12 {
                "%A, %-d %B %Y, %-I:%M:%S %p"
            } else {
                "%A, %-d %B %Y, %H:%M:%S"
            })
            .to_string()
        })
}

/// `.gr-meta`: the author in bold, then how long ago (the full date as its tooltip).
pub(super) fn meta_line(
    id: String,
    author: &str,
    state: Option<Div>,
    at: Option<i64>,
    now: i64,
    p: &Pal,
) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(z(6.))
        .text_size(z(12.))
        .text_color(p.fa)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.mu)
                .child(if author.is_empty() {
                    t!("someone").to_string()
                } else {
                    author.to_string()
                }),
        )
        .children(state)
        .when_some(at, |d, at| {
            let tip = SharedString::from(full_time(at));
            d.child(
                div()
                    .id(SharedString::from(id))
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .child(format!("\u{b7} {}", super::history::ago(at, now))),
            )
        })
}

/// `.gr-title`: the title, then its number, faint.
fn title_line(title: &str, number: u64, p: &Pal) -> Div {
    div()
        .min_w(px(0.))
        .text_size(z(14.))
        .line_height(z(19.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            StyledText::new(format!("{title} #{number}")).with_highlights([(
                title.len() + 1..title.len() + 2 + number.to_string().len(),
                HighlightStyle {
                    color: Some(p.fa),
                    font_weight: Some(FontWeight::NORMAL),
                    ..Default::default()
                },
            )]),
        )
}

#[cfg(test)]
mod tests {
    use super::{check_summary, gh_note, gh_time, state_words, web_page};
    use wraithgrid_git::{CheckState, GhState};

    #[test]
    fn only_web_pages_open_from_other_peoples_text() {
        assert!(web_page("https://acme.test/a") && web_page("HTTP://acme.test"));
        for url in [
            "file:///etc/passwd",
            "smb://x/y",
            "vscode://x",
            "javascript:1",
            "a",
            "",
        ] {
            assert!(!web_page(url), "{url}");
        }
    }

    #[test]
    fn notes_words_and_summaries_read_like_the_react_tabs() {
        assert_eq!(gh_note(GhState::Ready, true), None);
        assert!(gh_note(GhState::Missing, true)
            .unwrap()
            .contains("so issues can"));
        assert!(gh_note(GhState::NotGithub, false)
            .unwrap()
            .ends_with("no pull requests to read."));
        assert_eq!(state_words("changes-requested"), "Changes requested");
        assert_eq!(state_words(""), "");
        use CheckState::*;
        assert_eq!(
            check_summary(&[Pass, Fail, Pending, Pass, Skipped]),
            "1 failed \u{b7} 1 running \u{b7} 2 passed \u{b7} 1 skipped"
        );
        assert_eq!(gh_time("2026-01-02T03:04:05Z"), Some(1_767_323_045_000));
        assert_eq!(gh_time(""), None);
    }
}

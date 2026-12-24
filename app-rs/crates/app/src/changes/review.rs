//! The Changes panel's GitHub tabs (`GitReview.tsx`), read through the user's own `gh`: the
//! branch's pull request (state, base ← head, description, checks, reviews, comments) and the
//! repository's issues (a local search, Open/Closed, one issue with its comments, Start a chat
//! with it in the box). Each asks gh only when its tab is open, and again on Refresh; without
//! gh (or signed out, or not a GitHub remote) a one-line note says why. Links open in the
//! browser, never in the app.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_git::{
    gh_cli, issue_list, issue_view, CheckState, GhComment, GhState, GitCli, IssueList, IssueRow,
    IssueView, PrLookup, PrState, PrView,
};

use super::ui::{self, z, Btn, Pal};
use super::{now_ms, ChangesPanel, Load};

/// `gh`, found on the PATH the app runs with (the login shell's).
pub fn gh() -> GitCli {
    gh_cli(std::env::var("PATH").ok())
}

/// Issues whose number, title, labels or author hold every word of `query` (`filterIssues`).
pub fn filter_issues<'a>(issues: &'a [IssueRow], query: &str) -> Vec<&'a IssueRow> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    issues
        .iter()
        .filter(|i| {
            let hay = std::iter::once(format!("#{}", i.number))
                .chain([i.title.clone(), i.author.clone()])
                .chain(i.labels.iter().cloned())
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect()
}

/// What Start a chat types into the new chat's box, never sent by itself (`issuePrompt`).
pub fn issue_prompt(issue: &IssueView) -> String {
    [
        format!("Work on issue #{}: {}", issue.number, issue.title),
        issue.body.trim().to_string(),
        issue.url.clone(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
}

/// Why the tab has nothing from gh, in one line; None when gh was asked (`ghNote`).
pub fn gh_note(gh: GhState, issues: bool) -> Option<String> {
    match gh {
        GhState::Ready => None,
        GhState::Missing => Some(format!(
            "gh isn\u{2019}t installed, so {} can\u{2019}t be read here.",
            if issues { "issues" } else { "the pull request" }
        )),
        GhState::SignedOut => Some(
            "gh isn\u{2019}t signed in (gh auth status failed). Run gh auth login in a terminal."
                .into(),
        ),
        GhState::NotGithub => Some(format!(
            "This repository\u{2019}s remote isn\u{2019}t on GitHub, so there are no {} to read.",
            if issues { "issues" } else { "pull requests" }
        )),
    }
}

fn pr_state_label(s: PrState) -> &'static str {
    match s {
        PrState::Open => "Open",
        PrState::Draft => "Draft",
        PrState::Merged => "Merged",
        PrState::Closed => "Closed",
    }
}

fn check_label(s: CheckState) -> &'static str {
    match s {
        CheckState::Pass => "Passed",
        CheckState::Fail => "Failed",
        CheckState::Pending => "Running",
        CheckState::Skipped => "Skipped",
        CheckState::Neutral => "Neutral",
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
        (CheckState::Fail, "failed"),
        (CheckState::Pending, "running"),
        (CheckState::Pass, "passed"),
        (CheckState::Skipped, "skipped"),
        (CheckState::Neutral, "neutral"),
    ]
    .iter()
    .filter_map(|(s, w)| {
        let n = states.iter().filter(|x| *x == s).count();
        (n > 0).then(|| format!("{n} {w}"))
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
    issues: Option<Load<Result<IssueList, String>>>,
    issue: Option<Load<Result<IssueView, String>>>,
    open: Option<u64>,
    closed: bool,
    query: Entity<InputState>,
    /// Bumped by the pull request's own Refresh, and by a change to it.
    pub(super) pr_nonce: u64,
    start_error: Option<String>,
    pub(super) fix: super::checks::Fix,
    pub(super) threads: super::threads::Threads,
    pub(super) merge: super::merge::Merge,
}

impl Review {
    pub fn new(window: &mut Window, cx: &mut Context<ChangesPanel>) -> (Review, Vec<Subscription>) {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search issues"));
        let sub = cx.subscribe(&query, |this: &mut ChangesPanel, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                cx.notify();
            }
            let _ = this;
        });
        (
            Review {
                pr: None,
                issues: None,
                issue: None,
                open: None,
                closed: false,
                query,
                pr_nonce: 0,
                start_error: None,
                fix: Default::default(),
                threads: Default::default(),
                merge: Default::default(),
            },
            vec![sub],
        )
    }

    pub fn reset(&mut self) {
        self.pr = None;
        self.issues = None;
        self.issue = None;
        self.open = None;
        self.start_error = None;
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
fn issues_slot(p: &mut ChangesPanel) -> &mut Option<Load<Result<IssueList, String>>> {
    &mut p.review.issues
}
fn issue_slot(p: &mut ChangesPanel) -> &mut Option<Load<Result<IssueView, String>>> {
    &mut p.review.issue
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
            super::Tab::Issues => match self.review.open {
                Some(n) => {
                    let key = format!("{}:{n}", cwd.display());
                    fetch(
                        self,
                        key,
                        issue_slot,
                        move || issue_view(&GitCli::default(), &gh(), &cwd, n),
                        cx,
                    );
                }
                None => {
                    let closed = self.review.closed;
                    let key = format!("{base}:{closed}");
                    fetch(
                        self,
                        key,
                        issues_slot,
                        move || issue_list(&GitCli::default(), &gh(), &cwd, closed),
                        cx,
                    );
                }
            },
            _ => {}
        }
    }

    /// A markdown block, its state kept per text.
    fn md(&mut self, text: &str, cx: &mut Context<Self>) -> TextView {
        self.md_at("", text, cx)
    }

    /// The same for text that may be on the page twice: `place` tells them apart.
    pub(super) fn md_at(&mut self, place: &str, text: &str, cx: &mut Context<Self>) -> TextView {
        let state = self
            .markdown
            .entry(format!("{place}{text}"))
            .or_insert_with(|| cx.new(|cx| TextViewState::markdown(text, cx)))
            .clone();
        TextView::new(&state).selectable(true)
    }

    fn scroll_page(&self, id: &'static str, content: impl IntoElement) -> AnyElement {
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
            return page("Asking GitHub\u{2026}".into());
        };
        let lookup = match r {
            Err(e) => return page(e.clone()),
            Ok(l) => l.clone(),
        };
        if let Some(note) = gh_note(lookup.gh, false) {
            return page(note);
        }
        let Some(pr) = lookup.pr else {
            return page(format!(
                "No pull request for {} yet. Pull request below makes one.",
                self.status.branch.as_deref().unwrap_or("this branch")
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
            ui::btn(id, "Open on GitHub", Btn::Plain, true, p)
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
            ui::hint("No description.", false, p).into_any_element()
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
                            .text_size(z(11.5))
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
                                "Details",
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
            section("Checks", pr.checks.len(), p)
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
        let refresh = ui::icon_btn("gr-refresh", "Restart", "Refresh", true, p).on_click(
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
            .py(px(2.))
            .text_size(z(12.5))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(z(8.))
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(z(11.5))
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
                    .font_family(crate::fonts::MONO)
                    .text_size(z(11.5))
                    .text_color(p.mu)
                    .tooltip({
                        let tip = SharedString::from(format!("{} into {}", pr.head, pr.base));
                        move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx)
                    })
                    .child(format!("{} \u{2190} {}", pr.base, pr.head))
                    .when(pr.mergeable.as_deref() == Some("conflicting"), |d| {
                        d.child(div().text_color(p.warn).child(" \u{b7} has conflicts"))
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
            .child(section("Description", 0, p).child(desc))
            .child(checks.unwrap_or_else(|| {
                let none = ui::hint("No checks on this pull request.", false, p);
                section("Checks", 0, p).child(none)
            }))
            .children(threads)
            .child(
                section("Reviews", pr.reviews.len(), p)
                    .child(
                        div()
                            .mb(z(6.))
                            .text_size(z(12.))
                            .text_color(decision_color)
                            .child(
                                pr.review_decision
                                    .as_deref()
                                    .map(state_words)
                                    .unwrap_or_else(|| "No review decision".into()),
                            ),
                    )
                    .children(reviews),
            )
            .child(section("Comments", pr.comments.len(), p).child(comments))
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
            return ui::hint("No comments.", false, p).into_any_element();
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

    pub(super) fn issues_body(
        &mut self,
        p: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(n) = self.review.open {
            let content = self.issue(n, p, window, cx);
            return self.scroll_page("gr-issue", content);
        }
        let closed = self.review.closed;
        let bar = div()
            .flex()
            .items_center()
            .gap(z(6.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(&self.review.query).small()),
            )
            .child(
                [(false, "Open"), (true, "Closed")].into_iter().fold(
                    ui::seg("gr-states", p)
                        .role(Role::Group)
                        .aria_label("Issue state"),
                    |seg, (c, label)| {
                        seg.child(
                            ui::seg_btn(
                                SharedString::from(format!("gr-state-{label}")),
                                label,
                                closed == c,
                                8.,
                                12.,
                                p,
                            )
                            .role(Role::Button)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.review.closed = c;
                                    this.ensure_review(cx);
                                    cx.notify();
                                },
                            )),
                        )
                    },
                ),
            );
        let query = self.review.query.read(cx).value().to_string();
        let r = self.review.issues.as_ref().and_then(|l| l.value.as_ref());
        let body: AnyElement = match r {
            None => ui::empty("Asking GitHub\u{2026}", p).into_any_element(),
            Some(Err(e)) => ui::empty(e.clone(), p).into_any_element(),
            Some(Ok(list)) => match gh_note(list.gh, true) {
                Some(note) => ui::empty(note, p).into_any_element(),
                None => {
                    let shown = filter_issues(&list.issues, &query);
                    if shown.is_empty() {
                        ui::empty(
                            if query.trim().is_empty() {
                                format!("No {} issues.", if closed { "closed" } else { "open" })
                            } else {
                                "No issue matches.".into()
                            },
                            p,
                        )
                        .into_any_element()
                    } else {
                        let now = now_ms();
                        let hover = p.hover;
                        let rows = shown.into_iter().enumerate().map(|(i, it)| {
                            let n = it.number;
                            let when = gh_time(&it.updated_at)
                                .map(|t| format!(" \u{b7} {}", super::history::ago(t, now)))
                                .unwrap_or_default();
                            div()
                                .id(SharedString::from(format!("gr-issue-{n}")))
                                .role(Role::Button)
                                .aria_label(format!("#{n} {}", it.title))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .w_full()
                                .px(z(6.))
                                .py(z(7.))
                                .when(i > 0, |d| d.border_t_1().border_color(p.hair))
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .child(div().text_color(p.fa).child(format!("#{n}\u{a0}")))
                                        .child(it.title.clone()),
                                )
                                .child(
                                    labels(&it.labels, p)
                                        .child(div().child(format!("{}{when}", it.author))),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.review.open = Some(n);
                                    this.review.start_error = None;
                                    this.ensure_review(cx);
                                    cx.notify();
                                }))
                        });
                        div().flex().flex_col().children(rows).into_any_element()
                    }
                }
            },
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(z(10.))
            .px(z(4.))
            .py(px(2.))
            .text_size(z(12.5))
            .child(bar)
            .child(body);
        self.scroll_page("gr-issues", content)
    }

    fn issue(&mut self, n: u64, p: &Pal, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mu = p.mu;
        let tx = p.tx;
        let back = div()
            .id("gr-back")
            .role(Role::Button)
            .aria_label("Issues")
            .flex()
            .items_center()
            .gap(z(4.))
            .px(z(4.))
            .py(px(2.))
            .text_size(z(12.))
            .text_color(mu)
            .cursor_pointer()
            .hover(move |s| s.text_color(tx))
            .children(crate::icons::react("Chevron", z(14.), mu).map(|s| {
                s.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
            }))
            .child("Issues")
            .on_click(cx.listener(|this, _, _, cx| {
                this.review.open = None;
                this.ensure_review(cx);
                cx.notify();
            }));
        let frame = div()
            .flex()
            .flex_col()
            .gap(z(10.))
            .px(z(4.))
            .py(px(2.))
            .text_size(z(12.5))
            .child(div().flex().child(back));
        let Some(r) = self.review.issue.as_ref().and_then(|l| l.value.as_ref()) else {
            return frame.child(ui::empty(format!("Loading #{n}\u{2026}"), p));
        };
        let issue = match r {
            Err(e) => return frame.child(ui::empty(e.clone(), p)),
            Ok(i) => i.clone(),
        };
        let now = now_ms();
        let desc = if issue.body.trim().is_empty() {
            ui::hint("No description.", false, p).into_any_element()
        } else {
            self.md(&issue.body, cx).into_any_element()
        };
        let comments = self.comments(&issue.comments, now, p, cx);
        let pane = self.pane.as_ref().map(|p| p.id.clone());
        let prompt = issue_prompt(&issue);
        frame
            .child(title_line(&issue.title, issue.number, p))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(z(6.))
                    .when(!issue.author.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(z(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.mu)
                                .child(issue.author.clone()),
                        )
                    })
                    .child(labels(&issue.labels, p)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .when_some(pane, |d, pane| {
                        d.child(
                            ui::btn("gr-start", "Start a chat", Btn::Pri, true, p)
                                .tooltip(|window, cx| {
                                    crate::tooltip::tip(
                                        "A new chat in this project with the issue in its box, not sent",
                                    )
                                    .build(window, cx)
                                })
                                .on_click(
                                cx.listener(move |this, _, window, cx| {
                                    let (pane, prompt) = (pane.clone(), prompt.clone());
                                    let me = cx.entity().downgrade();
                                    this.with_shell_window(window, cx, move |s, window, cx| {
                                        let err = s.changes_start_chat(&pane, &prompt, window, cx);
                                        if let Some(me) = me.upgrade() {
                                            me.update(cx, |this, cx| {
                                                this.review.start_error = err;
                                                cx.notify();
                                            });
                                        }
                                    });
                                }),
                            ),
                        )
                    })
                    .children(self.open_button("gr-issue-open", &issue.url, p)),
            )
            .when_some(self.review.start_error.clone(), |d, e| {
                d.child(ui::hint(e, true, p))
            })
            .child(section("Description", 0, p).child(desc))
            .child(section("Comments", issue.comments.len(), p).child(comments))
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
                .text_size(z(11.5))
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
        .text_size(z(11.5))
        .text_color(p.fa)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.mu)
                .child(if author.is_empty() {
                    "someone".to_string()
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

/// `.gr-label` chips, in a `.gr-meta` row.
fn labels(list: &[String], p: &Pal) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(z(6.))
        .text_size(z(11.5))
        .text_color(p.fa)
        .children(list.iter().map(|l| {
            div()
                .px(z(6.))
                .rounded_full()
                .border_1()
                .border_color(p.line)
                .text_size(z(11.))
                .line_height(z(16.))
                .text_color(p.mu)
                .child(l.clone())
        }))
}

#[cfg(test)]
mod tests {
    use super::{check_summary, filter_issues, gh_note, gh_time, issue_prompt, state_words};
    use wraithgrid_git::{CheckState, GhState, IssueRow, IssueView};

    fn row(n: u64, title: &str, author: &str, labels: &[&str]) -> IssueRow {
        IssueRow {
            number: n,
            title: title.into(),
            labels: labels.iter().map(|s| s.to_string()).collect(),
            author: author.into(),
            updated_at: String::new(),
            url: String::new(),
        }
    }

    #[test]
    fn the_issue_search_needs_every_word() {
        let all = [
            row(12, "Crash on start", "ann", &["bug"]),
            row(7, "Dark theme", "bob", &["ui", "good first issue"]),
        ];
        let n = |q: &str| {
            filter_issues(&all, q)
                .iter()
                .map(|i| i.number)
                .collect::<Vec<_>>()
        };
        assert_eq!(n(""), vec![12, 7]);
        assert_eq!(n("crash BUG"), vec![12]);
        assert_eq!(n("#7"), vec![7]);
        assert_eq!(n("first bob"), vec![7]);
        assert_eq!(n("crash bob"), Vec::<u64>::new());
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

    #[test]
    fn an_issue_prompt_leaves_out_empty_parts() {
        let i = IssueView {
            number: 3,
            title: "Fix it".into(),
            body: "  ".into(),
            author: String::new(),
            labels: vec![],
            comments: vec![],
            url: "https://github.com/o/r/issues/3".into(),
        };
        assert_eq!(
            issue_prompt(&i),
            "Work on issue #3: Fix it\n\nhttps://github.com/o/r/issues/3"
        );
    }
}

//! The cards the chat and its side chat share (#239, `ToolCard.tsx`, `QuestionCard.tsx`): a
//! tool call as a line that opens, the approval over the box (`ApprovalBar`) and Claude's
//! questions one at a time. They are generic over the view drawing them (`CardHost`), so the
//! side chat draws the very same ones rather than copies.

use crate::tokens::cpx;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use wraithgrid_i18n::{t, t_rich, tn};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::compose::{answer_of, next_question, split_recommended, QuestionPick};
use wraithgrid_chat::present::{
    failure, format_duration, plain_first_line, split_cd, step_ms, step_text, tool_state,
    tool_verb, ToolState, SHOW_TIME_MS,
};
use wraithgrid_chat::{
    ApprovalDecision, ChatAnswers, ChatItem, ChatQuestion, ChatSession, ChatThread, ToolItem,
    ToolKind, ToolPreview,
};

use super::denied::Access;
use super::extras::NARROW_CARD_BOX;
use super::transcript::{code_copy, measure_width};
use super::ChatSetup;
use crate::a11y::A11y as _;
use crate::page::Btn;

/// What the cards keep between frames: cards opened, the Copy that shows a tick, the running
/// steps' clock, the questions being answered and text views' widths.
#[derive(Default)]
pub(super) struct CardState {
    /// Thinking blocks, handoff texts and tool cards opened, by item id.
    pub opened: HashSet<String>,
    /// The answer (or step) whose Copy shows a tick.
    pub copied: Option<String>,
    /// A running step's clock was drawn since the last tick; the 1s tick runs (#236).
    pub step_clock: bool,
    pub step_ticking: bool,
    question: Option<Questions>,
    /// Text views' widths as last laid out, by item, for code block heads (#242).
    pub md_widths: HashMap<String, Rc<Cell<f32>>>,
}

/// Claude's questions being answered (`QuestionCard`): which one, and what was picked.
struct Questions {
    req_id: String,
    questions: Vec<ChatQuestion>,
    at: usize,
    picks: Vec<QuestionPick>,
    other: Vec<Entity<InputState>>,
    /// Each question's option rows, focusable as `.cq-opt` buttons (↑↓, Space, the ring).
    rows: Vec<Vec<FocusHandle>>,
    /// The question whose row was last given the focus.
    shown_at: Option<usize>,
}

/// A view that draws the cards: the chat, or its side chat.
pub(super) trait CardHost: Sized + 'static {
    /// Its pane id: element ids and motion keys start with it.
    fn card_key(&self) -> &str;
    fn card_thread(&self) -> &ChatThread;
    fn card_session(&self) -> Option<&ChatSession>;
    /// The session was told an answer.
    fn answered(&mut self) {}
    /// The pane's folder: paths inside it are shown relative.
    fn card_cwd(&self) -> String;
    /// The asking CLI and its account's name (the question card's logo).
    fn card_cli(&self, cx: &App) -> (String, String);
    fn cards(&self) -> &CardState;
    fn cards_mut(&mut self) -> &mut CardState;
    fn card_setup(&self) -> &ChatSetup;
    /// What Full access for agy means here, and for how long (#264).
    const FULL_ACCESS_NOTE: &'static str;
    /// What agy skipped and may do after all (`denied.rs`, #264).
    fn access(&self) -> &Access;
    fn access_mut(&mut self) -> &mut Access;
    /// Starts the CLI again with what was just allowed (`full`: in Full access) and sends
    /// `text`.
    fn retry_denied(&mut self, text: String, full: bool, cx: &mut Context<Self>);
    /// Leaves what was skipped as it is.
    fn dismiss_denied(&mut self, cx: &mut Context<Self>);
    /// An answer's (a task result's) text view, kept by id.
    fn card_markdown(
        &mut self,
        id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Entity<TextViewState>;
    /// Whether the focus is in this view (a new question card takes it only from its own).
    fn card_focused(&self, window: &Window, cx: &App) -> bool;
    /// Text `field` of item `ix` with Find's matches marked; plain without a Find.
    fn card_marked(&self, _ix: usize, _field: usize, text: String, _cx: &App) -> AnyElement {
        text.into_any_element()
    }
    fn card_has_hits(&self, _ix: usize, _field: usize) -> bool {
        false
    }
    /// Where step `ix` ran, when the step before it in its run ran elsewhere (#236).
    fn card_dir(&self, _ix: usize) -> String {
        String::new()
    }
    /// The message box's width last frame, for the question card's narrow look; 0: unknown.
    fn card_width(&self) -> f32 {
        0.
    }

    /// Answers an approval (with `answers` for questions).
    fn decide(
        &mut self,
        req_id: String,
        decision: ApprovalDecision,
        answers: Option<ChatAnswers>,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = self.card_session() {
            session.approve(&req_id, decision, answers);
        }
        self.answered();
        cx.notify();
    }

    /// Opens a file the chat names in the Files tab (`file_links.rs`).
    fn open_file(
        &mut self,
        target: wraithgrid_files::link::Target,
        near: Option<String>,
        cx: &mut Context<Self>,
    );

    fn toggle_opened(&mut self, id: &str, cx: &mut Context<Self>) {
        let opened = &mut self.cards_mut().opened;
        if !opened.remove(id) {
            opened.insert(id.to_string());
        }
        cx.notify();
    }

    /// The Copy button shows a tick for a moment.
    fn flash_copied(&mut self, id: String, cx: &mut Context<Self>) {
        self.cards_mut().copied = Some(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.cards().copied.as_deref() == Some(id.as_str()) {
                    this.cards_mut().copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The cell a text view's width is kept in for its code blocks' heads (`code_copy`).
    fn md_width(&mut self, key: &str) -> Rc<Cell<f32>> {
        self.cards_mut()
            .md_widths
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    /// A running step's clock was drawn: redraw once a second while one is (#236). The tick
    /// stops by itself once no running step was drawn since the last one (off screen, done).
    fn keep_step_clock(&mut self, cx: &mut Context<Self>) {
        let c = self.cards_mut();
        c.step_clock = true;
        if c.step_ticking {
            return;
        }
        c.step_ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            let go = this.update(cx, |this, cx| {
                let c = this.cards_mut();
                let seen = std::mem::take(&mut c.step_clock);
                if seen {
                    cx.notify();
                } else {
                    c.step_ticking = false;
                }
                seen
            });
            if !go.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }
}

/// The tool call waiting on Allow / Deny: only while its turn runs.
pub(super) fn pending_tool(thread: &ChatThread) -> Option<ToolItem> {
    thread
        .busy
        .then(|| thread.pending_approval())
        .flatten()
        .filter(|t| t.approval.as_ref().is_some_and(|a| a.questions.is_none()))
        .cloned()
}

/// A small icon button under an answer (`.md-copy`: 24px, radius 6, `--fa`; hover `--tx`
/// on `--hover`; on = `--acc`). With `icon` empty the caller adds the icon.
pub(super) fn answer_tool(
    id: String,
    label: &'static str,
    icon: &'static str,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let color = if on {
        crate::theme::accent(cx)
    } else {
        crate::theme::faint(cx)
    };
    div()
        .id(SharedString::from(id))
        .a11y_button(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .size(cpx(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::tokens::r2())
        .cursor_pointer()
        .child(crate::motion::glow(
            None,
            theme.secondary,
            crate::tokens::r2(),
        ))
        .tooltip(move |window, cx| {
            // The title says more than the label where 2.16's did.
            let tip = match label { l if l == t!("Fork from here") => {
                    t!("Fork from here: a new chat that knows the conversation up to this reply")
                }
                l if l == t!("Remember for this folder") => {
                    t!("Remember for this folder: its start becomes a note new chats here begin with")
                }
                l => l,
            };
            crate::tooltip::tip(tip).build(window, cx)
        })
        .when(!icon.is_empty(), |d| {
            d.child(super::ic::ic(icon, 14., color))
        })
}

/// A tool's input, as the card (and the approval bar) shows it, in a box that scrolls
/// past a height.
pub(super) fn preview(key: &str, p: &ToolPreview, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let ink = crate::theme::diff_ink(cx);
    let mono = crate::terminal::mono(cx);
    let boxed = |id: String| {
        div()
            .id(SharedString::from(id))
            .max_h(cpx(320.))
            .overflow_y_scroll()
            .rounded(crate::tokens::r2())
            .font_family(mono.clone())
            .text_size(cpx(super::ic::code_size(12.)))
    };
    match p {
        ToolPreview::Code { text } => boxed(format!("code-{key}"))
            .px_3()
            .py_2()
            .bg(crate::theme::chat_colors(cx).code_block)
            .child(text.clone())
            .into_any_element(),
        ToolPreview::Diff {
            path,
            before,
            after,
        } => {
            // Lines wrap rather than run out of the card.
            let lines = before
                .lines()
                .map(|l| (false, l))
                .chain(after.lines().map(|l| (true, l)))
                .map(|(add, l)| {
                    div()
                        .px_2()
                        .flex()
                        .gap_1()
                        .bg(if add { ink.add_bg } else { ink.del_bg })
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme.muted_foreground)
                                .child(if add { "+" } else { "-" }),
                        )
                        .child(div().flex_1().min_w_0().child(l.to_string()))
                });
            boxed(format!("diff-{key}"))
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_color(theme.muted_foreground)
                        .child(path.clone()),
                )
                .children(lines)
                .into_any_element()
        }
        // `.ct-todos` (refresh.css): 2px 6px 6px, 13.5px rows 2.5px apart, a 10px gap;
        // done: `IconCheck` in `--ok` with the text in `--fa` (no strike); the one in
        // progress `--tx` at 500; the rest `--mu` with a 4px `--fa` dot.
        ToolPreview::Todos { items } => {
            let fa = crate::theme::faint(cx);
            div()
                .pt(cpx(2.))
                .px(cpx(6.))
                .pb(cpx(6.))
                .flex()
                .flex_col()
                .text_size(cpx(13.))
                .children(items.iter().map(|i| {
                    use wraithgrid_chat::TodoStatus as S;
                    div()
                        .py(cpx(2.5))
                        .flex()
                        .items_center()
                        .gap(cpx(10.))
                        .map(|d| match i.status {
                            S::Done => d.text_color(fa),
                            S::Active => d
                                .text_color(theme.foreground)
                                .font_weight(FontWeight::MEDIUM),
                            S::Pending => d.text_color(theme.muted_foreground),
                        })
                        .child(
                            div()
                                .flex_none()
                                .size(cpx(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .map(|d| {
                                    if i.status == S::Done {
                                        d.child(super::ic::ic("Check", 13., theme.success))
                                    } else {
                                        d.child(div().size(cpx(4.)).rounded_full().bg(fa))
                                    }
                                }),
                        )
                        .child(i.text.clone())
                }))
                .into_any_element()
        }
    }
}

/// A step's first word as its row says it (`stepVerb`): "Failed", "Run", "Running", "Ran".
pub(crate) fn step_verb(kind: ToolKind, state: ToolState) -> &'static str {
    use ToolKind as K;
    if state == ToolState::Error {
        return t!("Failed");
    }
    match (state, kind) {
        (ToolState::Running, K::Shell) => t!("Running"),
        (ToolState::Running, K::Edit) => t!("Editing"),
        (ToolState::Running, K::Read) => t!("Reading"),
        (ToolState::Running, K::Search) => t!("Searching"),
        (ToolState::Running, K::Web) => t!("Fetching"),
        (ToolState::Running, K::Other) => t!("Using"),
        (ToolState::Waiting, K::Shell) => t!("Run"),
        (ToolState::Waiting, K::Edit) => t!("Edit"),
        (ToolState::Waiting, K::Search) => t!("Search"),
        (ToolState::Waiting, K::Web) => t!("Fetch"),
        (ToolState::Waiting, K::Other) => t!("Use"),
        (_, K::Shell) => t!("Ran"),
        (_, K::Edit) => t!("Edited"),
        (_, K::Read) => t!("Read"),
        (_, K::Search) => t!("Searched"),
        (_, K::Web) => t!("Fetched"),
        (_, K::Agent) => t!("Agent"),
        (_, K::Todo) => t!("Tasks"),
        (_, K::Other) => t!("Used"),
    }
}

/// One tool call (`ToolCard`): a line (mark, verb, path, state, chevron) that opens to its
/// input and output. Closed by default, except the task list.
/// A step's row, how far its fill goes past its words, and its verb's column.
pub(super) const STEP_H: f32 = 26.;
pub(super) const STEP_PAD: f32 = 6.;
const VERB_W: f32 = 74.;

thread_local! {
    static VERBS: std::cell::Cell<Option<(wraithgrid_i18n::Lang, f32)>> =
        const { std::cell::Cell::new(None) };
}

/// The verb's column in the interface's language, as [`fit_verbs`] measured it.
fn verb_w() -> f32 {
    VERBS.get().map_or(VERB_W, |(_, w)| w)
}

/// Makes the verb's column wide enough for the language's longest one (once per language).
pub(super) fn fit_verbs(window: &Window) {
    let lang = wraithgrid_i18n::lang();
    if VERBS.get().is_some_and(|(l, _)| l == lang) {
        return;
    }
    use ToolKind as K;
    let kinds = [K::Shell, K::Edit, K::Read, K::Search, K::Web, K::Other];
    let w = [ToolState::Running, ToolState::Waiting, ToolState::Done]
        .into_iter()
        .flat_map(|s| kinds.map(|k| step_verb(k, s)))
        .map(|v| crate::fonts::width(v, 13., FontWeight::NORMAL, window) + 10.)
        .fold(VERB_W, f32::max);
    VERBS.set(Some((lang, w)));
}

pub(super) fn tool_card<V: CardHost>(
    this: &mut V,
    ix: usize,
    t: &ToolItem,
    live: bool,
    cx: &mut Context<V>,
) -> AnyElement {
    use super::find::{TOOL_OUTPUT, TOOL_SUBTITLE, TOOL_VERB};
    let theme = cx.theme().clone();
    let ink = crate::theme::diff_ink(cx);
    let state = tool_state(t, live);
    // Claude's questions (#127): one quiet line; the questions are in the card below.
    if let Some(asked) = t
        .approval
        .as_ref()
        .and_then(|a| a.questions.as_ref().map(|q| q.len()))
        .filter(|n| *n > 0)
    {
        let waiting = state == ToolState::Waiting;
        let word = match t.approval.as_ref().and_then(|a| a.decided) {
            _ if waiting => t!("waiting for you"),
            Some(ApprovalDecision::Deny) => t!("skipped"),
            Some(_) => t!("answered"),
            None => "",
        };
        // `.ct-ask`: the usual row (4px × `--dens` 8px, 13px/20px `--mu`); the state word
        // 12px, 12px from the text, amber while it waits (`--fa` after).
        let dens = crate::theme::density(cx);
        return div()
            .min_h(cpx(STEP_H * dens))
            .flex()
            .items_baseline()
            .text_size(cpx(13.))
            .line_height(cpx(20.))
            .text_color(theme.muted_foreground)
            .child(div().flex_1().min_w_0().truncate().child(if waiting {
                tn!(
                    asked,
                    "Claude asks {n} question",
                    "Claude asks {n} questions"
                )
            } else {
                tn!(
                    asked,
                    "Claude asked {n} question",
                    "Claude asked {n} questions"
                )
            }))
            .child(
                div()
                    .flex_none()
                    .ml(cpx(12.))
                    .text_size(cpx(12.))
                    .text_color(if waiting {
                        theme.warning
                    } else {
                        crate::theme::faint(cx)
                    })
                    .child(word),
            )
            .child(div().flex_none().w(cpx(18.)))
            .into_any_element();
    }
    let key = format!("tool:{}", t.id);
    let has_body = t.preview.is_some()
        || t.output.as_ref().is_some_and(|o| !o.trim().is_empty())
        || t.result.is_some();
    // A task list starts open, and every card with Settings → Tool calls: Open; "opened"
    // then means closed.
    let open = has_body
        && (this.cards().opened.contains(&key)
            != (t.tool_kind == ToolKind::Todo || super::prefs::tools_open()));
    let cwd = this.card_cwd();
    let home = wraithgrid_core::paths::home_dir();
    // `stepText`: a shell step's own description, else its command without a leading
    // `cd` (the folder goes to "in <dir>"); all of it as the title.
    let words = step_text(t, &cwd, &home.to_string_lossy());
    let subtitle = words.text.clone();
    // A command and a path are code; what the agent says a command does, and tasks, are words.
    let code = t.tool_kind != ToolKind::Todo
        && (t.tool_kind != ToolKind::Shell
            || words.full.contains(words.text.trim_end_matches('…')));
    let verb = step_verb(t.tool_kind, state);
    let verb_w = verb_w();
    let name = verb.to_string();
    let _ = tool_verb;
    let fa = crate::theme::faint(cx);
    let dens = crate::theme::density(cx);
    let fill = theme.foreground.opacity(0.06);
    let full: SharedString = words.full.clone().into();
    let running = state == ToolState::Running;
    // Step details (#236): where it ran, what an edit changed, why it failed, the
    // command while it runs, and how long it took (from 2s).
    let dir = this.card_dir(ix);
    let counts = super::files::edit_counts(t).filter(|(a, d)| *a > 0 || *d > 0);
    let failed = (state == ToolState::Error).then(|| failure(t));
    let tail = if running && t.tool_kind == ToolKind::Shell {
        let cmd = split_cd(&words.full).map_or(words.full.as_str(), |c| c.1);
        let line = cmd.trim_start().lines().next().unwrap_or("").to_string();
        (!line.is_empty() && line != words.text).then_some(line)
    } else {
        None
    };
    let took = match state {
        ToolState::Done | ToolState::Error => step_ms(t),
        ToolState::Running => t.at.map_or(0, |at| {
            // The clock ticks once a second while it is drawn (`keep_step_clock`).
            this.keep_step_clock(cx);
            (wraithgrid_chat::now_ms() - at).max(0)
        }),
        _ => 0,
    };
    let time = (took >= SHOW_TIME_MS).then(|| {
        // `.ct-time`: 12px `--fa`, tabular figures, 12px from what comes before.
        div()
            .flex_none()
            .ml(cpx(12.))
            .text_size(cpx(12.))
            .text_color(fa)
            .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
            .child(format_duration(took as f64))
    });
    let state_el = {
        // `ToolCard.tsx`: only what needs a look says something; done says nothing.
        // `.ct-state`: 12px, 12px from the text, `--fa`; red when it failed or was denied,
        // amber while it waits; a failed step says its exit code ("exit 1").
        let failed_label = failed.as_ref().map(|f| f.0.clone()).unwrap_or_default();
        let (text, color) = match state {
            ToolState::Running => ("", fa),
            ToolState::Waiting => (t!("Needs approval"), theme.warning),
            ToolState::Stopped => (t!("stopped"), fa),
            ToolState::Denied => (t!("denied"), theme.danger),
            ToolState::Error => (failed_label.as_str(), theme.danger),
            ToolState::Done => ("", fa),
        };
        // A mark is an icon (`IconCheck` / `IconClose`), a state is a word.
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .when(!text.is_empty(), |d| d.ml(cpx(12.)))
            .text_size(cpx(12.))
            .text_color(color)
            .child(text.to_string())
    };
    let decided = match t.approval.as_ref().and_then(|a| a.decided) {
        Some(ApprovalDecision::Allow) => Some("allowed"),
        Some(ApprovalDecision::Always) => Some(t!("always allowed")),
        _ => None,
    };
    let head_key = key.clone();
    let head_group = SharedString::from(format!("toolg-{}", t.id));
    let header = div()
        .id(SharedString::from(format!("toolh-{}", t.id)))
        .group(head_group.clone())
        .role(Role::Button)
        .aria_label(format!("{name} {subtitle}"))
        .when(has_body, |d| d.aria_expanded(open))
        // The words start where the answers do; the fill goes past them.
        .min_h(cpx(STEP_H * dens))
        .mx(cpx(-STEP_PAD))
        .px(cpx(STEP_PAD))
        .rounded(crate::tokens::radius(crate::tokens::R2))
        .flex()
        .items_center()
        .text_size(cpx(13.))
        .line_height(cpx(20.))
        .tooltip(move |window, cx| crate::tooltip::tip(full.clone()).build(window, cx))
        .when(has_body, |d| {
            d.cursor_pointer()
                .child(crate::motion::glow(
                    None,
                    fill,
                    crate::tokens::radius(crate::tokens::R2),
                ))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&head_key, cx)))
        })
        // `--verb`: the step's word in a 68px column, so the subjects line up; the
        // timeline's dot is the step's mark (no kind icon, `ToolCard.tsx`).
        .child(
            div()
                .flex_none()
                .w(cpx(verb_w))
                .truncate()
                .text_color(if state == ToolState::Error {
                    theme.danger
                } else {
                    fa
                })
                // `.ct-name.sweep`: light passes over the running step's word.
                .map(|d| {
                    if state == ToolState::Running && !this.card_has_hits(ix, TOOL_VERB) {
                        d.child(super::working::shimmer_label(
                            verb,
                            SharedString::from(format!("verb-{}", t.id)),
                            cx,
                        ))
                    } else {
                        d.child(this.card_marked(ix, TOOL_VERB, name, cx))
                    }
                }),
        )
        // `.ct-what`: the text, "in <dir>" and `+N −M`, 10px apart.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_baseline()
                .gap(cpx(10.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        // `.ct-sub`: 12px mono in `--mu`; `--tx` while it runs or is open.
                        .when(code, |d| {
                            d.font_family(crate::fonts::mono()).text_size(cpx(12.))
                        })
                        .text_color(if open || running {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child({
                            let label = this.card_marked(ix, TOOL_SUBTITLE, subtitle, cx);
                            super::file_links::step_path(t, &words.full, label, cx)
                        }),
                )
                // `.ct-dir`: 12px `--fa`, at most 45% of the row.
                .when(!dir.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_shrink(1.)
                            .min_w_0()
                            .max_w(relative(0.45))
                            .truncate()
                            .text_size(cpx(12.))
                            .text_color(fa)
                            .child(t!("in {dir}", dir = dir)),
                    )
                })
                // Something to open: the chevron, while the row is pointed at or open.
                .when(has_body, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .self_center()
                            .ml(cpx(-4.))
                            .opacity(if open { 1. } else { 0. })
                            .group_hover(head_group.clone(), |s| s.opacity(1.))
                            .child(super::ic::chevron(
                                format!("{}-toolchev-{}", this.card_key(), t.id),
                                open,
                                12.,
                                fa,
                            )),
                    )
                }),
        )
        .when_some(counts, |d, (add, del)| {
            d.child(
                div()
                    .flex_none()
                    .ml(cpx(12.))
                    .flex()
                    .gap(cpx(6.))
                    .text_size(cpx(12.))
                    .when(add > 0, |d| {
                        d.child(div().text_color(ink.add).child(format!("+{add}")))
                    })
                    .when(del > 0, |d| {
                        d.child(div().text_color(ink.del).child(format!("−{del}")))
                    }),
            )
        })
        .when_some(decided, |d, s| {
            d.child(
                div()
                    .flex_none()
                    .ml(cpx(12.))
                    .text_size(cpx(12.))
                    .text_color(fa)
                    .child(s),
            )
        })
        .child(state_el)
        .children(time);
    // `.ct-live` / `.ct-why`: under the verb column (8px + 68px), one line, while closed:
    // the running command (11.5px/18px mono `--fa`, fading in) and why a step failed
    // (12px/18px mono `--err`).
    let under = |id: String, text: String, size: f32, color: Hsla| {
        div()
            .id(SharedString::from(id))
            .pl(cpx(verb_w))
            .pb(cpx(4. * dens))
            .mt(cpx(-2.))
            .truncate()
            .font_family(crate::fonts::mono())
            .text_size(cpx(size))
            .line_height(cpx(18.))
            .text_color(color)
            .child(text)
    };
    let live_line = tail.filter(|_| !open).map(|line| {
        crate::motion::fade_in(
            under(format!("toollive-{}", t.id), format!("$ {line}"), 11.5, fa),
            SharedString::from(format!("toollive-in-{}", t.id)),
            300,
        )
    });
    let why = failed
        .as_ref()
        .map(|f| f.1.clone())
        .filter(|w| !w.is_empty() && !open)
        .map(|w| under(format!("toolwhy-{}", t.id), w, 12., theme.danger));
    // A task's result, closed: its first line, which opens the card.
    let peek = t.result.as_ref().filter(|_| !open).map(|r| {
        let open_key = key.clone();
        div()
            .id(SharedString::from(format!("toolr-{}", t.id)))
            // `.ct-res`: under the verb column (8px + 68px), 12px/18px `--fa`.
            .pl(cpx(verb_w))
            .pb(cpx(4.))
            .mt(cpx(-2.))
            .truncate()
            .text_size(cpx(12.))
            .line_height(cpx(18.))
            .cursor_pointer()
            .text_color(if r.ok {
                crate::theme::faint(cx)
            } else {
                theme.danger
            })
            .child(plain_first_line(&r.text))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&open_key, cx)))
    });
    // Kept while the body folds shut (`motion::reveal`).
    let fold = format!("{}-tool-{}", this.card_key(), t.id);
    // What "Copy step" copies: the command, then what it printed.
    let copy_text = [
        match (&t.preview, t.tool_kind) {
            (Some(ToolPreview::Code { text }), ToolKind::Shell) => text.clone(),
            _ => String::new(),
        },
        t.output
            .clone()
            .filter(|_| t.tool_kind != ToolKind::Todo || t.is_error)
            .unwrap_or_default(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n");
    let body = crate::motion::folding(fold.clone(), open).then(|| {
        let preview = t.preview.as_ref().map(|p| preview(&t.id, p, cx));
        // A task list's own answer says nothing the list doesn't.
        let output = t
            .output
            .as_ref()
            .filter(|o| !o.trim().is_empty())
            .filter(|_| t.tool_kind != ToolKind::Todo || t.is_error)
            .map(|o| {
                div()
                    .id(SharedString::from(format!("out-{}", t.id)))
                    .max_h(cpx(320.))
                    .overflow_y_scroll()
                    .px(cpx(10.))
                    .py(cpx(8.))
                    .rounded(crate::tokens::radius(crate::tokens::R2))
                    .bg(crate::theme::chat_colors(cx).code_block)
                    .font_family(crate::terminal::mono(cx))
                    .text_size(cpx(super::ic::code_size(12.)))
                    .when(t.is_error, |d| d.text_color(theme.danger))
                    .child(this.card_marked(ix, TOOL_OUTPUT, o.clone(), cx))
            });
        let result = t.result.as_ref().map(|r| {
            let state = this.card_markdown(&format!("res:{}", t.id), &r.text, cx);
            let width = this.md_width(&format!("res:{}", t.id));
            div()
                .relative()
                .text_size(rems(0.8125))
                .when(!r.ok, |d| d.text_color(theme.danger))
                .child(
                    super::ic::md(TextView::new(&state), &r.text, cx)
                        .selectable(true)
                        .code_block_actions({
                            let hover = SharedString::from(format!("toold-{}", t.id));
                            let w = width.get();
                            move |block, _, cx| {
                                code_copy(block.code(), block.lang(), Some(hover.clone()), w, cx)
                            }
                        }),
                )
                .child(measure_width(width))
        });
        // `.ct-det > .md-copy`: "Copy step" in the details' top corner (5px, 6px) on
        // their fill, shown while they are pointed at; a tick once copied.
        let group = SharedString::from(format!("toold-{}", t.id));
        let copy_key = format!("step:{}", t.id);
        let copied = this.cards().copied.as_deref() == Some(copy_key.as_str());
        let copy = (!copy_text.is_empty()).then(|| {
            answer_tool(format!("copystep-{}", t.id), t!("Copy step"), "", false, cx)
                .absolute()
                .top(cpx(5.))
                .right(cpx(6.))
                .bg(crate::theme::chat_colors(cx).code_block)
                .when(!copied, |d| {
                    d.opacity(0.).group_hover(group.clone(), |d| d.opacity(1.))
                })
                .when(copied, |d| {
                    d.child(crate::motion::pop_in(
                        super::ic::ic("Check", 14., theme.success),
                        SharedString::from(format!("copiedstep-{}", t.id)),
                        300,
                    ))
                })
                .when(!copied, |d| d.child(super::ic::ic("Copy", 14., fa)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                    this.flash_copied(copy_key.clone(), cx);
                }))
        });
        div()
            .group(group.clone())
            .relative()
            .pt(cpx(2.))
            .pb(cpx(6.))
            .flex()
            .flex_col()
            .gap_2()
            .children(preview)
            .children(output)
            .children(result)
            .children(copy)
    });
    div()
        .flex()
        .flex_col()
        .child(header)
        .children(live_line)
        .children(why)
        .children(peek)
        .children(crate::motion::reveal(fold, open, move || {
            div().children(body)
        }))
        .into_any_element()
}

/// A button of the cards over the box.
pub(crate) fn card_button(
    id: String,
    label: &'static str,
    primary: bool,
    cx: &App,
) -> Stateful<Div> {
    use crate::page::Btn;
    let kind = if primary { Btn::Primary } else { Btn::Ghost };
    crate::page::btn(SharedString::from(id), label, None, kind, false, true, cx)
}

/// The question over the box while the agent waits to run a tool (`ApprovalBar`).
pub(super) fn approval_bar<V: CardHost>(this: &V, cx: &mut Context<V>) -> Option<AnyElement> {
    let t = pending_tool(this.card_thread())?;
    let a = t.approval.clone()?;
    let theme = cx.theme().clone();
    // A proposed plan: the plan card above shows it; approving it leaves plan mode.
    let is_plan = super::plan::is_plan_tool(&t.name);
    let preview = t
        .preview
        .as_ref()
        .filter(|p| !is_plan && !matches!(p, ToolPreview::Todos { .. }))
        .map(|p| preview(&format!("ask-{}", t.id), p, cx));
    let name = t.name.clone();
    let (ask, sub, yes, no) = if is_plan {
        (
            t_rich!("Approve the {plan}?", plan = t!("plan")),
            t!("It leaves plan mode and starts on it.").to_string(),
            t!("Approve"),
            t!("Keep planning"),
        )
    } else {
        (
            t_rich!("Allow {tool}?", tool = name),
            t.subtitle.clone(),
            t!("Allow"),
            t!("Deny"),
        )
    };
    let button =
        |id: String, label: &'static str, primary: bool| card_button(id, label, primary, cx);
    let (allow, always, deny) = (a.req_id.clone(), a.req_id.clone(), a.req_id.clone());
    Some(
        div()
            .id(SharedString::from(format!("ask-{}", this.card_key())))
            .role(Role::AlertDialog)
            .aria_label(ask.text.clone())
            .mb_2()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(rems(0.8125))
                    .child(div().flex_none().child(super::ic::ic(
                        if is_plan {
                            "List"
                        } else {
                            super::ic::tool_icon(t.tool_kind)
                        },
                        15.,
                        theme.warning,
                    )))
                    .child(
                        div().flex_none().child(
                            StyledText::new(ask.text.clone()).with_highlights(
                                ["plan", "tool"]
                                    .into_iter()
                                    .flat_map(|n| ask.at(n))
                                    .map(|at| (at, FontWeight::SEMIBOLD.into()))
                                    .collect::<Vec<_>>(),
                            ),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(sub),
                    ),
            )
            .children(preview)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button(format!("allow-{}", a.req_id), yes, true).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.decide(allow.clone(), ApprovalDecision::Allow, None, cx)
                            },
                        )),
                    )
                    .when(a.can_always, |d| {
                        d.child(
                            button(format!("always-{}", a.req_id), t!("Always allow"), false)
                                .tooltip(|window, cx| {
                                    crate::tooltip::tip(t!(
                                        "Allow, and remember it the way the agent suggests"
                                    ))
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.decide(always.clone(), ApprovalDecision::Always, None, cx)
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        button(format!("deny-{}", a.req_id), no, false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.decide(deny.clone(), ApprovalDecision::Deny, None, cx)
                            },
                        )),
                    ),
            )
            .into_any_element(),
    )
}

/// The pending question set, when Claude asked one (an approval with questions); only
/// while its turn runs, as nothing can answer it after.
fn asked<V: CardHost>(this: &V) -> Option<(String, Vec<ChatQuestion>)> {
    if !this.card_thread().busy {
        return None;
    }
    this.card_thread().items.iter().rev().find_map(|i| match i {
        ChatItem::Tool(t) => t.approval.as_ref().and_then(|a| {
            (a.decided.is_none())
                .then(|| a.questions.clone().map(|q| (a.req_id.clone(), q)))
                .flatten()
        }),
        _ => None,
    })
}

fn all_answered(q: &Questions, cx: &App) -> Vec<bool> {
    q.questions
        .iter()
        .zip(&q.picks)
        .zip(&q.other)
        .map(|((x, p), o)| {
            let p = QuestionPick {
                other: o.read(cx).value().to_string(),
                ..p.clone()
            };
            !answer_of(x, &p).is_empty()
        })
        .collect()
}

fn answer_questions<V: CardHost>(this: &mut V, cx: &mut Context<V>) {
    let Some(q) = this.cards_mut().question.take() else {
        return;
    };
    let answers: ChatAnswers = q
        .questions
        .iter()
        .zip(&q.picks)
        .zip(&q.other)
        .map(|((x, p), o)| {
            let p = QuestionPick {
                other: o.read(cx).value().to_string(),
                ..p.clone()
            };
            (x.question.clone(), answer_of(x, &p))
        })
        .collect();
    if let Some(session) = this.card_session() {
        session.approve(&q.req_id, ApprovalDecision::Allow, Some(answers));
    }
    this.answered();
    cx.notify();
}

fn skip_questions<V: CardHost>(this: &mut V, cx: &mut Context<V>) {
    if let Some(q) = this.cards_mut().question.take() {
        if let Some(session) = this.card_session() {
            session.approve(&q.req_id, ApprovalDecision::Deny, None);
        }
        this.answered();
    }
    cx.notify();
}

fn pick_option<V: CardHost>(this: &mut V, label: String, cx: &mut Context<V>) {
    let Some(q) = &mut this.cards_mut().question else {
        return;
    };
    let at = q.at;
    let multi = q.questions[at].multi_select;
    q.picks[at].toggle(&label, multi);
    let last = at + 1 == q.questions.len();
    if !multi && !last {
        let mut answered = all_answered(q, cx);
        answered[at] = true;
        // A one-choice pick moves on after a moment, so the tick is seen first.
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(350))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(q) = &mut this.cards_mut().question {
                    if q.at == at {
                        q.at = next_question(at, &answered);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    cx.notify();
}

/// A question's "Other" box.
fn other_input<V: CardHost>(
    typed: String,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(t!("Other: type your own answer"))
            .default_value(typed)
    });
    cx.subscribe(&input, |this, input, e: &InputEvent, cx| {
        let Some(q) = &mut this.cards_mut().question else {
            return;
        };
        let Some(i) = q.other.iter().position(|o| *o == input) else {
            return;
        };
        match e {
            InputEvent::Focus => {
                q.picks[i].other_on = true;
                if !q.questions[i].multi_select {
                    q.picks[i].labels.clear();
                }
            }
            InputEvent::Change => q.picks[i].other_on = true,
            _ => {}
        }
        cx.notify();
    })
    .detach();
    input
}

/// The card goes on in another window (`moved.rs`), with what was picked and typed.
pub(super) fn attach_window<V: CardHost>(this: &mut V, window: &mut Window, cx: &mut Context<V>) {
    let Some(q) = &this.cards().question else {
        return;
    };
    let typed: Vec<String> = (q.other.iter())
        .map(|o| o.read(cx).value().to_string())
        .collect();
    let other = typed.into_iter().map(|t| other_input(t, window, cx));
    let other = other.collect();
    if let Some(q) = &mut this.cards_mut().question {
        q.other = other;
    }
}

/// Claude's questions, one at a time (`QuestionCard`): numbered options (keys 1…n), an
/// answer of your own, Back / Next, then Answer (all at once) or Skip.
pub(super) fn question_card<V: CardHost>(
    this: &mut V,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let Some((req_id, questions)) = asked(this) else {
        this.cards_mut().question = None;
        return None;
    };
    if this
        .cards()
        .question
        .as_ref()
        .is_none_or(|q| q.req_id != req_id)
    {
        let other = questions
            .iter()
            .map(|_| other_input(String::new(), window, cx))
            .collect();
        this.cards_mut().question = Some(Questions {
            req_id,
            picks: vec![QuestionPick::default(); questions.len()],
            rows: questions
                .iter()
                .map(|x| x.options.iter().map(|_| cx.focus_handle()).collect())
                .collect(),
            questions,
            at: 0,
            other,
            shown_at: None,
        });
    }
    // `.cq` (ui.css, parts.css): a soft raised sheet. On it `--fa` is `--fa-up` (40% faint,
    // 60% muted), `--line` the hairline, `--line2` the text at 13%.
    let p = crate::page::pal(cx);
    let fa = p.mu.opacity(0.888);
    let (line, line2) = (p.hair, p.tx.opacity(0.13));
    let (hover, sel) = (p.fill, p.fill2);
    let acct = cx.theme().link;
    // `@container pane (max-width: 520px)`: the pane less the footer's 20px sides.
    let narrow = {
        let w = this.card_width();
        w > 0. && w <= NARROW_CARD_BOX
    };
    let (cli, name) = this.card_cli(cx);
    let logo = crate::shell::provider_mark(&cli, &name, 14., cx);
    let pane_focused = this.card_focused(window, cx);
    // Each question starts with its picked row (or the first) focused, so keys work at once;
    // a new card only takes the focus from its own pane.
    if let Some(q) = this.cards_mut().question.as_mut() {
        if q.shown_at != Some(q.at) {
            let first = q.shown_at.is_none();
            q.shown_at = Some(q.at);
            let at = q.at;
            let picked = q.questions[at]
                .options
                .iter()
                .position(|o| q.picks[at].labels.contains(&o.label))
                .unwrap_or(0);
            let target = q.rows[at]
                .get(picked)
                .cloned()
                .unwrap_or_else(|| q.other[at].focus_handle(cx));
            if !first || pane_focused {
                window.defer(cx, move |window, cx| window.focus(&target, cx));
            }
        }
    }
    let q = this.cards().question.as_ref()?;
    let answered = all_answered(q, cx);
    let ready = answered.iter().all(|a| *a);
    let at = q.at;
    let cur = &q.questions[at];
    let pick = &q.picks[at];
    let last = at + 1 == q.questions.len();
    let n = q.questions.len();
    // `.cq-k`: the number key; in the 22px grid column it fills the column's width.
    let key = move |k: usize, on: bool| {
        div()
            .flex_none()
            .w(cpx(22.))
            .h(cpx(18.))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(if on { line2 } else { line })
            .rounded(crate::tokens::r1())
            .text_size(cpx(12.))
            .text_color(if on { p.tx } else { fa })
            .child(k.to_string())
    };
    // `.cq-keys kbd`.
    let kbd = move || {
        div()
            .flex_none()
            .px(cpx(4.))
            .border_1()
            .border_color(line)
            .rounded(crate::tokens::r1())
            .text_size(cpx(12.))
    };
    let tabs = q.questions.iter().enumerate().map(|(i, x)| {
        let label = if x.header.is_empty() {
            t!("Question {i}", i = i + 1)
        } else {
            x.header.clone()
        };
        let on = i == at;
        let did = answered[i] && !on;
        div()
            .id(SharedString::from(format!("cq-tab-{i}")))
            .role(Role::Tab)
            .aria_label(label.clone())
            .aria_selected(on)
            .flex()
            .flex_none()
            .items_center()
            .gap(cpx(5.))
            .min_h(cpx(24.))
            .px(cpx(8.))
            .py(cpx(3.))
            .rounded(crate::tokens::r2())
            .text_size(cpx(12.))
            .text_color(if on { p.tx } else { fa })
            .cursor_pointer()
            .when(on, |d| d.bg(sel))
            .when(!on && !did, |d| d.hover(move |s| s.text_color(p.tx)))
            .when(did, |d| d.child(super::ic::ic("Check", 14., p.ok)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(q) = &mut this.cards_mut().question {
                    q.at = i;
                }
                cx.notify();
            }))
    });
    let rows = q.rows[at].clone();
    let options = cur.options.iter().enumerate().map(|(k, o)| {
        let on = pick.labels.contains(&o.label);
        let (text, recommended) = split_recommended(&o.label);
        let label = o.label.clone();
        div()
            .id(SharedString::from(format!("cq-opt-{at}-{k}")))
            .a11y_toggle(label.clone(), on)
            .when_some(rows.get(k), |d, h| d.track_focus(h))
            .flex()
            .items_start()
            .gap(cpx(10.))
            // `padding: 10px 12px`, 2px of it the focus ring's (`outline-offset: -2px`).
            .px(cpx(10.))
            .py(cpx(8.))
            .border_2()
            .border_color(transparent_black())
            .focus_visible(move |s| s.border_color(acct))
            .rounded(crate::tokens::r3())
            .text_color(p.tx)
            .cursor_pointer()
            .when(on, |d| d.bg(sel))
            .when(!on, |d| {
                d.child(crate::motion::glow(None, hover, crate::tokens::r3()))
            })
            .child(key(k + 1, on).mt(px(1.)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(cpx(2.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .text_size(cpx(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(text.to_string())
                            .when(recommended, |d| {
                                d.child(
                                    div()
                                        .ml(cpx(8.))
                                        .text_size(cpx(12.))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(p.ok)
                                        .child(t!("recommended")),
                                )
                            }),
                    )
                    .when(!o.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(cpx(13.))
                                .line_height(relative(1.55))
                                .text_color(fa)
                                .child(o.description.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .mt(cpx(3.))
                    .when(on, |d| d.child(super::ic::ic("Check", 14., p.tx))),
            )
            .on_click(cx.listener(move |this, _, _, cx| pick_option(this, label.clone(), cx)))
    });
    let other = q.other[at].clone();
    let group = |keys: Vec<AnyElement>, word: &'static str| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .children(keys)
            .child(div().ml(cpx(3.5)).child(word))
    };
    let hints = div()
        .flex_1()
        .min_w(px(0.))
        .overflow_hidden()
        .whitespace_nowrap()
        .flex()
        .items_center()
        .gap(cpx(12.))
        .text_size(cpx(12.))
        .text_color(fa)
        // Hidden, not gone: the buttons keep their place.
        .when(narrow, |d| d.invisible())
        .child(group(
            vec![
                kbd().child("1").into_any_element(),
                div().child("–").into_any_element(),
                kbd()
                    .child((cur.options.len() + 1).to_string())
                    .into_any_element(),
            ],
            "pick",
        ))
        .child(group(
            vec![kbd().child("Enter").into_any_element()],
            if last { "answer" } else { "next" },
        ))
        .when(at > 0, |d| {
            d.child(group(
                vec![kbd()
                    .px(cpx(2.))
                    .py(px(1.))
                    .flex()
                    .items_center()
                    .child(super::ic::ic("Back", 10., fa))
                    .into_any_element()],
                "back",
            ))
        });
    let card = div()
        .id(SharedString::from(format!("cq-{}", this.card_key())))
        .a11y_dialog(t!("Claude asks"))
        .w_full()
        .mb(cpx(8.))
        .pt(cpx(14.))
        .px(cpx(16.))
        .pb(cpx(12.))
        .rounded(crate::tokens::r3())
        .bg(crate::motion::mix(p.bg, p.tx, 0.05))
        .flex()
        .flex_col()
        .text_size(cpx(13.))
        .line_height(relative(1.5))
        .text_color(p.tx)
        .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
            let Some(q) = &this.cards_mut().question else {
                return;
            };
            let key = e.keystroke.key.as_str();
            let n_opts = q.questions[q.at].options.len();
            let typing = q.other[q.at].focus_handle(cx).is_focused(window);
            match key {
                "escape" => skip_questions(this, cx),
                "enter" => {
                    let answered = all_answered(q, cx);
                    if q.at + 1 == q.questions.len() {
                        if answered.iter().all(|a| *a) {
                            answer_questions(this, cx);
                        }
                    } else if answered[q.at] {
                        if let Some(q) = &mut this.cards_mut().question {
                            q.at += 1;
                        }
                    }
                }
                _ if typing => return,
                "left" => {
                    if let Some(q) = &mut this.cards_mut().question {
                        q.at = q.at.saturating_sub(1);
                    }
                }
                "right" => {
                    let can = all_answered(q, cx)[q.at];
                    if let Some(q) = &mut this.cards_mut().question {
                        if can && q.at + 1 < q.questions.len() {
                            q.at += 1;
                        }
                    }
                }
                // ↑↓ move between the options and the Other field.
                "up" | "down" => {
                    let mut all = q.rows[q.at].clone();
                    all.push(q.other[q.at].focus_handle(cx));
                    let i = all.iter().position(|h| h.is_focused(window));
                    let to = match (i, key) {
                        (None, _) => 0,
                        (Some(i), "up") => i.saturating_sub(1),
                        (Some(i), _) => (i + 1).min(all.len() - 1),
                    };
                    window.focus(&all[to], cx);
                }
                // Space presses the focused option, as on a button.
                "space" => {
                    let at = q.at;
                    let Some(k) = q.rows[at].iter().position(|h| h.is_focused(window)) else {
                        return;
                    };
                    let label = q.questions[at].options[k].label.clone();
                    pick_option(this, label, cx);
                }
                k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => {
                    let d = (k.as_bytes()[0] - b'0') as usize;
                    if (1..=n_opts).contains(&d) {
                        let label = q.questions[q.at].options[d - 1].label.clone();
                        pick_option(this, label, cx);
                    } else if d == n_opts + 1 {
                        let input = q.other[q.at].clone();
                        input.update(cx, |i, cx| i.focus(window, cx));
                    } else {
                        return;
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .child(
            // `.cq-top`: who asks, and the questions as tabs at the right (under it when
            // the pane is narrow).
            div()
                .mb(cpx(10.))
                .min_w(px(0.))
                .flex()
                .map(|d| {
                    if narrow {
                        d.flex_col().items_start().gap(cpx(6.))
                    } else {
                        d.items_center().gap(cpx(14.))
                    }
                })
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(cpx(7.))
                        .text_size(cpx(13.))
                        .text_color(p.mu)
                        .child(logo)
                        .child(t!("Claude asks")),
                )
                .when(n > 1, |d| {
                    d.child(
                        div()
                            .id("cq-tabs")
                            .role(Role::TabList)
                            .aria_label(t!("Questions"))
                            .when(!narrow, |d| d.ml_auto())
                            .when(narrow, |d| d.max_w_full())
                            .min_w(px(0.))
                            .overflow_x_scroll()
                            .flex()
                            .gap(cpx(2.))
                            .children(tabs),
                    )
                }),
        )
        .child(div().text_size(cpx(12.)).text_color(fa).child(format!(
            "{}{}",
            if n > 1 {
                t!("{at} of {n}", at = at + 1, n = n)
            } else {
                cur.header.clone()
            },
            if cur.multi_select {
                format!(" {}", t!("· pick any"))
            } else {
                String::new()
            }
        )))
        .child(
            div()
                .mt(cpx(4.))
                .mb(cpx(12.))
                .text_size(cpx(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.45))
                .child(cur.question.clone()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(cpx(2.))
                .children(options)
                .child(
                    // `.cq-other`: the next number, and an answer of your own.
                    div()
                        .flex()
                        .items_center()
                        .gap(cpx(10.))
                        .px(cpx(12.))
                        .py(cpx(6.))
                        .child(key(cur.options.len() + 1, false))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(crate::page::field(&other, false, false, cx)),
                        ),
                ),
        )
        .child(
            div()
                .mt(cpx(12.))
                .pt(cpx(12.))
                .border_t_1()
                .border_color(line)
                .flex()
                .items_center()
                .gap(cpx(8.))
                .child(
                    crate::page::btn("cq-skip", t!("Skip"), None, Btn::Ghost, false, true, cx)
                        .on_click(cx.listener(|this, _, _, cx| skip_questions(this, cx))),
                )
                .child(hints)
                .when(at > 0, |d| {
                    d.child(
                        crate::page::btn("cq-back", t!("Back"), None, Btn::Plain, false, true, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(q) = &mut this.cards_mut().question {
                                    q.at = q.at.saturating_sub(1);
                                }
                                cx.notify();
                            })),
                    )
                })
                .child(if last {
                    crate::page::btn(
                        "cq-answer",
                        t!("Answer"),
                        None,
                        Btn::Primary,
                        false,
                        ready,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if ready {
                            answer_questions(this, cx)
                        }
                    }))
                } else {
                    let can = answered[at];
                    crate::page::btn("cq-next", t!("Next"), None, Btn::Primary, false, can, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let (true, Some(q)) = (can, &mut this.cards_mut().question) {
                                q.at += 1;
                            }
                            cx.notify();
                        }))
                }),
        );
    // `chat-rise` 0.3s on the spring, once per question set.
    Some(crate::motion::rise(
        card,
        SharedString::from(format!("cq-rise-{}", q.req_id)),
        300,
        6.,
        crate::motion::spring(),
    ))
}

#[cfg(test)]
mod tests {
    use super::pending_tool;
    use wraithgrid_chat::{ChatItem, ChatThread, ToolApproval, ToolItem, ToolKind};

    fn asking(questions: bool) -> ChatItem {
        ChatItem::Tool(ToolItem {
            id: "t".into(),
            name: "Bash".into(),
            tool_kind: ToolKind::Shell,
            subtitle: "rm -rf build".into(),
            preview: None,
            output: None,
            is_error: false,
            approval: Some(ToolApproval {
                req_id: "r1".into(),
                can_always: false,
                decided: None,
                questions: questions.then(Vec::new),
                answers: None,
            }),
            result: None,
            at: None,
            end_at: None,
        })
    }

    #[test]
    fn allow_or_deny_waits_only_while_the_turn_runs_and_not_for_questions() {
        let mut t = ChatThread::new();
        t.items.push(asking(false));
        assert!(
            pending_tool(&t).is_none(),
            "nothing answers it after the turn"
        );
        t.busy = true;
        assert_eq!(pending_tool(&t).map(|i| i.id), Some("t".to_string()));
        t.items = vec![asking(true)];
        assert!(
            pending_tool(&t).is_none(),
            "questions get the question card"
        );
    }
}

//! The sidebar's Cards rows (#266): two lines per chat hung on a thin tree line under their
//! project. Line 1 is the chat and its state, line 2 where it runs, its pull request and its
//! provider. Only drawing; what line 2 says is `chat_places::card_line2`.

use super::*;
use crate::chat_places::{CardLine2, CardPart, RowIcon, RowState};
use wraithgrid_git::PrState;

/// How far a project's rows sit in from the list's left edge, past the tree line (CSS px).
pub(super) const TREE_INDENT: f32 = 22.;
/// The tree line's x: under the middle of the project row's chevron.
const TREE_X: f32 = 11.5;
/// A branch meets its row at the middle of line 1 (1 above the row + 6 padding + 9).
const TREE_BRANCH_Y: f32 = 16.;
/// The hover buttons, small enough to cover line 2 only.
pub(super) const ACT_SIZE: f32 = 22.;

pub(super) struct Card {
    pub title: String,
    pub terminal: bool,
    pub dim: bool,
    pub on: bool,
    /// The state word with its icon.
    pub state: Option<AnyElement>,
    pub line2: CardLine2,
    pub pr: Option<(u64, Option<PrState>)>,
    /// The provider's logo.
    pub mark: Option<AnyElement>,
    /// The room the hover buttons take on line 2.
    pub hover_pad: f32,
    pub group: SharedString,
    /// The hover buttons show without a hover: the focus is in the row, or its menu is open.
    pub acts_shown: bool,
}

/// One row of a project's list with its stretch of the tree line; the last one ends it.
pub(super) fn tree_row(row: AnyElement, last: bool, p: &Pal) -> AnyElement {
    let line = || div().absolute().left(z(TREE_X)).bg(p.line2);
    div()
        .relative()
        .flex_none()
        .pl(z(TREE_INDENT))
        .py(z(1.))
        .child(line().top_0().w(px(1.)).map(|d| {
            if last {
                d.h(z(TREE_BRANCH_Y))
            } else {
                d.bottom_0()
            }
        }))
        .child(line().top(z(TREE_BRANCH_Y)).w(z(7.)).h(px(1.)))
        .child(row)
        .into_any_element()
}

/// A state as its icon alone, on a narrow row (the tooltip has the word).
pub(super) fn state_icon(st: &RowState, p: &Pal) -> AnyElement {
    let (g, color) = match st.icon {
        Some(RowIcon::Approve) => (Glyph::Shield, p.warn),
        Some(RowIcon::Login) => (Glyph::Login, p.warn),
        Some(RowIcon::Done) => (Glyph::Check, p.ok),
        Some(RowIcon::Failed) => (Glyph::Error, p.err),
        // Background, the one state without its own.
        None => (Glyph::Activity, p.ok),
    };
    glyph(g, 12., color, p.side).flex_none().into_any_element()
}

/// "#42 open", for the tooltip.
pub(super) fn pr_words(n: u64, state: Option<PrState>) -> String {
    let state = match state {
        Some(PrState::Open) => " (open)",
        Some(PrState::Draft) => " (draft)",
        Some(PrState::Merged) => " (merged)",
        Some(PrState::Closed) => " (closed)",
        None => "",
    };
    format!("pull request #{n}{state}")
}

/// `ago`'s "now" or "5m" as words.
pub(super) fn ago_words(ago: &str) -> String {
    if ago == "now" {
        "just now".into()
    } else {
        format!("{ago} ago")
    }
}

/// A project row's counts: pull requests, then chats.
pub(super) fn counts(tag: Div, prs: usize, chats: usize, p: &Pal) -> Div {
    let count = |g: Glyph, n: usize| {
        div()
            .flex()
            .items_center()
            .gap(z(3.))
            .child(glyph(g, 12., p.fa, p.side))
            .child(n.to_string())
    };
    tag.flex()
        .gap(z(8.))
        .when(prs > 0, |d| d.child(count(Glyph::PullRequest, prs)))
        .child(count(Glyph::Chat, chats))
}

pub(super) fn card_row(row: Stateful<Div>, c: Card, p: &Pal) -> Stateful<Div> {
    let group = c.group.clone();
    let line1 = div()
        .h(z(18.))
        .flex()
        .items_center()
        .gap(z(8.))
        .child(div().w(z(14.)).flex_none().child(glyph(
            if c.terminal {
                Glyph::Terminal
            } else {
                Glyph::Chat
            },
            14.,
            if c.dim { p.fa } else { p.mu },
            p.side,
        )))
        .child(
            div()
                .flex_1()
                // Never squeezed to nothing by the state beside it.
                .min_w(z(48.))
                .truncate()
                .text_color(if c.dim && !c.on { p.mu } else { p.tx })
                .when(c.on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(c.title),
        )
        .children(c.state);

    let part = |part: CardPart| {
        // The wake time is never cut; names give way to it.
        let keep = matches!(part, CardPart::Wakes(_));
        let (g, name) = match part {
            CardPart::Wakes(t) => (Glyph::Snooze, t),
            CardPart::Machine(n) => (Glyph::Monitor, n),
            CardPart::Project(n) | CardPart::Folder(n) => (Glyph::Folder, n),
            CardPart::Branch(n) => (Glyph::Branch, n),
        };
        div()
            .flex_shrink(if keep { 0. } else { 1. })
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(z(4.))
            .child(glyph(g, 11., p.fa, p.side).flex_none())
            .child(div().min_w(px(0.)).truncate().child(name))
    };
    let pr = c.pr.map(|(n, state)| {
        let (g, color) = match state {
            Some(PrState::Open) => (Glyph::PullRequest, p.ok),
            Some(PrState::Draft) => (Glyph::PrDraft, p.mu),
            Some(PrState::Merged) => (Glyph::PrMerged, p.acct),
            Some(PrState::Closed) => (Glyph::PrClosed, p.err),
            None => (Glyph::PullRequest, p.mu),
        };
        div()
            .flex()
            .items_center()
            .gap(z(3.))
            .child(glyph(g, 12., color, p.side))
            .child(format!("#{n}"))
    });
    let right = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(z(6.))
        .group_hover(group.clone(), |s| s.hidden())
        .when(c.acts_shown, |d| d.hidden())
        .children(pr)
        .children(c.mark);
    let pad = c.hover_pad;
    let line2 = div()
        .h(z(16.))
        // Under the title.
        .pl(z(22.))
        .flex()
        .items_center()
        .gap(z(8.))
        .overflow_hidden()
        .text_size(z(11.5))
        .line_height(z(16.))
        .text_color(p.fa)
        .group_hover(group, move |s| s.pr(z(pad)))
        .when(c.acts_shown, |d| d.pr(z(pad)))
        .children(c.line2.parts.into_iter().map(part))
        .children(c.line2.changes.map(|t| div().flex_none().child(t)))
        .child(div().flex_1())
        .child(right);

    row.flex()
        .flex_col()
        .gap(z(2.))
        .py(z(6.))
        .pl(z(6.))
        .pr(z(8.))
        .rounded(z(7.))
        .text_size(z(13.))
        .line_height(z(18.))
        .child(line1)
        .child(line2)
}

impl Shell {
    /// The distinct pull requests known for a project's chats.
    pub(super) fn project_prs(&self, w: &wraithgrid_core::config::Workspace) -> usize {
        let home = home_dir();
        w.panes
            .iter()
            .filter_map(|pane| {
                let branch = self.git_heads.get(&pane.cwd)?.branch;
                crate::changes::known_pr(&resolve_user_path(&pane.cwd, &home), branch.as_deref())
            })
            .map(|(n, _)| n)
            .collect::<std::collections::HashSet<_>>()
            .len()
    }
}

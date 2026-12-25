//! The sidebar's chat cards (#266), after Orca's: a roomy two-line block per chat, with no box
//! of its own at rest. Line 1 is the chat and its state, or how long ago it was active; line 2
//! its provider's logo in grey and where it runs. The pointer gives a card a soft fill, the
//! open chat's is stronger; no card has an edge. A thin tree line joins a project to its cards. Only drawing; what line 2 says is
//! `chat_places::card_line2`.

use super::*;
use crate::chat_places::{CardLine2, CardPart, RowIcon, RowState};
use wraithgrid_git::PrState;
use wraithgrid_i18n::t;

/// How far a project's cards sit in from the list's left edge, past the tree line (CSS px).
pub(super) const TREE_INDENT: f32 = 24.;
/// The tree line's x: under the middle of the project's icon.
const TREE_X: f32 = 15.5;
/// Where a branch meets a card (the middle of its line 1) and a plain row, below their top.
pub(super) const CARD_Y: f32 = 17.;
pub(super) const ROW_Y: f32 = 14.;
/// The hover buttons, small enough to cover line 2 only.
pub(super) const ACT_SIZE: f32 = 22.;

pub(super) struct Card {
    pub title: String,
    pub dim: bool,
    pub on: bool,
    /// The state word with its icon.
    pub state: Option<AnyElement>,
    pub line2: CardLine2,
    pub pr: Option<(u64, Option<PrState>)>,
    /// "5m", where the state would be.
    pub time: Option<String>,
    /// The provider's logo.
    pub mark: AnyElement,
    /// The room the hover buttons take on line 2.
    pub hover_pad: f32,
    pub group: SharedString,
    /// The hover buttons show without a hover: the focus is in the row, or its menu is open.
    pub acts_shown: bool,
}

/// One row of a project's list with its stretch of the tree line. Between rows the line runs on
/// with a branch to each; into the last one it turns with a round corner. `y`: where the branch
/// meets the row.
pub(super) fn tree_row(row: AnyElement, y: f32, last: bool, p: &Pal) -> AnyElement {
    const GAP: f32 = 1.;
    let ink = p.tx.opacity(0.22);
    let (y, reach) = (y + GAP, TREE_INDENT - TREE_X);
    let line = || div().absolute().left(z(TREE_X));
    div()
        .relative()
        .flex_none()
        .pl(z(TREE_INDENT))
        .py(z(GAP))
        .map(|d| {
            if last {
                d.child(
                    line()
                        .top_0()
                        .w(z(reach))
                        .h(z(y))
                        .border_l_1()
                        .border_b_1()
                        .border_color(ink)
                        .rounded_bl(crate::tokens::r2()),
                )
            } else {
                d.child(line().top_0().bottom_0().w(px(1.)).bg(ink))
                    // Beside the line, not over it: two see-through strokes would show darker.
                    .child(
                        line()
                            .ml(px(1.))
                            .top(z(y))
                            .w(z(reach - 1.))
                            .h(px(1.))
                            .bg(ink),
                    )
            }
        })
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
        Some(PrState::Open) => t!("(open)"),
        Some(PrState::Draft) => t!("(draft)"),
        Some(PrState::Merged) => t!("(merged)"),
        Some(PrState::Closed) => t!("(closed)"),
        None => "",
    };
    if state.is_empty() {
        t!("pull request #{n}", n = n)
    } else {
        t!("pull request #{n} {state}", n = n, state = state)
    }
}

/// `ago`'s "now" or "5m" as words.
pub(super) fn ago_words(ago: &str) -> String {
    crate::lang::ago_words(ago)
}

/// A card's fills under the pointer (or with its menu open) and selected; none at rest.
pub(super) fn fills(p: &Pal) -> (Hsla, Hsla) {
    (p.tx.opacity(0.055), p.tx.opacity(0.12))
}

/// A state that needs the user as a tinted label ("Needs you", "Failed").
pub(super) fn pill(word: &'static str, icon: Option<Glyph>, color: Hsla, p: &Pal) -> Div {
    div()
        .flex_none()
        .h(z(17.))
        .px(z(6.))
        .flex()
        .items_center()
        .gap(z(4.))
        .rounded(crate::tokens::r1())
        .bg(color.opacity(0.15))
        .text_size(z(11.))
        .line_height(z(17.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .children(icon.map(|g| glyph(g, 10., color, p.side)))
        .child(word)
}

pub(super) fn card_row(row: Stateful<Div>, c: Card, p: &Pal) -> Stateful<Div> {
    let line1 = div()
        .h(z(18.))
        .flex()
        .items_center()
        .gap(z(8.))
        .child(
            div()
                .flex_1()
                // Never squeezed to nothing by the state beside it.
                .min_w(z(48.))
                .truncate()
                .text_color(if c.dim && !c.on { p.mu } else { p.tx })
                .child(c.title),
        )
        .map(|d| match c.state {
            Some(state) => d.child(state),
            None => d.children(c.time.map(|t| {
                div()
                    .flex_none()
                    .text_size(z(11.))
                    .text_color(p.fa)
                    .child(t)
            })),
        });

    let part = |part: CardPart| {
        // The wake time is never cut; names give way to it.
        let keep = matches!(part, CardPart::Wakes(_));
        let (CardPart::Wakes(name)
        | CardPart::Machine(name)
        | CardPart::Project(name)
        | CardPart::Folder(name)
        | CardPart::Branch(name)) = part;
        div()
            .flex_shrink(if keep { 0. } else { 1. })
            .min_w(px(0.))
            .truncate()
            .child(name)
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
            .flex_none()
            .flex()
            .items_center()
            .gap(z(3.))
            .group_hover(c.group.clone(), |s| s.hidden())
            .when(c.acts_shown, |d| d.hidden())
            .child(glyph(g, 12., color, p.side))
            .child(format!("#{n}"))
    });
    let pad = c.hover_pad;
    let line2 = div()
        .h(z(16.))
        .flex()
        .items_center()
        .gap(z(6.))
        .overflow_hidden()
        .text_size(z(12.))
        .line_height(z(16.))
        .text_color(p.fa)
        .group_hover(c.group.clone(), move |s| s.pr(z(pad)))
        .when(c.acts_shown, |d| d.pr(z(pad)))
        .child(
            div()
                .w(z(14.))
                .flex_none()
                .flex()
                .justify_center()
                .child(c.mark),
        )
        .children(c.line2.parts.into_iter().map(part))
        .child(div().flex_1())
        .children(pr);

    row.flex()
        .flex_col()
        .gap(z(4.))
        .py(z(8.))
        .px(z(11.))
        .rounded(crate::tokens::r3())
        .text_size(z(13.))
        .line_height(z(18.))
        .child(line1)
        .child(line2)
}

/// Whether two names say the same: "Shop-Api-v2" and "Shop Api v2".
pub(super) fn same_name(a: &str, b: &str) -> bool {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    plain(a) == plain(b)
}

impl Shell {
    /// The folders of the chats with a card on show: in an open project, or pinned.
    pub(in crate::shell) fn sidebar_folders(&self) -> Vec<String> {
        let c = self.config();
        let open = &c.settings.sidebar_open_projects;
        c.workspaces
            .iter()
            .filter(|w| w.machine_id.is_none())
            .flat_map(|w| {
                let shown = open.contains(&w.id);
                w.panes.iter().filter(move |p| shown || p.pinned)
            })
            .map(|p| p.cwd.clone())
            .collect()
    }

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

#[cfg(test)]
mod tests {
    use super::same_name;
    use core::prelude::v1::test;

    #[test]
    fn a_folder_named_like_its_project_is_not_news() {
        assert!(same_name("Shop-Api-v2", "Shop Api v2"));
        assert!(same_name("shop", "Shop"));
        assert!(!same_name("backend", "Shop Api"));
    }
}

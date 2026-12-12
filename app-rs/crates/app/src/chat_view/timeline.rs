//! The run's timeline (#191) and its folded line (#181), as `chat.css` draws them: a
//! hairline down the gutter, one dot per step (grey done, red failed or denied, amber asked,
//! green blinking while it runs), and "Ran 3 commands" as a hollow node that opens the run.

use super::steps::{RowPlan, RunHead};
use super::ChatView;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::present::{tool_state, ToolState};
use wraithgrid_chat::ChatItem;

/// The gutter, the line's x and the dot's y (a 30px step row's middle).
const GUTTER: f32 = 20.;
const LINE_X: f32 = 12.;
const DOT_Y: f32 = 15.;

impl ChatView {
    /// A row of a run on its timeline: the gutter with the line and the step's dot.
    pub(super) fn on_timeline(
        &self,
        ix: usize,
        plan: &RowPlan,
        row: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if plan.run.is_none() {
            return row;
        }
        let theme = cx.theme().clone();
        let (color, size, blink) = match &self.thread.items[ix] {
            ChatItem::Tool(t) => match tool_state(t, plan.current) {
                ToolState::Error | ToolState::Denied => (theme.danger, 5., false),
                ToolState::Waiting => (theme.warning, 5., false),
                ToolState::Running => (theme.success, 5., true),
                ToolState::Stopped => (theme.input, 7., false),
                ToolState::Done => (theme.muted_foreground.opacity(0.7), 5., false),
            },
            _ => (theme.input, 4., false),
        };
        let line_top = if plan.cont { px(0.) } else { px(DOT_Y) };
        let line = div()
            .absolute()
            .left(px(LINE_X - 0.5))
            .top(line_top)
            .w(px(1.))
            .bg(theme.input)
            .map(|d| {
                if plan.end {
                    d.h(px(DOT_Y) - line_top)
                } else {
                    d.bottom_0()
                }
            });
        let dot = div()
            .absolute()
            .left(px(LINE_X - size / 2.))
            .top(px(DOT_Y - size / 2.))
            .size(px(size))
            .rounded_full()
            .map(|d| {
                if size == 7. {
                    d.border_1().border_color(color)
                } else {
                    d.bg(color)
                }
            });
        let dot = if blink {
            crate::motion::looping(
                dot,
                SharedString::from(format!("blink-{ix}")),
                1200,
                0.,
                |t| t,
                |d, t| d.opacity(1. - 0.65 * (1. - (t * 2. - 1.).abs())),
            )
        } else {
            dot.into_any_element()
        };
        div()
            .relative()
            .pl(px(GUTTER))
            // A run of one row has no line, only its dot.
            .when(plan.cont || !plan.end, |d| d.child(line))
            .child(dot)
            .child(row)
            .into_any_element()
    }

    /// The folded run as one line: what it did, what failed, a chevron; it opens the run.
    pub(super) fn run_line(&self, ix: usize, h: &RunHead, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = self.thread.items[ix].id().to_string();
        let key = format!("run:{id}");
        div()
            .id(SharedString::from(format!("runl-{id}")))
            .role(Role::Button)
            .aria_label(h.label.clone())
            .aria_expanded(h.open)
            .relative()
            .h(px(30.))
            .pl(px(GUTTER))
            .pr_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded_md()
            .text_size(px(13.))
            .text_color(theme.muted_foreground)
            .cursor_pointer()
            .hover(|d| d.text_color(theme.foreground))
            .when(h.down, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(LINE_X - 0.5))
                        .top(px(DOT_Y + 3.5))
                        .bottom_0()
                        .w(px(1.))
                        .bg(theme.input),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(px(LINE_X - 3.5))
                    .top(px(DOT_Y - 3.5))
                    .size(px(7.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme.input),
            )
            .child(super::ic::chevron(
                format!("{}-runchev-{ix}", self.pane_id),
                h.open,
                12.,
                theme.muted_foreground,
            ))
            .child(h.label.clone())
            .when(!h.failed.is_empty(), |d| {
                d.child(div().text_color(theme.danger).child(h.failed.clone()))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&key, cx)))
            .into_any_element()
    }
}

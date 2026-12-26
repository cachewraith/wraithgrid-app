//! "Jump to latest" (#202, React `JumpToLatest.tsx` + `lib/chat-jump.ts`): a pill centered just
//! over the message box, only when the reader scrolled up and the newest content is really out
//! of view; "New messages" once something new came; a click glides to the end, eased, and then
//! follows the answer again. The rules are pure and tested without a window.

use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use super::ChatView;
use crate::a11y::A11y as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::{ChatItem, ItemLevel};

/// A gap to the end under this many px is the end (`END_SLACK`).
pub(super) const END_SLACK: f32 = 3.;
/// The smooth jump's length (`JUMP_MIN_MS`/`JUMP_MAX_MS`).
pub(super) const JUMP_MIN_MS: f32 = 250.;
pub(super) const JUMP_MAX_MS: f32 = 400.;
/// `--ui-time`: the pill fades in and out over it.
const FADE: Duration = Duration::from_millis(180);
/// A capped live view never has fewer items than this (`LIVE_KEEP`).
const CAPPED_MIN: usize = wraithgrid_chat::thread::LIVE_KEEP;
/// Panes this narrow (the box this narrow, 20px padding each side) show only the arrow.
const NARROW_BOX: f32 = 200.;

/// Where the conversation stood when the reader went up.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct JumpMark {
    pub id: Option<String>,
    pub approval: Option<String>,
}

/// The approval being waited for: always among the last items.
fn waiting(items: &[ChatItem]) -> Option<String> {
    items.iter().rev().take(20).find_map(|it| match it {
        ChatItem::Tool(t) => t
            .approval
            .as_ref()
            .filter(|a| a.decided.is_none())
            .map(|a| a.req_id.clone()),
        _ => None,
    })
}

pub(super) fn jump_mark(items: &[ChatItem]) -> JumpMark {
    JumpMark {
        id: items.last().map(|i| i.id().to_string()),
        approval: waiting(items),
    }
}

/// What counts as new: something to read. Not a turn's end, a divider or the CLI's own notes.
fn counts(it: &ChatItem) -> bool {
    match it {
        ChatItem::User { .. }
        | ChatItem::Assistant { .. }
        | ChatItem::Tool(_)
        | ChatItem::Handoff { .. } => true,
        ChatItem::Notice { level, .. } => *level == ItemLevel::Error,
        ChatItem::Turn { error, .. } => error.is_some(),
        ChatItem::Thinking { .. } => false,
    }
}

/// Whether an item or an approval arrived since `mark`; more text in an item is not new.
pub(super) fn has_new_since(items: &[ChatItem], mark: &JumpMark) -> bool {
    let asked = waiting(items);
    if asked.is_some() && asked != mark.approval {
        return true;
    }
    let mut any = false;
    for it in items.iter().rev() {
        if mark.id.as_deref() == Some(it.id()) {
            return any;
        }
        any |= counts(it);
    }
    // The marked item is gone: cut by the cap (what is left came later), or rewound away.
    any && (mark.id.is_none() || items.len() >= CAPPED_MIN)
}

/// The newest content is really out of view (`gap`: px from the view's bottom to the end,
/// None while unmeasured, i.e. far), and the reader left it.
pub(super) fn show_jump(following: bool, gap: Option<f32>, view_h: f32) -> bool {
    if following || view_h <= 0. {
        return false;
    }
    gap.is_none_or(|g| g >= END_SLACK)
}

/// How far from the end the smooth scroll starts, and how long it runs, for a `gap` px way in
/// a box `view` px high (None: unmeasured, far). A long way goes most of the way at once: only
/// the last screen moves.
pub(super) fn jump_plan(gap: Option<f32>, view: f32) -> (f32, f32) {
    let from = match gap {
        Some(g) if g <= view * 1.5 => g.max(0.),
        _ => view,
    };
    (from, (JUMP_MIN_MS + from / 8.).min(JUMP_MAX_MS))
}

/// Ease out (cubic): fast away, gentle landing.
pub(super) fn ease_out(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

/// The gap left to the end at `t` (0–1) of a jump that started `from` px away: aimed at the
/// end as it is now (a stream may move it), so it lands on it exactly at t = 1.
pub(super) fn gap_at(from: f32, t: f32) -> f32 {
    from * (1. - ease_out(t))
}

/// A smooth jump in progress.
#[derive(Debug, Clone, Copy)]
pub(super) enum Jump {
    /// Most of a long way was jumped this frame; the glide starts when the end is measured.
    Pending,
    Gliding {
        at: Instant,
        from: f32,
        ms: f32,
    },
}

/// The pill's state: whether it shows and since when (for the fade), the mark taken when the
/// reader went up, and the jump running.
#[derive(Debug, Default)]
pub(super) struct JumpState {
    pub on: bool,
    pub changed: Option<Instant>,
    pub mark: Option<JumpMark>,
    pub jump: Option<Jump>,
}

impl ChatView {
    /// Px from the view's bottom to the end of the conversation (the tail entry's bottom), or
    /// None when it was never measured (rows out of sight in a long chat: far).
    pub(super) fn end_gap(&self) -> Option<f32> {
        let last = self.list.item_count().checked_sub(1)?;
        let view = self.list.viewport_bounds();
        self.list
            .bounds_for_item(last)
            .map(|b| f32::from(b.bottom() - view.bottom()).max(0.))
    }

    /// Before the frame: the pill on or off (with its fade), the "new" mark, and one step of a
    /// smooth jump.
    pub(super) fn sync_jump(&mut self, window: &mut Window) {
        self.jump_step(window);
        let view_h = f32::from(self.list.viewport_bounds().size.height);
        let on = !self.thread.items.is_empty()
            && self.jp.jump.is_none()
            && show_jump(!self.x.unstuck, self.end_gap(), view_h);
        if on && self.jp.mark.is_none() {
            self.jp.mark = Some(jump_mark(&self.thread.items));
        }
        if !self.x.unstuck {
            self.jp.mark = None;
        }
        if on != self.jp.on {
            self.jp.on = on;
            // Reversing mid-fade starts from where the fade is.
            let now = Instant::now();
            let done = self.jp.changed.map_or(FADE, |at| (now - at).min(FADE));
            self.jp.changed = Some(now - (FADE - done));
        }
        if self.jp.changed.is_some_and(|at| at.elapsed() < FADE) {
            window.request_animation_frame();
        }
    }

    /// Starts the smooth jump to the end (`jumpPlan`).
    pub(super) fn start_jump(&mut self) {
        let view = f32::from(self.list.viewport_bounds().size.height);
        let gap = self.end_gap();
        let (from, ms) = jump_plan(gap, view);
        self.glide.stop();
        // `motionMs(plan.ms)`: Faster halves the glide; with motion off it lands at once.
        let x = crate::motion::x();
        if x <= 0. {
            self.jp.jump = None;
            self.follow_end();
            return;
        }
        let ms = ms * x;
        match gap {
            Some(g) if g <= view * 1.5 => {
                self.jp.jump = Some(Jump::Gliding {
                    at: Instant::now(),
                    from,
                    ms,
                });
            }
            _ => {
                // Most of the way at once: a screen over the end, then glide the rest.
                let last = self.list.item_count().saturating_sub(1);
                self.list.scroll_to(ListOffset {
                    item_ix: last,
                    offset_in_item: px(0.),
                });
                self.list.scroll_by(px(-view));
                self.jp.jump = Some(Jump::Pending);
            }
        }
        // The next render steps it and asks for the frames after (`jump_step`).
    }

    /// The reader scrolled by hand: a jump in progress stops where it is.
    pub(super) fn cancel_jump(&mut self) {
        self.jp.jump = None;
    }

    /// One frame of a smooth jump: the gap that should be left now, from the gap there is.
    fn jump_step(&mut self, window: &mut Window) {
        let Some(jump) = self.jp.jump else {
            return;
        };
        let gap = self.end_gap();
        let (at, from, ms) = match (jump, gap) {
            (Jump::Gliding { at, from, ms }, _) => (at, from, ms),
            (Jump::Pending, Some(g)) => {
                let (from, ms) =
                    jump_plan(Some(g), f32::from(self.list.viewport_bounds().size.height));
                let ms = (ms * crate::motion::x()).max(1.);
                let at = Instant::now();
                self.jp.jump = Some(Jump::Gliding { at, from, ms });
                (at, from, ms)
            }
            (Jump::Pending, None) => {
                // Still not measured after a frame: land on the end.
                self.jp.jump = None;
                self.follow_end();
                return;
            }
        };
        let t = at.elapsed().as_secs_f32() * 1000. / ms;
        if t >= 1. {
            self.jp.jump = None;
            self.follow_end();
            return;
        }
        if let Some(g) = gap {
            let step = g - gap_at(from, t);
            if step > 0. {
                self.list.scroll_by(px(step));
            }
        } else {
            self.jp.jump = None;
            self.follow_end();
            return;
        }
        window.request_animation_frame();
    }

    /// The pill, in a row of no height between the conversation and the box (`.chat-jump-at`).
    pub(super) fn jump_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let changed = self.jp.changed?;
        // Reduced motion: `.chat-jump { transition: none }`, so it shows or hides at once.
        let x = crate::motion::x();
        let t = if x <= 0. {
            1.
        } else {
            (changed.elapsed().as_secs_f32() / (FADE.as_secs_f32() * x)).min(1.)
        };
        let t = crate::motion::ui_ease()(t);
        let opacity = if self.jp.on { t } else { 1. - t };
        if opacity <= 0. && !self.jp.on {
            return None;
        }
        let theme = cx.theme();
        let fresh = self
            .jp
            .mark
            .as_ref()
            .is_some_and(|m| has_new_since(&self.thread.items, m));
        let label = if fresh {
            t!("New messages")
        } else {
            t!("Jump to latest")
        };
        let narrow = {
            let w = self.box_w.get();
            w > 0. && w <= NARROW_BOX
        };
        let on = self.jp.on;
        let pill = div()
            .id(SharedString::from(format!("jump-{}", self.pane_id)))
            .a11y_button(label)
            .h(px(30.))
            .when(narrow, |d| d.px(px(8.)))
            .when(!narrow, |d| d.pl(px(10.)).pr(px(12.)))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(10.))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.foreground.opacity(0.1))
            .text_color(theme.foreground)
            .text_size(px(12.5))
            .whitespace_nowrap()
            .opacity(opacity)
            .child(super::ic::ic("ArrowDown", 14., theme.foreground))
            .when(!narrow, |d| d.child(label))
            .when(on, |d| {
                let raise = theme.muted;
                d.cursor_pointer()
                    .hover(|d| d.bg(raise))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.start_jump();
                        // Back to the box, as a click on the pill leaves it.
                        let focus = this.composer_focus(cx);
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
            });
        Some(
            div()
                .relative()
                .h(px(0.))
                .w_full()
                .flex_shrink_0()
                .child(
                    div()
                        .absolute()
                        .bottom(px(6.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(pill),
                )
                // `<span class="sr-only" role="status">`: "New messages" is said as it comes.
                .child(crate::a11y::live_region(
                    SharedString::from(format!("jump-say-{}", self.pane_id)),
                    Role::Status,
                    if on && fresh { t!("New messages") } else { "" },
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ease_out, gap_at, has_new_since, jump_mark, jump_plan, show_jump, CAPPED_MIN, JUMP_MAX_MS,
        JUMP_MIN_MS,
    };
    use wraithgrid_chat::{ChatItem, ToolApproval, ToolItem, ToolKind};

    fn user(id: &str) -> ChatItem {
        ChatItem::User {
            id: id.into(),
            text: id.into(),
            images: 0,
            thumbs: None,
            at: None,
        }
    }
    fn agent(id: &str, text: &str) -> ChatItem {
        ChatItem::Assistant {
            id: id.into(),
            text: text.into(),
            at: None,
        }
    }
    fn turn(id: &str) -> ChatItem {
        ChatItem::Turn {
            id: id.into(),
            cost_usd: None,
            duration_ms: Some(5.),
            error: None,
        }
    }
    fn tool(id: &str, req: Option<&str>) -> ChatItem {
        ChatItem::Tool(ToolItem {
            id: id.into(),
            name: "Bash".into(),
            tool_kind: ToolKind::Shell,
            subtitle: String::new(),
            preview: None,
            output: None,
            is_error: false,
            approval: req.map(|r| ToolApproval {
                req_id: r.into(),
                can_always: false,
                decided: None,
                questions: None,
                answers: None,
            }),
            result: None,
            at: None,
            end_at: None,
        })
    }

    #[test]
    fn shows_only_with_the_end_out_of_view_and_following_off() {
        assert!(show_jump(false, Some(300.), 400.));
        assert!(!show_jump(true, Some(300.), 400.));
        assert!(!show_jump(false, Some(0.), 400.));
        // Rounding is not "out of view".
        assert!(!show_jump(false, Some(1.6), 400.));
        assert!(show_jump(false, Some(3.), 400.));
        // Unmeasured: far away.
        assert!(show_jump(false, None, 400.));
        // No box yet.
        assert!(!show_jump(false, Some(300.), 0.));
    }

    #[test]
    fn a_new_item_is_new_more_text_is_not() {
        let items = vec![user("u1"), agent("a1", "half")];
        let mark = jump_mark(&items);
        assert!(!has_new_since(&items, &mark));
        assert!(!has_new_since(
            &[user("u1"), agent("a1", "half and more")],
            &mark
        ));
        let mut more = items.clone();
        more.push(tool("t1", None));
        assert!(has_new_since(&more, &mark));
        let mut more = items.clone();
        more.push(agent("a2", "a2"));
        assert!(has_new_since(&more, &mark));
    }

    #[test]
    fn the_end_of_a_turn_is_not_new() {
        let items = vec![user("u1"), agent("a1", "a1")];
        let mark = jump_mark(&items);
        let mut more = items.clone();
        more.push(turn("x"));
        assert!(!has_new_since(&more, &mark));
    }

    #[test]
    fn an_approval_on_a_tool_already_there_is_new() {
        let mark = jump_mark(&[user("u1"), tool("t1", None)]);
        assert!(has_new_since(&[user("u1"), tool("t1", Some("r1"))], &mark));
        let asked = vec![user("u1"), tool("t1", Some("r1"))];
        assert!(!has_new_since(&asked, &jump_mark(&asked)));
    }

    #[test]
    fn a_rewound_view_is_not_new_a_capped_one_is() {
        let mark = jump_mark(&[user("u1"), agent("a1", "a1")]);
        assert!(!has_new_since(&[user("u0")], &mark));
        let capped: Vec<_> = (0..CAPPED_MIN)
            .map(|i| agent(&format!("n{i}"), "x"))
            .collect();
        assert!(has_new_since(&capped, &mark));
    }

    #[test]
    fn plan_runs_250_to_400ms_and_moves_only_the_last_screen_of_a_long_way() {
        // jumpPlan(900, 1000, 500): 100 px away.
        assert_eq!(jump_plan(Some(100.), 500.), (100., 262.5));
        // jumpPlan(0, 1000, 800): 1000 px in an 800 px box.
        assert_eq!(jump_plan(Some(1000.), 800.), (1000., 375.));
        // Far, or unmeasured: one screen.
        assert_eq!(jump_plan(Some(49_400.), 600.), (600., 325.));
        assert_eq!(jump_plan(None, 600.), (600., 325.));
        assert!(jump_plan(Some(5000.), 600.).1 <= JUMP_MAX_MS);
        assert_eq!(jump_plan(Some(0.), 600.).1, JUMP_MIN_MS);
    }

    #[test]
    fn eases_out_and_lands_on_the_end() {
        assert_eq!(ease_out(0.), 0.);
        assert_eq!(ease_out(1.), 1.);
        assert!(ease_out(0.5) > 0.5);
        assert_eq!(ease_out(2.), 1.);
        assert_eq!(gap_at(900., 0.), 900.);
        assert_eq!(gap_at(900., 1.), 0.);
        assert!(gap_at(900., 0.5) < 450.);
    }
}

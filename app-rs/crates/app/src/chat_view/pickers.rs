//! The chips in the box (`ModelPicker.tsx`): account, model, effort and permission mode. Each
//! opens a short list above it (`ChipMenu`, drawn over the window so the pane never clips it);
//! a click outside or Esc closes it. Lists come from the CLI; nothing is hard-coded per model.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::{cycle_modes, effort_label, ChatMode, CHAT_MODES};

use super::{ChatView, Picker};

/// What each effort level does (`EFFORT_HINT`).
fn effort_hint(effort: &str) -> &'static str {
    match effort {
        "low" => "Quickest answers, least thinking",
        "medium" => "Balanced",
        "high" => "Thinks longer on hard problems",
        "xhigh" => "Even longer",
        "max" => "As long as it takes",
        _ => "",
    }
}

/// A list above the element it is a child of (`ChipMenu`): its bottom edge at the parent's
/// top, at the parent's left (or right) edge, kept on screen.
pub(super) fn above(menu: impl IntoElement, right: bool) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .when(right, |d| d.right_0())
        .when(!right, |d| d.left_0())
        .child(
            deferred(
                anchored()
                    .anchor(if right {
                        Anchor::BottomRight
                    } else {
                        Anchor::BottomLeft
                    })
                    .offset(point(px(0.), px(-6.)))
                    .snap_to_window_with_margin(px(8.))
                    // `pol-up`: a picker rises in over 0.2s.
                    .child(crate::motion::rise_in(menu, "pop", 200, 6.)),
            )
            .with_priority(2),
        )
        .into_any_element()
}

/// A list's frame: a popover that scrolls past its height and keeps clicks to itself. It
/// sets its own text color and weight: it is drawn inside the chip that opens it, and would
/// take that chip's (muted, or red in Full access) otherwise (#203).
pub(super) fn pop_frame(id: impl Into<ElementId>, width: f32, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .occlude()
        .text_color(theme.foreground)
        .font_weight(FontWeight::NORMAL)
        .w(px(width))
        .max_h(px(420.))
        .overflow_y_scroll()
        // `.mp-pop` / `.cm` (parts.css): 6px in, radius 12 (`--pop-r`), no border but an
        // `--edge` hairline, the pop shadow, on `--panel`.
        .p(px(6.))
        .rounded(px(12.))
        .border_1()
        .border_color(theme.foreground.opacity(0.1))
        .bg(theme.popover)
        .shadow(pop_shadow(cx))
        .flex()
        .flex_col()
        .text_sm()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// The menus' shadow (parts.css): `0 4px 12px` at 16% and `0 24px 60px -14px` at 50% on
/// dark; `0 3px 10px` at 6% and `0 24px 56px -16px` at 22% on light.
pub(super) fn pop_shadow(cx: &App) -> Vec<BoxShadow> {
    let dark = cx.theme().is_dark();
    let s = |y: f32, blur: f32, spread: f32, a: f32| BoxShadow {
        color: hsla(0., 0., 0., a),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    if dark {
        vec![s(4., 12., 0., 0.16), s(24., 60., -14., 0.5)]
    } else {
        vec![s(3., 10., 0., 0.06), s(24., 56., -16., 0.22)]
    }
}

/// One choice in a list (`Option`): name and hint, a tick when it is the current one.
fn option(
    id: String,
    name: String,
    hint: String,
    on: bool,
    disabled: bool,
    danger: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let fa = crate::theme::faint(cx);
    // `.mp-opt`: 8px 10px, gap 10, radius 9; hover `--hover`. The current one is only its
    // tick in `--acct` (no fill); the name 13px at 500, the hint 11.5px `--fa`.
    div()
        .id(SharedString::from(id))
        .role(Role::ListItem)
        .aria_label(name.clone())
        .aria_selected(on)
        .py(px(8.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(9.))
        .when(disabled, |d| d.opacity(0.5))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(|d| d.bg(theme.secondary))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .when(danger, |d| d.text_color(theme.danger))
                        .child(name),
                )
                .when(!hint.is_empty(), |d| {
                    d.child(div().text_size(px(11.5)).text_color(fa).child(hint))
                }),
        )
        .child(
            div()
                .flex_none()
                .w(px(14.))
                .when(on, |d| d.child(super::ic::ic("Check", 14., theme.link))),
        )
}

/// The quiet line under a list.
fn foot(text: String, cx: &App) -> Div {
    div()
        .px_2()
        .pt_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

impl ChatView {
    /// The effort levels the chosen model takes (the CLI says); empty: no effort chip.
    pub(super) fn efforts(&self) -> Vec<String> {
        self.current_model()
            .map(|m| m.efforts)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| effort_label(e).is_some())
            .collect()
    }

    /// The modes this CLI has (all, unless it said otherwise); auto only where the model has
    /// it (or it is on already).
    fn modes(&self) -> Vec<ChatMode> {
        let auto = self.current_model().is_some_and(|m| m.auto_mode);
        let now = self.current_mode();
        CHAT_MODES
            .into_iter()
            .filter(|m| {
                self.thread
                    .controls
                    .as_ref()
                    .is_none_or(|c| c.modes.contains(m))
            })
            .filter(|m| *m != ChatMode::Auto || auto || now == ChatMode::Auto)
            .collect()
    }

    /// The modes Shift+Tab steps through: Claude Code's, as far as this CLI has them.
    fn cycle_list(&self) -> Vec<ChatMode> {
        let auto = self.current_model().is_some_and(|m| m.auto_mode);
        cycle_modes(auto)
            .into_iter()
            .filter(|m| {
                self.thread
                    .controls
                    .as_ref()
                    .is_none_or(|c| c.modes.contains(m))
            })
            .collect()
    }

    /// Shift+Tab steps through the modes, as in Claude Code.
    pub(super) fn cycle_mode(&mut self, cx: &mut Context<Self>) {
        let modes = self.cycle_list();
        let Some(first) = modes.first().copied() else {
            return;
        };
        let now = self.current_mode();
        let next = modes
            .iter()
            .position(|x| *x == now)
            .map_or(first, |i| modes[(i + 1) % modes.len()]);
        self.choose_mode(next, cx);
    }

    /// A click anywhere outside an open list closes it.
    pub(super) fn popover_scrim(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.popover_open() {
            return None;
        }
        let size = window.viewport_size();
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id(SharedString::from(format!("scrim-{}", self.pane_id)))
                        .occlude()
                        .w(size.width)
                        .h(size.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.close_popovers(cx);
                                this.composer.update(cx, |c, cx| c.focus(window, cx));
                            }),
                        ),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// The model list (`ModelPicker`).
    fn model_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let models = self.models();
        let want = self.setup.model.clone().unwrap_or_else(|| "default".into());
        let frame = pop_frame("model-pop", 320., cx)
            .role(Role::Dialog)
            .aria_label("Model");
        if models.is_empty() {
            return frame
                .child(foot(
                    "The model list appears once the chat has started.".into(),
                    cx,
                ))
                .into_any_element();
        }
        frame
            .children(models.into_iter().map(|m| {
                let value = m.value.clone();
                option(
                    format!("model-{}", m.value),
                    m.label.clone(),
                    m.description.clone(),
                    m.value == want,
                    false,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.choose_model(value.clone(), cx)))
            }))
            .into_any_element()
    }

    /// The effort list (`EffortPicker`): it restarts the process, so not while a turn runs.
    fn effort_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.thread.busy;
        let levels = self.efforts();
        pop_frame("effort-pop", 280., cx)
            .role(Role::Dialog)
            .aria_label("Effort")
            .children(
                std::iter::once(None)
                    .chain(levels.into_iter().map(Some))
                    .map(|e| {
                        let (name, hint) = match &e {
                            None => ("Auto".to_string(), "The model's own default"),
                            Some(l) => (
                                effort_label(l).unwrap_or(l.as_str()).to_string(),
                                effort_hint(l),
                            ),
                        };
                        let on = self.setup.effort == e;
                        option(
                            format!("effort-{}", e.as_deref().unwrap_or("auto")),
                            name,
                            hint.to_string(),
                            on,
                            busy,
                            false,
                            cx,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.choose_effort(e.clone(), cx)),
                        )
                    }),
            )
            .child(foot(
                if busy {
                    "Can change after this turn.".into()
                } else {
                    "Changing it restarts the chat; it carries on.".into()
                },
                cx,
            ))
            .into_any_element()
    }

    /// The mode list (`ModeList`): Full access takes a second click.
    fn mode_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.current_mode();
        let asks = self.thread.controls.as_ref().is_none_or(|c| c.approvals);
        let modes = self.modes();
        let cycle = modes
            .iter()
            .filter(|m| !matches!(m, ChatMode::DontAsk | ChatMode::BypassPermissions))
            .count();
        pop_frame("mode-pop", 320., cx)
            .role(Role::Dialog)
            .aria_label("Mode")
            .children(modes.into_iter().map(|m| {
                let bypass = m == ChatMode::BypassPermissions;
                let confirming = bypass && self.x.bypass_confirm && current != m;
                // A CLI that can't ask in a chat refuses what would ask instead.
                let hint = match m {
                    ChatMode::Default if !asks => {
                        "Refuses edits and commands that need approval (it can't ask here)"
                    }
                    ChatMode::AcceptEdits if !asks => {
                        "Edits files on its own; refuses commands that need approval"
                    }
                    _ => m.hint(),
                };
                option(
                    format!("mode-{}", m.as_str()),
                    if confirming {
                        "Click again for full access".into()
                    } else {
                        m.label().into()
                    },
                    hint.into(),
                    m == current,
                    false,
                    bypass,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    // Running everything unasked takes a second click.
                    if bypass && this.current_mode() != m && !this.x.bypass_confirm {
                        this.x.bypass_confirm = true;
                        return cx.notify();
                    }
                    this.choose_mode(m, cx)
                }))
            }))
            .child(foot(
                format!(
                    "Shift+Tab switches between the first {}.",
                    match cycle {
                        1 => "one".to_string(),
                        2 => "two".to_string(),
                        3 => "three".to_string(),
                        4 => "four".to_string(),
                        n => n.to_string(),
                    }
                ),
                cx,
            ))
            .into_any_element()
    }

    /// Account, model, effort and mode chips in the box; each opens its list above it.
    pub(super) fn choices_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let account = self.account_chip(cx);
        let theme = cx.theme().clone();
        // A narrow box (a split pane, the Changes panel open): the chips go short, as
        // `.mp-short` under `@container ccrow (max-width: 640px)`; tooltips keep the words.
        let narrow = self.box_w.get() > 0. && self.box_w.get() <= 640.;
        let mut chip = |id: &'static str,
                        label: String,
                        short: Option<AnyElement>,
                        aria: String,
                        which: Picker,
                        danger: bool| {
            let open = self.picker == Some(which);
            let list = open.then(|| match which {
                Picker::Model => self.model_list(cx),
                Picker::Effort => self.effort_list(cx),
                Picker::Mode => self.mode_list(cx),
            });
            div()
                .id(id)
                .relative()
                .role(Role::Button)
                .aria_label(aria)
                .aria_expanded(open)
                .flex_none()
                .px_2()
                .h(px(28.))
                .flex()
                .items_center()
                .rounded_md()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .text_color(if danger {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .hover(|d| d.bg(theme.secondary))
                .when(open, |d| d.bg(theme.secondary))
                .map(|d| match short {
                    Some(s) if narrow => d.px(px(7.)).child(s),
                    _ => d.child(label),
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let was = this.picker == Some(which);
                    this.close_popovers(cx);
                    if !was {
                        this.picker = Some(which);
                    }
                    cx.notify();
                }))
                .children(list.map(|l| above(l, false)))
        };
        let model = self.model_label();
        let model_chip = chip(
            "pick-model",
            model.clone(),
            Some(short_model_label(&model).into_any_element()),
            format!("Model: {model}. Change"),
            Picker::Model,
            false,
        );
        let effort_chip = (!self.efforts().is_empty()).then(|| {
            let label = self
                .setup
                .effort
                .as_deref()
                .and_then(effort_label)
                .unwrap_or("Auto effort")
                .to_string();
            let lit = EFFORTS
                .iter()
                .position(|e| Some(*e) == self.setup.effort.as_deref())
                .map_or(0, |i| i + 1);
            chip(
                "pick-effort",
                label.clone(),
                Some(effort_bars(lit, theme.muted_foreground)),
                format!("Effort: {label}. Change"),
                Picker::Effort,
                false,
            )
        });
        let mode = self.current_mode();
        let mode_icon = match mode {
            ChatMode::Default => "Shield",
            ChatMode::AcceptEdits => "Pencil",
            ChatMode::Plan => "List",
            ChatMode::Auto => "Sparkle",
            ChatMode::DontAsk => "Skip",
            ChatMode::BypassPermissions => "Warn",
        };
        let mode_color = if mode == ChatMode::BypassPermissions {
            theme.danger
        } else {
            theme.muted_foreground
        };
        let mode_chip = chip(
            "pick-mode",
            mode.label().to_string(),
            Some(super::ic::ic(mode_icon, 14., mode_color)),
            format!("Mode: {}. Change (Shift+Tab)", mode.label()),
            Picker::Mode,
            mode == ChatMode::BypassPermissions,
        );
        div()
            .flex_shrink(1.)
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(account)
            .child(model_chip)
            .children(effort_chip)
            .child(mode_chip)
            .into_any_element()
    }
}

/// `CHAT_EFFORTS`, low to max.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// `shortModelLabel`: "Opus 5.5" stays, "claude-sonnet-4-5 (1M)" becomes "sonnet-4-5"…
pub(super) fn short_model_label(label: &str) -> String {
    const SHORT_MAX: usize = 12;
    let no_paren = {
        let mut out = String::new();
        let mut depth = 0;
        for ch in label.chars() {
            match ch {
                '(' => depth += 1,
                ')' if depth > 0 => {
                    depth -= 1;
                    out.push(' ');
                }
                _ if depth == 0 => out.push(ch),
                _ => {}
            }
        }
        out
    };
    let lower = no_paren.trim_start().to_lowercase();
    let rest = if lower.starts_with("claude") {
        no_paren.trim_start()["claude".len()..].trim_start_matches([' ', '-'])
    } else {
        no_paren.trim_start()
    };
    let plain = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    if plain.is_empty() {
        return label.trim().to_string();
    }
    if plain.chars().count() <= SHORT_MAX {
        return plain;
    }
    let words: Vec<&str> = plain.split(' ').collect();
    if words.len() > 1 {
        let (first, second) = (words[0], words[1]);
        if second.starts_with(|c: char| c.is_ascii_digit())
            && first.chars().count() + second.chars().count() < SHORT_MAX
        {
            return format!("{first} {second}");
        }
        return first.chars().take(SHORT_MAX).collect();
    }
    plain.chars().take(SHORT_MAX).collect()
}

/// `EffortGlyph`: five rising bars, one more lit per level; Auto lights none.
fn effort_bars(lit: usize, color: Hsla) -> AnyElement {
    div()
        .flex()
        .items_end()
        .gap(px(1.))
        .h(px(12.))
        .children((0..5).map(|i| {
            div()
                .w(px(2.))
                .h(px(2. + i as f32 * 2.))
                .rounded(px(0.5))
                .bg(color.opacity(if i < lit { 1. } else { 0.45 }))
        }))
        .into_any_element()
}

#[cfg(test)]
mod short_tests {
    use super::short_model_label;

    #[test]
    fn model_labels_go_short_like_react() {
        assert_eq!(short_model_label("Opus 5.5"), "Opus 5.5");
        assert_eq!(short_model_label("Default (recommended)"), "Default");
        assert_eq!(short_model_label("claude-sonnet-5-5"), "sonnet-5-5");
        assert_eq!(
            short_model_label("Sonnet 5.5 with a very long name"),
            "Sonnet 5.5"
        );
    }
}

//! The chips in the box (`ModelPicker.tsx`): account, model, effort and permission mode. Each
//! opens a short list above it (`ChipMenu`, drawn over the window so the pane never clips it);
//! a click outside or Esc closes it. Lists come from the CLI; nothing is hard-coded per model.

use crate::tokens::cpx;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::composer::{model_tabs, tab_of, ModelTab, PopupPlace};
use wraithgrid_chat::{cycle_modes, effort_label, ChatMode, CHAT_MODES};
use wraithgrid_i18n::{t, tn};

use super::{ChatView, Picker};
use crate::a11y::A11y as _;
use wraithgrid_chat::ChatModel;

/// What each effort level does (`EFFORT_HINT`).
fn effort_hint(effort: &str) -> &'static str {
    match effort {
        "low" => t!("Quickest answers, least thinking"),
        "medium" => t!("Balanced"),
        "high" => t!("Thinks longer on hard problems"),
        "xhigh" => t!("Even longer"),
        "max" => t!("As long as it takes"),
        _ => "",
    }
}

/// A list at the chip it is a child of (`ChipMenu`), at the chip's left (or right) edge,
/// kept on screen: its bottom 6px over the chip's top, or, when `place` drops it (#260), its
/// top `dy` px under the chip's top (6px under the box).
pub(super) fn pop_at(
    menu: impl IntoElement,
    right: bool,
    (place, dy): (PopupPlace, f32),
) -> AnyElement {
    let anchor = match (place.below, right) {
        (false, false) => Anchor::BottomLeft,
        (false, true) => Anchor::BottomRight,
        (true, false) => Anchor::TopLeft,
        (true, true) => Anchor::TopRight,
    };
    div()
        .absolute()
        .top_0()
        .when(right, |d| d.right_0())
        .when(!right, |d| d.left_0())
        .child(
            deferred(
                anchored()
                    .anchor(anchor)
                    .offset(point(
                        px(0.),
                        px(if place.below { dy } else { -super::place::GAP }),
                    ))
                    .snap_to_window_with_margin(cpx(8.))
                    // `pol-up`: a picker rises in over 0.2s (a dropped one comes down).
                    .child(crate::motion::rise_in(
                        menu,
                        "pop",
                        200,
                        if place.below { -6. } else { 6. },
                    )),
            )
            .with_priority(2),
        )
        .into_any_element()
}

/// About how tall a list of `rows` options (`.mp-opt`, two lines: 49px) wants to be, with its
/// 6px padding and `extra` (a foot line, a heading).
pub(super) fn list_want(rows: usize, extra: f32) -> f32 {
    12. + 49. * rows as f32 + extra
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
        .max_h(cpx(420.))
        .overflow_y_scroll()
        // `.mp-pop` / `.cm` (parts.css): 6px in, radius 12 (`--pop-r`), no border but an
        // `--edge` hairline, the pop shadow, on `--panel`.
        .p(cpx(6.))
        .rounded(crate::tokens::r3())
        .border_1()
        .border_color(theme.foreground.opacity(0.1))
        .bg(theme.popover)
        .shadow(pop_shadow(cx))
        .flex()
        .flex_col()
        .text_size(rems(0.8125))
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
        .py(cpx(8.))
        .px(cpx(10.))
        .flex()
        .items_center()
        .gap(cpx(10.))
        .rounded(crate::tokens::r3())
        .when(disabled, |d| d.opacity(0.5))
        .when(!disabled, |d| {
            d.cursor_pointer().child(crate::motion::glow(
                None,
                theme.secondary,
                crate::tokens::r3(),
            ))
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
                        .text_size(cpx(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .when(danger, |d| d.text_color(theme.danger))
                        .child(name),
                )
                .when(!hint.is_empty(), |d| {
                    d.child(div().text_size(cpx(12.)).text_color(fa).child(hint))
                }),
        )
        .child(
            div()
                .flex_none()
                .w(cpx(14.))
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

    /// About how tall the model list wants to be: its rows (the open tab's, or the rail's
    /// when that is longer) and "Send to several models…".
    fn model_want(&self) -> f32 {
        let models = self.models();
        let several = if self.meta.get(1).is_some() { 56. } else { 0. };
        let rows = match model_tabs(&models) {
            Some(tabs) => {
                let tab = self.open_model_tab(&tabs);
                let shown = tabs
                    .iter()
                    .find(|t| t.id == tab)
                    .map_or(0, |t| t.models.len());
                // A tab is 30px; the rail lists every tab.
                shown.max((tabs.len() * 30).div_ceil(49))
            }
            None => models.len().max(1),
        };
        list_want(rows, several)
    }

    /// The model picker's tab: the one picked, else the chosen model's (`tabOf`).
    fn open_model_tab(&self, tabs: &[ModelTab]) -> String {
        let want = self.setup.model.clone().unwrap_or_else(|| "default".into());
        self.model_tab
            .clone()
            .filter(|t| tabs.iter().any(|x| &x.id == t))
            .unwrap_or_else(|| tab_of(tabs, &want))
    }

    /// The model list (`ModelPicker`): one list, or a long one as Latest + a tab per family
    /// (`ModelTabs`, #160); "Send to several models…" under it in a git folder.
    fn model_list(&self, max_h: f32, cx: &mut Context<Self>) -> AnyElement {
        let models = self.models();
        let want = self.setup.model.clone().unwrap_or_else(|| "default".into());
        let tabs = model_tabs(&models);
        let frame = pop_frame("model-pop", if tabs.is_some() { 440. } else { 320. }, cx)
            .max_h(px(max_h))
            .role(Role::Dialog)
            .aria_label(t!("Model"));
        if models.is_empty() {
            return frame
                .child(foot(
                    t!("The model list appears once the chat has started.").into(),
                    cx,
                ))
                .into_any_element();
        }
        let option_of = |m: &ChatModel, cx: &mut Context<Self>| {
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
            .on_click(cx.listener(move |this, _, _, cx| {
                this.model_tab = None;
                this.choose_model(value.clone(), cx)
            }))
            .into_any_element()
        };
        let body = match &tabs {
            None => div()
                .id("model-list")
                .flex()
                .flex_col()
                .role(Role::ListBox)
                .aria_label(t!("Models"))
                .children(models.iter().map(|m| option_of(m, cx)).collect::<Vec<_>>())
                .into_any_element(),
            Some(tabs) => {
                let open = self.open_model_tab(tabs);
                let list: Vec<AnyElement> = tabs
                    .iter()
                    .find(|t| t.id == open)
                    .map(|t| t.models.iter().map(|m| option_of(m, cx)).collect())
                    .unwrap_or_default();
                let rail: Vec<AnyElement> = tabs
                    .iter()
                    .map(|t| self.model_tab_button(t, t.id == open, cx))
                    .collect();
                // `.account-body`: the rail (128px, 6px 6px 6px 0, a `--line` edge on its
                // right) and the list (4px 0 4px 4px).
                div()
                    .flex()
                    .min_h_0()
                    .child(
                        div()
                            .id("model-rail")
                            .role(Role::TabList)
                            .aria_label(t!("Model families"))
                            .flex_none()
                            .w(cpx(128.))
                            .flex()
                            .flex_col()
                            .gap(cpx(2.))
                            .pt(cpx(6.))
                            .pb(cpx(6.))
                            .pr(cpx(6.))
                            .border_r_1()
                            .border_color(crate::page::pal(cx).line)
                            .children(rail),
                    )
                    .child(
                        div()
                            .id("model-list")
                            .role(Role::ListBox)
                            .aria_label(t!("Models"))
                            .flex_1()
                            .min_w_0()
                            .pt(cpx(4.))
                            .pb(cpx(4.))
                            .pl(cpx(4.))
                            .flex()
                            .flex_col()
                            .children(list),
                    )
                    .into_any_element()
            }
        };
        frame
            .child(body)
            .children(self.several_models(cx))
            .into_any_element()
    }

    /// A family's tab on the model list's rail (`.account-tab`): 6px 8px, radius 8, 12.5px
    /// `--fa` with its count in 10.5px mono; hover `--hover` / `--mu`; the open one on `--selr`
    /// in `--tx` with a 2px `--acc` bar at its left.
    fn model_tab_button(&self, t: &ModelTab, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::page::pal(cx);
        let theme = cx.theme();
        let id = t.id.clone();
        let el = div()
            .id(SharedString::from(format!("model-tab-{}", t.id)))
            .role(Role::Tab)
            .aria_label(format!(
                "{}, {}",
                t.label,
                tn!(t.models.len(), "{n} model", "{n} models")
            ))
            .aria_selected(on)
            .relative()
            .flex_none()
            .px(cpx(8.))
            .py(cpx(6.))
            .flex()
            .items_center()
            .gap(cpx(6.))
            .rounded(crate::tokens::r2())
            .cursor_pointer()
            .text_size(cpx(13.))
            .text_color(if on { p.tx } else { p.fa });
        let el = if on {
            el.bg(theme.selection).child(
                div()
                    .absolute()
                    .left_0()
                    .top(cpx(8.))
                    .bottom(cpx(8.))
                    .w(cpx(2.))
                    .rounded(cpx(2.))
                    .bg(theme.caret),
            )
        } else {
            el.hover(|d| d.bg(p.fill).text_color(p.mu))
        };
        el.child(div().flex_1().min_w_0().truncate().child(t.label.clone()))
            .child(
                div()
                    .flex_none()
                    .text_size(cpx(12.))
                    .text_color(p.fa)
                    .font_family(crate::terminal::mono(cx))
                    .child(t.models.len().to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.model_tab = Some(id.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    /// "Send to several models…" (`.mp-several`): the Race dialog with the box's text, in a git
    /// folder (as Race this prompt). A hairline over it, 7px apart; the Race icon in `--fa`.
    fn several_models(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.meta.get(1)?;
        let p = crate::page::pal(cx);
        let fa = crate::theme::faint(cx);
        Some(
            div()
                .mt(cpx(7.))
                .pt(cpx(3.))
                .border_t_1()
                .border_color(p.hair)
                .child(
                    div()
                        .id("model-several")
                        .a11y_button(t!("Send to several models…"))
                        .py(cpx(8.))
                        .px(cpx(10.))
                        .flex()
                        .items_center()
                        .gap(cpx(10.))
                        .rounded(crate::tokens::r3())
                        .cursor_pointer()
                        .child(crate::motion::glow(None, p.fill, crate::tokens::r3()))
                        .child(super::ic::ic("Race", 14., fa))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(cpx(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(t!("Send to several models…")),
                                )
                                .child(div().text_size(cpx(12.)).text_color(fa).child(t!(
                                    "The same message to 2–4 agents, each on its own branch"
                                ))),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let text = this.composer.read(cx).value().trim().to_string();
                            this.close_popovers(cx);
                            cx.emit(super::ChatViewEvent::Race(text));
                        })),
                )
                .into_any_element(),
        )
    }

    /// The effort list (`EffortPicker`): it restarts the process, so not while a turn runs.
    fn effort_list(&self, max_h: f32, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.thread.busy;
        let levels = self.efforts();
        pop_frame("effort-pop", 280., cx)
            .max_h(px(max_h))
            .role(Role::Dialog)
            .aria_label(t!("Effort"))
            .children(
                std::iter::once(None)
                    .chain(levels.into_iter().map(Some))
                    .map(|e| {
                        let (name, hint) = match &e {
                            None => (t!("Auto").to_string(), t!("The model's own default")),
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
                    t!("Can change after this turn.").into()
                } else {
                    t!("Changing it restarts the chat; it carries on.").into()
                },
                cx,
            ))
            .into_any_element()
    }

    /// The mode list (`ModeList`): Full access takes a second click.
    fn mode_list(&self, max_h: f32, cx: &mut Context<Self>) -> AnyElement {
        let current = self.current_mode();
        let asks = self.thread.controls.as_ref().is_none_or(|c| c.approvals);
        let modes = self.modes();
        let cycle = modes
            .iter()
            .filter(|m| !matches!(m, ChatMode::DontAsk | ChatMode::BypassPermissions))
            .count();
        pop_frame("mode-pop", 320., cx)
            .max_h(px(max_h))
            .role(Role::Dialog)
            .aria_label(t!("Mode"))
            .children(modes.into_iter().map(|m| {
                let bypass = m == ChatMode::BypassPermissions;
                let confirming = bypass && self.x.bypass_confirm && current != m;
                // A CLI that can't ask in a chat refuses what would ask instead.
                let hint = match m {
                    ChatMode::Default if !asks => {
                        t!("Refuses edits and commands that need approval (it can't ask here)")
                    }
                    ChatMode::AcceptEdits if !asks => {
                        t!("Edits files on its own; refuses commands that need approval")
                    }
                    _ => m.hint(),
                };
                option(
                    format!("mode-{}", m.as_str()),
                    if confirming {
                        t!("Click again for full access").into()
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
                t!(
                    "Shift+Tab switches between the first {n}.",
                    n = match cycle {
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
        let faint = crate::theme::faint(cx);
        // A narrow box (a split pane, the Changes panel open): the chips go short, as
        // `.mp-short` under `@container ccrow (max-width: 640px)`; tooltips keep the words.
        let narrow = self.box_w.get() > 0. && self.box_w.get() <= 640.;
        // Settings → Effort in the message box: Bars shows the bars alone, at any width.
        let bars = super::prefs::get().effort_bars;
        let mut chip = |id: &'static str,
                        label: String,
                        short: Option<AnyElement>,
                        aria: String,
                        which: Picker,
                        danger: bool| {
            let open = self.picker == Some(which);
            let list = open.then(|| {
                let want = match which {
                    Picker::Model => self.model_want(),
                    Picker::Effort => list_want(self.efforts().len() + 1, 24.),
                    Picker::Mode => list_want(self.modes().len(), 24.),
                };
                let at = self.chip_place(want, 420.);
                let list = match which {
                    Picker::Model => self.model_list(at.0.max_h, cx),
                    Picker::Effort => self.effort_list(at.0.max_h, cx),
                    Picker::Mode => self.mode_list(at.0.max_h, cx),
                };
                (list, at)
            });
            let tip: SharedString = aria.clone().into();
            div()
                .id(id)
                .relative()
                .role(Role::Button)
                .aria_label(aria)
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .aria_expanded(open)
                .flex_none()
                .px(cpx(7.))
                .h(cpx(CHIP_H))
                .flex()
                .items_center()
                .gap(cpx(5.))
                .rounded(crate::tokens::radius(crate::tokens::R2))
                .text_size(cpx(13.))
                .cursor_pointer()
                .hover(|s| {
                    s.text_color(if danger {
                        theme.danger
                    } else {
                        theme.foreground
                    })
                })
                .text_color(if danger {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(chip_fill(open, cx))
                .map(|d| match short {
                    Some(s) if narrow || (bars && which == Picker::Effort) => d.child(s),
                    _ => d
                        .child(label)
                        .child(super::ic::ic("ChevronDown", 11., faint)),
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let was = this.picker == Some(which);
                    this.close_popovers(cx);
                    if !was {
                        this.picker = Some(which);
                    }
                    cx.notify();
                }))
                .when(open, |d| {
                    d.child(self.geo.measure(super::place::Part::Chip))
                })
                .children(list.map(|(l, at)| pop_at(l, false, at)))
        };
        let model = self.model_label();
        let model_chip = chip(
            "pick-model",
            model.clone(),
            Some(short_model_label(&model).into_any_element()),
            t!("Model: {model}. Change", model = model),
            Picker::Model,
            false,
        );
        let effort_chip = (!self.efforts().is_empty()).then(|| {
            let label = self
                .setup
                .effort
                .as_deref()
                .and_then(effort_label)
                .unwrap_or(t!("Auto effort"))
                .to_string();
            let lit = EFFORTS
                .iter()
                .position(|e| Some(*e) == self.setup.effort.as_deref())
                .map_or(0, |i| i + 1);
            chip(
                "pick-effort",
                label.clone(),
                Some(effort_bars(lit, theme.muted_foreground)),
                t!("Effort: {label}. Change", label = label),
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
            t!("Mode: {label}. Change (Shift+Tab)", label = mode.label()),
            Picker::Mode,
            mode == ChatMode::BypassPermissions,
        );
        div()
            .flex_shrink(1.)
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(cpx(2.))
            .children(account)
            .child(model_chip)
            .children(effort_chip)
            .child(mode_chip)
            .into_any_element()
    }
}

/// The message box's chips.
pub(super) const CHIP_H: f32 = 26.;

/// A chip's fill: there while its list is open, fading in under the pointer.
pub(super) fn chip_fill(open: bool, cx: &App) -> crate::motion::Glow {
    let tx = cx.theme().foreground;
    crate::motion::glow(
        open.then(|| tx.opacity(crate::tokens::FILL2)),
        tx.opacity(crate::tokens::FILL),
        crate::tokens::radius(crate::tokens::R2),
    )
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
        .h(cpx(12.))
        .children((0..5).map(|i| {
            div()
                .w(cpx(2.))
                .h(cpx(2. + i as f32 * 2.))
                .rounded(px(0.5))
                // The unlit bars still read at 3:1: with Auto (none lit) they are the button.
                .bg(color.opacity(if i < lit { 1. } else { 0.65 }))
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

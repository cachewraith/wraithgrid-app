//! A plugin's side panel (#290), in the tool panel's place: what the plugin sent (`Node`), drawn
//! with the app's own parts. A plugin has no say in colours, sizes or places. What the user does
//! goes back to it by the id it gave the part.

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use wraithgrid_i18n::t;
use wraithgrid_plugins::{Action, Installed, Node, State};

use crate::a11y::A11y as _;
use crate::page::{btn, field, icon_btn, pal, z, Btn, Pal};
use crate::shell::plugins::{hub, Hub};
use crate::switch::Switch;
use crate::tokens::{r2, TEXT_META, TEXT_UI};

/// A text box of the panel: what the plugin last put in it, and the box.
struct Typed {
    given: String,
    input: Entity<InputState>,
    _sub: Subscription,
}

pub struct PluginPanel {
    pub id: String,
    hub: Entity<Hub>,
    inputs: HashMap<String, Typed>,
    /// The box Enter was last pressed in.
    entered: Option<FocusHandle>,
    /// The select whose list is open.
    open: Option<String>,
    _sub: Subscription,
}

impl PluginPanel {
    /// None where no plugins run.
    pub fn new(id: &str, cx: &mut App) -> Option<Entity<PluginPanel>> {
        let hub = hub(cx)?;
        hub.read(cx).plugins.panel_opened(id);
        Some(cx.new(|cx| PluginPanel {
            id: id.to_string(),
            _sub: cx.observe(&hub, |_, _, cx| cx.notify()),
            hub,
            inputs: HashMap::new(),
            entered: None,
            open: None,
        }))
    }

    pub fn installed(&self, cx: &App) -> Option<Installed> {
        self.hub.read(cx).get(&self.id)
    }

    fn act(&self, part: &str, value: Value, cx: &App) {
        self.hub.read(cx).plugins.action(&self.id, part, value);
    }

    fn input(
        &mut self,
        id: &str,
        value: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(t) = self.inputs.get_mut(id) {
            // Only a value the plugin changed goes over what is being typed.
            if t.given != value {
                t.given = value.to_string();
                let v = t.given.clone();
                t.input.update(cx, |i, cx| i.set_value(v, window, cx));
            }
            return t.input.clone();
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder.to_string())
                .default_value(value.to_string())
        });
        // A plugin empties a box by giving it another id: typing goes on in the new one.
        let entered = self.entered.take();
        if entered.is_some_and(|h| h.is_focused(window)) {
            input.update(cx, |i, cx| i.focus(window, cx));
        }
        let part = id.to_string();
        let sub = cx.subscribe(&input, move |this, input, e: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.entered = Some(input.focus_handle(cx));
                let typed = input.read(cx).value().to_string();
                this.act(&part, typed.into(), cx);
            }
        });
        let typed = Typed {
            given: value.to_string(),
            input: input.clone(),
            _sub: sub,
        };
        self.inputs.insert(id.to_string(), typed);
        input
    }

    fn node(
        &mut self,
        i: usize,
        node: &Node,
        p: Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = |what: &str| SharedString::from(format!("plug-{what}-{i}"));
        match node {
            Node::Section { title } => div()
                .when(i > 0, |d| d.mt(z(14.)))
                .pb(z(4.))
                .text_size(z(TEXT_META))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.fa)
                .child(title.clone())
                .into_any_element(),
            Node::Divider => div().my(z(8.)).h(px(1.)).bg(p.hair).into_any_element(),
            Node::Text { text } => div()
                .py(z(4.))
                .text_size(z(TEXT_UI))
                .line_height(relative(1.5))
                .text_color(p.mu)
                .child(text.clone())
                .into_any_element(),
            Node::Button { id, label } => {
                let part = id.clone();
                div()
                    .py(z(4.))
                    .flex()
                    .child(
                        btn(key("btn"), label.clone(), None, Btn::Plain, false, true, cx).on_click(
                            cx.listener(move |this, _, _, cx| this.act(&part, Value::Null, cx)),
                        ),
                    )
                    .into_any_element()
            }
            Node::Input {
                id,
                label,
                value,
                placeholder,
            } => {
                let input = self.input(id, value, placeholder, window, cx);
                part(label, field(&input, false, false, cx), p).into_any_element()
            }
            Node::Toggle { id, label, on } => {
                let part = id.clone();
                div()
                    .min_h(z(32.))
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .text_size(z(TEXT_UI))
                    .child(div().flex_1().min_w(px(0.)).child(label.clone()))
                    .child(
                        Switch::new(key("sw"))
                            .checked(*on)
                            .color(p.ok)
                            .accessibility_label(label.clone())
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                this.act(&part, (*on).into(), cx)
                            })),
                    )
                    .into_any_element()
            }
            Node::Select {
                id,
                label,
                value,
                options,
            } => {
                let words = options.iter().map(|o| o.1.clone()).collect();
                let now = options.iter().position(|o| &o.0 == value);
                let (at, part_id) = (id.clone(), id.clone());
                let values: Vec<String> = options.iter().map(|o| o.0.clone()).collect();
                let list = crate::select::select(
                    key("sel"),
                    label.clone(),
                    words,
                    now,
                    self.open.as_ref() == Some(id),
                    move |this: &mut Self, open, _| this.open = open.then(|| at.clone()),
                    move |this, i, cx| {
                        if let Some(v) = values.get(i) {
                            this.act(&part_id, v.clone().into(), cx)
                        }
                    },
                    window,
                    cx,
                );
                part(label, list, p).into_any_element()
            }
            Node::Progress { label, value } => {
                let done = value.clamp(0., 1.);
                part(
                    label,
                    div()
                        .id(key("bar"))
                        .role(Role::ProgressIndicator)
                        .aria_label(label.clone())
                        .h(z(4.))
                        .w_full()
                        .rounded_full()
                        .bg(p.fill2)
                        .child(div().h_full().w(relative(done)).rounded_full().bg(p.tx)),
                    p,
                )
                .into_any_element()
            }
            Node::Row {
                id,
                label,
                detail,
                icon,
                state,
                actions,
            } => self.row(i, (id, label, detail, icon), *state, actions, p, cx),
        }
    }

    fn row(
        &self,
        i: usize,
        (id, label, detail, icon): (&str, &str, &str, &str),
        state: State,
        actions: &[Action],
        p: Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!("plug-row-{i}"));
        let lead: Option<AnyElement> = match state {
            State::Busy => Some(crate::page::spinner(
                SharedString::from(format!("plug-busy-{i}")),
                12.,
                p.ok,
            )),
            State::None => {
                crate::icons::named(icon, z(14.), p.mu).map(IntoElement::into_any_element)
            }
            State::Ok => crate::icons::named("Check", z(14.), p.ok).map(|i| i.into_any_element()),
            State::Warn => {
                crate::icons::named("Warn", z(14.), p.warn).map(|i| i.into_any_element())
            }
            State::Error => {
                crate::icons::named("Error", z(14.), p.err).map(|i| i.into_any_element())
            }
        };
        let said = match state {
            State::Warn => t!("{text}, warning", text = label),
            State::Error => t!("{text}, error", text = label),
            State::Busy => t!("{text}, working", text = label),
            State::Ok => t!("{text}, done", text = label),
            State::None => label.to_string(),
        };
        let buttons = actions.iter().enumerate().map(|(n, a)| {
            let part = a.id.clone();
            let key = SharedString::from(format!("plug-act-{i}-{n}"));
            let known = crate::icons::named(&a.icon, z(14.), p.mu).is_some();
            let click = cx.listener(move |this, _: &ClickEvent, _, cx: &mut Context<Self>| {
                cx.stop_propagation();
                this.act(&part, Value::Null, cx)
            });
            if known {
                let tip = SharedString::from(a.label.clone());
                icon_btn(key, a.label.clone(), &a.icon, cx)
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .on_click(click)
                    .into_any_element()
            } else {
                btn(key, a.label.clone(), None, Btn::Ghost, true, true, cx)
                    .on_click(click)
                    .into_any_element()
            }
        });
        let part = id.to_string();
        div()
            .id(group.clone())
            .aria_label(said.clone())
            .relative()
            .min_h(z(32.))
            .px(z(8.))
            .mx(z(-8.))
            .py(z(5.))
            .flex()
            .items_center()
            .gap(z(8.))
            .rounded(r2())
            .text_size(z(TEXT_UI))
            .children(lead)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .line_height(relative(1.4))
                            .text_color(p.tx)
                            .child(label.to_string()),
                    )
                    .when(!detail.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(z(TEXT_META))
                                .line_height(relative(1.4))
                                .text_color(p.fa)
                                .child(detail.to_string()),
                        )
                    }),
            )
            .child(div().flex_none().flex().children(buttons))
            // A row with a name of its own can be clicked.
            .when(!id.is_empty(), |d| {
                d.a11y_button(said)
                    .cursor_pointer()
                    .child(crate::motion::glow(None, p.fill, r2()))
                    .on_click(cx.listener(move |this, _, _, cx| this.act(&part, Value::Null, cx)))
            })
            .into_any_element()
    }
}

/// A part under its label.
fn part(label: &str, what: impl IntoElement, p: Pal) -> Div {
    div()
        .py(z(4.))
        .flex()
        .flex_col()
        .gap(z(5.))
        .when(!label.is_empty(), |d| {
            d.child(
                div()
                    .text_size(z(TEXT_META))
                    .text_color(p.mu)
                    .child(label.to_string()),
            )
        })
        .child(what)
}

impl Render for PluginPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        let running = self.installed(cx).is_some_and(|i| i.running);
        let nodes = self.hub.read(cx).panel(&self.id).cloned();
        self.inputs.retain(|id, _| {
            let all = nodes.iter().flatten();
            all.into_iter()
                .any(|n| matches!(n, Node::Input { id: i, .. } if i == id))
        });
        let body: Vec<AnyElement> = match (running, nodes) {
            (false, _) => vec![crate::page::empty(
                t!("This plugin isn’t running"),
                t!("Settings, Plugins says why, and turns it on."),
                cx,
            )
            .into_any_element()],
            (true, None) => vec![],
            (true, Some(nodes)) => (nodes.iter().enumerate())
                .map(|(i, n)| self.node(i, n, p, window, cx))
                .collect(),
        };
        div()
            .id("plugin-panel")
            .role(Role::Complementary)
            .size_full()
            .overflow_y_scroll()
            .px(z(16.))
            .pt(z(6.))
            .pb(z(20.))
            .flex()
            .flex_col()
            .text_color(p.tx)
            .children(body)
    }
}

//! Settings → Integrations (#276): Linear, Jira Cloud and a self-hosted Jira, each connected
//! with a token the user makes there, tested, and disconnected. The token is tried before it is
//! kept, goes to the system keyring (`wraithgrid-secrets`; the row says when it is a file
//! instead), and is never shown again.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_i18n::{mark, t, tr};

use wraithgrid_core::task_link::TaskSource;
use wraithgrid_tasks::{Connection, Integrations};

use crate::changes::tasks::Connected;
use crate::page::{btn, field, labeled, pal, z, Btn};

/// What a tracker's form asks for and where its token is made.
struct Kind {
    source: TaskSource,
    /// The address field's label and example; '' when there is one fixed address.
    address: (&'static str, &'static str),
    email: bool,
    token: &'static str,
    how: &'static str,
    page: &'static str,
}

const KINDS: [Kind; 3] = [
    Kind {
        source: TaskSource::Linear,
        address: ("", ""),
        email: false,
        token: mark!("Personal API key"),
        how: mark!("Make a key in Linear \u{2192} Settings \u{2192} Security & access, with Read and Write access."),
        page: "https://linear.app/settings/account/security",
    },
    Kind {
        source: TaskSource::JiraCloud,
        address: (mark!("Site"), "your-site.atlassian.net"),
        email: true,
        token: mark!("API token"),
        how: mark!("Make an API token in your Atlassian account, without scopes. It works until the expiry date you give it."),
        page: "https://id.atlassian.com/manage-profile/security/api-tokens",
    },
    Kind {
        source: TaskSource::JiraServer,
        address: (mark!("Address"), "https://jira.example.com"),
        email: false,
        token: mark!("Personal access token"),
        how: mark!("Make a token in your Jira: your picture \u{2192} Profile \u{2192} Personal access tokens (Jira 8.14 and later)."),
        page: "",
    },
];

/// A line under a tracker: what a test or a failed step said.
struct Note {
    source: TaskSource,
    text: String,
    bad: bool,
}

pub struct IntegrationsRow {
    /// None: still reading.
    connections: Option<Vec<Connection>>,
    /// The form open now, one at a time.
    form: Option<TaskSource>,
    address: Entity<InputState>,
    email: Entity<InputState>,
    token: Entity<InputState>,
    /// The tracker being connected, tested or disconnected.
    busy: Option<TaskSource>,
    note: Option<Note>,
    /// Disconnect was clicked once.
    leaving: Option<TaskSource>,
    _subscriptions: Vec<Subscription>,
}

impl IntegrationsRow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder(t!("you@example.com")));
        let token = cx.new(|cx| InputState::new(window, cx).masked(true));
        let subs = [&address, &email, &token]
            .map(|input| {
                cx.subscribe_in(
                    input,
                    window,
                    |this, _, e: &InputEvent, window, cx| match e {
                        InputEvent::PressEnter { .. } => this.connect(window, cx),
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    },
                )
            })
            .into();
        let row = IntegrationsRow {
            connections: None,
            form: None,
            address,
            email,
            token,
            busy: None,
            note: None,
            leaving: None,
            _subscriptions: subs,
        };
        row.read(cx);
        row
    }

    fn read(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let all = cx
                .background_spawn(async { Integrations::open().connections() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.connections = Some(all);
                cx.notify();
            });
        })
        .detach();
    }

    fn open_form(&mut self, kind: &'static Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.clear(window, cx);
        self.form = Some(kind.source);
        self.note = None;
        self.address.update(cx, |i, cx| {
            i.set_placeholder(kind.address.1, window, cx);
        });
        let first = if kind.address.0.is_empty() {
            &self.token
        } else {
            &self.address
        };
        first.update(cx, |i, cx| i.focus(window, cx));
        cx.notify();
    }

    /// The token never stays in a field longer than needed.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.address, &self.email, &self.token] {
            input.update(cx, |i, cx| i.set_value("", window, cx));
        }
    }

    /// Runs `job` off the UI thread; `then` gets its answer in the window.
    fn work<T: Send + 'static>(
        &mut self,
        source: TaskSource,
        job: impl FnOnce(&Integrations) -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(source);
        self.note = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (got, all) = cx
                .background_spawn(async move {
                    let i = Integrations::open();
                    (job(&i), i.connections())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                if this.connections.as_ref() != Some(&all) {
                    this.connections = Some(all);
                    // The Tasks tab asks again.
                    cx.default_global::<Connected>().0 += 1;
                }
                then(this, got, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.form else { return };
        let text = |i: &Entity<InputState>, cx: &App| i.read(cx).value().to_string();
        let (address, email) = (text(&self.address, cx), text(&self.email, cx));
        let token = text(&self.token, cx);
        self.work(
            source,
            move |i| i.connect(source, &address, &email, &token),
            move |this, got, window, cx| match got {
                Ok(_) => {
                    this.form = None;
                    this.clear(window, cx);
                }
                Err(e) => this.say(source, e, true),
            },
            window,
            cx,
        );
    }

    fn test(&mut self, source: TaskSource, window: &mut Window, cx: &mut Context<Self>) {
        self.work(
            source,
            move |i| i.test(source),
            move |this, got, _, _| match got {
                Ok(who) => this.say(source, t!("It works, as {who}.", who = who), false),
                Err(e) => this.say(source, e, true),
            },
            window,
            cx,
        );
    }

    /// A second click does it: the token is deleted and would have to be made again.
    fn disconnect(&mut self, source: TaskSource, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving != Some(source) {
            self.leaving = Some(source);
            return cx.notify();
        }
        self.leaving = None;
        self.work(
            source,
            move |i| i.disconnect(source),
            move |this, got, _, _| {
                if let Err(e) = got {
                    this.say(source, e, true);
                }
            },
            window,
            cx,
        );
    }

    fn say(&mut self, source: TaskSource, text: String, bad: bool) {
        self.note = Some(Note { source, text, bad });
    }

    fn form_view(&mut self, kind: &'static Kind, cx: &mut Context<Self>) -> Div {
        let p = pal(cx);
        let busy = self.busy == Some(kind.source);
        let ready = !busy && !self.token.read(cx).value().trim().is_empty();
        let make = (!kind.page.is_empty()).then(|| {
            btn(
                "int-make",
                t!("Open {label}", label = kind.source.label()),
                None,
                Btn::Ghost,
                true,
                true,
                cx,
            )
            .on_click(|_, _, cx| cx.open_url(kind.page))
        });
        let connect = btn(
            "int-connect",
            if busy {
                t!("Connecting\u{2026}")
            } else {
                t!("Connect")
            },
            None,
            Btn::Primary,
            false,
            ready,
            cx,
        )
        .when(ready, |b| {
            b.on_click(cx.listener(|this, _, window, cx| this.connect(window, cx)))
        });
        let cancel = btn(
            "int-cancel",
            t!("Cancel"),
            None,
            Btn::Ghost,
            false,
            !busy,
            cx,
        )
        .when(!busy, |b| {
            b.on_click(cx.listener(|this, _, window, cx| {
                this.form = None;
                this.note = None;
                this.clear(window, cx);
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_col()
            .gap(z(12.))
            .max_w(z(460.))
            .child(
                div()
                    .text_size(z(13.))
                    .line_height(relative(1.5))
                    .text_color(p.mu)
                    .child(tr(kind.how)),
            )
            .when(!kind.address.0.is_empty(), |d| {
                d.child(labeled(
                    tr(kind.address.0),
                    None,
                    field(&self.address, false, false, cx),
                    cx,
                ))
            })
            .when(kind.email, |d| {
                d.child(labeled(
                    t!("Email"),
                    None,
                    field(&self.email, false, false, cx),
                    cx,
                ))
            })
            .child(labeled(
                tr(kind.token),
                None,
                field(&self.token, true, false, cx),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .child(connect)
                    .child(cancel)
                    .children(make),
            )
    }

    fn tracker(
        &mut self,
        i: usize,
        kind: &'static Kind,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = pal(cx);
        let source = kind.source;
        let id = |what: &str| SharedString::from(format!("int-{what}-{}", source.as_str()));
        let there = self
            .connections
            .as_ref()
            .and_then(|all| all.iter().find(|c| c.source == source))
            .cloned();
        let free = self.busy.is_none() && self.connections.is_some();
        let busy = self.busy == Some(source);
        let facts = there.as_ref().map(|c| {
            let at = c.base.trim_start_matches("https://").to_string();
            let who = [c.who.clone(), at]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" \u{b7} ");
            (who, c.place.words())
        });
        let buttons: Vec<AnyElement> =
            if there.is_some() {
                let leaving = self.leaving == Some(source);
                vec![
                    btn(
                        id("test"),
                        if busy {
                            t!("Asking\u{2026}")
                        } else {
                            t!("Test")
                        },
                        None,
                        Btn::Plain,
                        true,
                        free,
                        cx,
                    )
                    .when(free, |b| {
                        b.on_click(
                            cx.listener(move |this, _, window, cx| this.test(source, window, cx)),
                        )
                    })
                    .into_any_element(),
                    btn(
                        id("off"),
                        if leaving {
                            t!("Click to disconnect")
                        } else {
                            t!("Disconnect")
                        },
                        None,
                        if leaving { Btn::Danger } else { Btn::Ghost },
                        true,
                        free,
                        cx,
                    )
                    .when(leaving, |b| {
                        b.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.leaving = None;
                            cx.notify();
                        }))
                    })
                    .when(free, |b| {
                        b.on_click(cx.listener(move |this, _, window, cx| {
                            this.disconnect(source, window, cx)
                        }))
                    })
                    .into_any_element(),
                ]
            } else if self.form != Some(source) {
                vec![
                    btn(id("on"), t!("Connect"), None, Btn::Plain, true, free, cx)
                        .when(free, |b| {
                            b.on_click(cx.listener(move |this, _, window, cx| {
                                this.open_form(kind, window, cx)
                            }))
                        })
                        .into_any_element(),
                ]
            } else {
                vec![]
            };
        let form = (there.is_none() && self.form == Some(source)).then(|| self.form_view(kind, cx));
        let note = self.note.as_ref().filter(|n| n.source == source);
        div()
            .id(id("row"))
            .role(Role::Group)
            .aria_label(source.label())
            .flex()
            .flex_col()
            .gap(z(10.))
            .py(z(12.))
            .when(i > 0, |d| d.border_t_1().border_color(p.hair))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(z(2.))
                            .child(div().text_size(z(13.)).child(source.label()))
                            .child(div().text_size(z(13.)).text_color(p.fa).truncate().child(
                                match &facts {
                                    Some((who, _)) => who.clone(),
                                    None if self.connections.is_none() => String::new(),
                                    None => t!("Not connected").into(),
                                },
                            ))
                            .children(facts.map(|(_, place)| {
                                div()
                                    .text_size(z(13.))
                                    .line_height(relative(1.45))
                                    .text_color(p.fa)
                                    .child(place)
                            })),
                    )
                    .children(buttons),
            )
            .children(form)
            .children(note.map(|n| {
                div()
                    .id(id("note"))
                    .role(if n.bad { Role::Alert } else { Role::Status })
                    .aria_label(n.text.clone())
                    .text_size(z(13.))
                    .line_height(relative(1.45))
                    .text_color(if n.bad { p.err } else { p.ok })
                    .child(n.text.clone())
            }))
    }
}

impl Render for IntegrationsRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<AnyElement> = KINDS
            .iter()
            .enumerate()
            .map(|(i, kind)| self.tracker(i, kind, cx).into_any_element())
            .collect();
        div().flex().flex_col().children(rows)
    }
}

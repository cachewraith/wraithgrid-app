//! Settings → Bots (#288): the user's own Telegram bot and Slack app, each connected with its
//! token, tried, set up (project, account, model, mode, who may use it) and disconnected. The
//! token goes to the system keyring as the issue trackers' do; who may use it stays with the
//! bot (`wraithgrid-bots`), never in exported settings.

use std::sync::Arc;
use std::time::Duration;
use wraithgrid_i18n::{mark, t, tr};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_bots::{
    Approvals, Attempt, AttemptKind, Bots, Group, Person, Platform, Setup, Tokens, View,
};
use wraithgrid_core::config::Config;
use wraithgrid_core::types::ChatMode;
use wraithgrid_secrets::Secret;

use crate::page::{btn, danger_text, field, labeled, pal, z, Btn};
use crate::select::select;
use crate::settings::{mode_hint, mode_label};
use crate::shell::bots::Connected;

/// How often a bot is looked at while Settings is open: its state, and who wrote to it.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// What a service's form asks for and how its bot is made.
struct Kind {
    platform: Platform,
    how: &'static str,
    /// The page where it is made.
    page: (&'static str, fn() -> String),
    token: &'static str,
    /// Slack's second token.
    app: Option<&'static str>,
    /// The allow list's field, and how to find what goes in it.
    who: (&'static str, &'static str),
}

const KINDS: [Kind; 2] = [
    Kind {
        platform: Platform::Telegram,
        how: mark!("In Telegram, send /newbot to @BotFather, answer its two questions and paste the token it gives you. Use a bot made for this: another program that reads the same bot takes its messages away."),
        page: (mark!("Open BotFather"), || "https://t.me/BotFather".into()),
        token: mark!("Bot token"),
        app: None,
        who: (mark!("Telegram user ID"), mark!("Write to the bot from your own account: the attempt shows up here, to allow with one click. Or type the number of the account.")),
    },
    Kind {
        platform: Platform::Slack,
        how: mark!("Make an app of your own in your workspace: the button opens Slack with everything filled in. Install it there, then copy two tokens: the bot token under OAuth & Permissions, and an app-level token you make under Basic Information with the scope connections:write."),
        page: (mark!("Make the Slack app"), wraithgrid_bots::new_app_url),
        token: mark!("Bot token (xoxb-)"),
        app: Some(mark!("App-level token (xapp-)")),
        who: (mark!("Slack member ID"), mark!("Write to the app from your own account: the attempt shows up here, to allow with one click. Or paste the member ID from your Slack profile. Only private messages to the app are heard.")),
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Project,
    Account,
    Model,
    Mode,
    Approvals,
}

/// A line under a bot: what a test or a failed step said.
struct Note {
    platform: Platform,
    text: String,
    bad: bool,
}

pub struct BotsRow {
    /// None: still reading.
    views: Option<Vec<Option<View>>>,
    projects: Vec<(String, String)>,
    accounts: Vec<(String, String)>,
    form: Option<Platform>,
    token: Entity<InputState>,
    app_token: Entity<InputState>,
    who: Vec<Entity<InputState>>,
    busy: Option<Platform>,
    note: Option<Note>,
    /// Disconnect was clicked once.
    leaving: Option<Platform>,
    open: Option<(Platform, Pick)>,
    _subscriptions: Vec<Subscription>,
}

fn bots(cx: &App) -> Option<Arc<Bots>> {
    cx.try_global::<Connected>().map(|b| b.0.clone())
}

const APPROVALS: [(Approvals, &str, &str); 3] = [
    (
        Approvals::Off,
        mark!("Off"),
        mark!("You are told there that the agent waits, and answer in Wraithgrid."),
    ),
    (
        Approvals::Files,
        mark!("File reads and edits"),
        mark!("Allow and Deny work there for files. Commands wait for you in Wraithgrid."),
    ),
    (
        Approvals::All,
        mark!("Everything"),
        mark!("Allow and Deny work there, also for commands. Whoever holds your phone can answer."),
    ),
];

impl BotsRow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let token = cx.new(|cx| InputState::new(window, cx).masked(true));
        let app_token = cx.new(|cx| InputState::new(window, cx).masked(true));
        let who: Vec<_> = KINDS
            .iter()
            .map(|_| cx.new(|cx| InputState::new(window, cx)))
            .collect();
        let mut subs: Vec<Subscription> = [&token, &app_token]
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
        for (i, input) in who.iter().enumerate() {
            subs.push(cx.subscribe_in(
                input,
                window,
                move |this, _, e: &InputEvent, window, cx| match e {
                    InputEvent::PressEnter { .. } => this.add_person(i, window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ));
        }
        cx.spawn(async move |this, cx| loop {
            let Ok(all) = this.update(cx, |_, cx| bots(cx)) else {
                return;
            };
            let views = cx
                .background_spawn(async move {
                    let view = |k: &Kind| all.as_ref().and_then(|b| b.view(k.platform));
                    KINDS.iter().map(view).collect::<Vec<_>>()
                })
                .await;
            let there = this.update(cx, |this, cx| {
                if this.views.as_ref() != Some(&views) {
                    this.views = Some(views);
                    cx.notify();
                }
            });
            if there.is_err() {
                return;
            }
            cx.background_executor().timer(LOOK_EVERY).await;
        })
        .detach();
        BotsRow {
            views: None,
            projects: vec![],
            accounts: vec![],
            form: None,
            token,
            app_token,
            who,
            busy: None,
            note: None,
            leaving: None,
            open: None,
            _subscriptions: subs,
        }
    }

    /// The projects and accounts to choose from.
    pub fn sync(&mut self, c: &Config) {
        let named = |(id, name): (&String, &String)| (id.clone(), name.clone());
        self.projects = (c.workspaces.iter())
            .filter(|w| w.machine_id.is_none() && w.project_folder().is_some())
            .map(|w| named((&w.id, &w.name)))
            .collect();
        self.accounts = (c.accounts.iter())
            .filter(|a| a.signed_in && c.opens_chat(a.cli))
            .map(|a| named((&a.id, &a.name)))
            .collect();
    }

    fn say(&mut self, platform: Platform, text: String, bad: bool) {
        self.note = Some(Note {
            platform,
            text,
            bad,
        });
    }

    /// Runs `job` off the UI thread; `then` gets its answer in the window.
    fn work<T: Send + 'static>(
        &mut self,
        platform: Platform,
        job: impl FnOnce(&Bots) -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(all) = bots(cx).filter(|_| self.busy.is_none()) else {
            return;
        };
        self.busy = Some(platform);
        self.note = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (got, views) = cx
                .background_spawn(async move {
                    let got = job(&all);
                    let views: Vec<_> = KINDS.iter().map(|k| all.view(k.platform)).collect();
                    (got, views)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                this.views = Some(views);
                then(this, got, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A token never stays in a field longer than needed.
        for input in [&self.token, &self.app_token] {
            input.update(cx, |i, cx| i.set_value("", window, cx));
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(platform) = self.form else { return };
        let second = KINDS
            .iter()
            .any(|k| k.platform == platform && k.app.is_some());
        let app = second.then(|| Secret::parse(&self.app_token.read(cx).value()));
        let tokens = Secret::parse(&self.token.read(cx).value())
            .and_then(|bot| app.transpose().map(|app| Tokens { bot, app }));
        let tokens = match tokens {
            Ok(t) => t,
            Err(e) => {
                self.say(platform, e, true);
                return cx.notify();
            }
        };
        // With one project there is nothing to choose.
        let project = match &self.projects[..] {
            [one] => one.0.clone(),
            _ => String::new(),
        };
        let setup = Setup {
            project,
            ..Setup::default()
        };
        self.work(
            platform,
            move |b| b.connect(platform, tokens, setup),
            move |this, got, window, cx| match got {
                Ok(()) => {
                    this.form = None;
                    this.clear(window, cx);
                }
                Err(e) => this.say(platform, e, true),
            },
            window,
            cx,
        );
    }

    fn test(&mut self, platform: Platform, window: &mut Window, cx: &mut Context<Self>) {
        self.work(
            platform,
            move |b| b.test(platform),
            move |this, got, _, _| match got {
                Ok(who) => this.say(platform, t!("It works, as {who}.", who = who), false),
                Err(e) => this.say(platform, e, true),
            },
            window,
            cx,
        );
    }

    /// A second click does it: the token and the list of people go.
    fn disconnect(&mut self, platform: Platform, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving != Some(platform) {
            self.leaving = Some(platform);
            return cx.notify();
        }
        self.leaving = None;
        self.work(
            platform,
            move |b| b.disconnect(platform),
            move |this, got, _, _| {
                if let Err(e) = got {
                    this.say(platform, e, true);
                }
            },
            window,
            cx,
        );
    }

    fn set(
        &mut self,
        platform: Platform,
        f: impl FnOnce(&mut Setup) + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.work(
            platform,
            move |b| b.set_up(platform, f),
            move |this, got, _, _| {
                if let Err(e) = got {
                    this.say(platform, e, true);
                }
            },
            window,
            cx,
        );
    }

    fn add_person(&mut self, kind: usize, window: &mut Window, cx: &mut Context<Self>) {
        let platform = KINDS[kind].platform;
        let typed = self.who[kind].read(cx).value().to_string();
        match platform.user_id(&typed) {
            Err(e) => {
                self.say(platform, e, true);
                cx.notify();
            }
            Ok(id) => {
                self.who[kind].update(cx, |i, cx| i.set_value("", window, cx));
                self.allow(platform, AttemptKind::Person, id, String::new(), window, cx);
            }
        }
    }

    fn allow(
        &mut self,
        platform: Platform,
        kind: AttemptKind,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let since = wraithgrid_bots::now_ms();
        let add = move |s: &mut Setup| match kind {
            AttemptKind::Person if s.person(&id).is_none() => {
                s.people.push(Person { id, name, since })
            }
            AttemptKind::Group if s.group(&id).is_none() => {
                s.groups.push(Group { id, name, since })
            }
            _ => {}
        };
        self.set(platform, add, window, cx);
    }

    fn form_view(&mut self, kind: &'static Kind, cx: &mut Context<Self>) -> Div {
        let p = pal(cx);
        let busy = self.busy == Some(kind.platform);
        let filled = |i: &Entity<InputState>| !i.read(cx).value().trim().is_empty();
        let ready = !busy && filled(&self.token) && (kind.app.is_none() || filled(&self.app_token));
        let label = if busy {
            t!("Connecting\u{2026}")
        } else {
            t!("Connect")
        };
        let connect = btn("bot-connect", label, None, Btn::Primary, false, ready, cx)
            .when(ready, |b| {
                b.on_click(cx.listener(|this, _, window, cx| this.connect(window, cx)))
            });
        let cancel = btn(
            "bot-cancel",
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
        let make = btn(
            "bot-make",
            tr(kind.page.0),
            None,
            Btn::Ghost,
            true,
            true,
            cx,
        )
        .on_click(|_, _, cx| cx.open_url(&(kind.page.1)()));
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
            .child(labeled(
                tr(kind.token),
                None,
                field(&self.token, true, false, cx),
                cx,
            ))
            .children(
                kind.app
                    .map(|name| labeled(name, None, field(&self.app_token, true, false, cx), cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .child(connect)
                    .child(cancel)
                    .child(make),
            )
    }

    /// One choice of a connected bot: its name and what it means, and a select.
    #[allow(clippy::too_many_arguments)]
    fn choice(
        &mut self,
        platform: Platform,
        pick: Pick,
        name: &'static str,
        about: (String, bool),
        labels: Vec<String>,
        at: Option<usize>,
        set: impl Fn(usize, &mut Setup) + Send + Sync + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let set = Arc::new(set);
        let id = format!("bot-{}-{}", platform.id(), name.to_lowercase());
        let handle = window.window_handle();
        let control = select(
            id,
            name,
            labels,
            at,
            self.open == Some((platform, pick)),
            move |this: &mut Self, open, _| this.open = open.then_some((platform, pick)),
            move |_: &mut Self, i, cx| {
                let set = set.clone();
                let this = cx.weak_entity();
                // `select` gives no window; the row is being updated until this returns.
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            this.set(platform, move |s| set(i, s), window, cx)
                        })
                    });
                });
            },
            window,
            cx,
        );
        line(
            name,
            about.0,
            if about.1 { danger_text(p) } else { p.fa },
            div().w(z(220.)).flex_none().child(control),
        )
    }

    fn setup_view(
        &mut self,
        kind: &'static Kind,
        i: usize,
        v: &View,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = pal(cx);
        let platform = kind.platform;
        let s = &v.setup;
        let mut rows: Vec<AnyElement> = vec![];

        let projects = self.projects.clone();
        let at = projects.iter().position(|(id, _)| *id == s.project);
        let about = match at {
            None if projects.is_empty() => (t!("Add a project with a folder first.").into(), true),
            None => (t!("Choose where new chats start.").into(), true),
            Some(_) => (
                t!("New chats start here. Another one can be chosen there.").into(),
                false,
            ),
        };
        let names = projects.iter().map(|x| x.1.clone()).collect();
        rows.push(self.choice(
            platform,
            Pick::Project,
            t!("Project"),
            about,
            names,
            at,
            move |i, s| {
                if let Some((id, _)) = projects.get(i) {
                    s.project = id.clone();
                }
            },
            window,
            cx,
        ));

        let accounts = self.accounts.clone();
        let mut names = vec![t!("The project\u{2019}s own").to_string()];
        names.extend(accounts.iter().map(|x| x.1.clone()));
        let at = match &s.account {
            None => Some(0),
            Some(a) => accounts.iter().position(|(id, _)| id == a).map(|i| i + 1),
        };
        let about = match at {
            None => (t!("The chosen account is signed out or gone.").into(), true),
            _ => (
                t!("A chat can go on as another one from there, too.").into(),
                false,
            ),
        };
        rows.push(self.choice(
            platform,
            Pick::Account,
            t!("Account"),
            about,
            names,
            at,
            move |i, s| {
                s.account = i
                    .checked_sub(1)
                    .and_then(|i| accounts.get(i))
                    .map(|a| a.0.clone());
                // One account's models aren't another's.
                s.model = None;
            },
            window,
            cx,
        ));

        if let Some(account) = &s.account {
            let listed = cx
                .try_global::<crate::settings::AccountModels>()
                .and_then(|m| m.0.get(account).cloned())
                .unwrap_or_default();
            let mut models: Vec<(Option<String>, String)> = vec![(None, t!("Default").into())];
            models.extend(
                (listed.into_iter())
                    .filter(|(v, _)| v != "default")
                    .map(|(v, l)| (Some(v), l)),
            );
            if s.model.is_some() && !models.iter().any(|(v, _)| *v == s.model) {
                models.push((s.model.clone(), s.model.clone().unwrap_or_default()));
            }
            let about = match models.len() {
                1 => t!("Its models are listed here once a chat of that account has started."),
                _ => t!("For the chats this bot starts."),
            };
            let at = models.iter().position(|(v, _)| *v == s.model);
            let names = models.iter().map(|m| m.1.clone()).collect();
            rows.push(self.choice(
                platform,
                Pick::Model,
                t!("Model"),
                (about.into(), false),
                names,
                at,
                move |i, s| s.model = models.get(i).and_then(|m| m.0.clone()),
                window,
                cx,
            ));
        }

        let mode: ChatMode = serde_json::from_value(serde_json::Value::from(s.mode.as_str()))
            .unwrap_or(ChatMode::Default);
        let full = mode == ChatMode::BypassPermissions;
        let about = match full {
            true => t!("Whoever is on the list below can then run any command on this computer, and nobody is asked first.").into(),
            false => format!("{}.", mode_hint(mode)),
        };
        rows.push(
            self.choice(
                platform,
                Pick::Mode,
                t!("Mode"),
                (about, full),
                ChatMode::ALL
                    .iter()
                    .map(|m| mode_label(*m).into())
                    .collect(),
                ChatMode::ALL.iter().position(|m| *m == mode),
                |i, s| s.mode = ChatMode::ALL.get(i).map_or("", |m| m.as_str()).into(),
                window,
                cx,
            ),
        );

        let at = APPROVALS
            .iter()
            .position(|a| a.0 == s.approvals)
            .unwrap_or(0);
        rows.push(self.choice(
            platform,
            Pick::Approvals,
            t!("Approvals"),
            (tr(APPROVALS[at].2).into(), false),
            APPROVALS.iter().map(|a| tr(a.1).into()).collect(),
            Some(at),
            |i, s| s.approvals = APPROVALS.get(i).map_or(Approvals::Off, |a| a.0),
            window,
            cx,
        ));

        // Who may use it.
        let free = self.busy.is_none();
        let button = |id: String, label: &'static str, kind: Btn, cx: &App| {
            btn(SharedString::from(id), label, None, kind, true, free, cx)
        };
        let adds = free && !self.who[i].read(cx).value().trim().is_empty();
        let add = btn("bot-add", t!("Allow"), None, Btn::Plain, true, adds, cx).when(adds, |b| {
            b.on_click(cx.listener(move |this, _, window, cx| this.add_person(i, window, cx)))
        });
        let typed = div()
            .flex()
            .items_center()
            .gap(z(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(field(&self.who[i], true, false, cx)),
            )
            .child(add);
        let nobody = s.people.is_empty();
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap(z(8.))
                .py(z(10.))
                .child(div().text_size(z(13.)).child(t!("Who may use it")))
                .child(
                    div()
                        .text_size(z(13.))
                        .line_height(relative(1.45))
                        .text_color(p.fa)
                        .child(t!(
                            "{nobody}{who} Anyone else gets no answer.",
                            nobody = if nobody {
                                format!("{} ", t!("Nobody yet."))
                            } else {
                                String::new()
                            },
                            who = tr(kind.who.1)
                        )),
                )
                .child(
                    div()
                        .max_w(z(360.))
                        .child(labeled(tr(kind.who.0), None, typed, cx)),
                )
                .into_any_element(),
        );
        for x in &s.people {
            let id = x.id.clone();
            let gone =
                button(format!("bot-off-{id}"), t!("Remove"), Btn::Ghost, cx).when(free, |b| {
                    b.on_click(cx.listener(move |this, _, window, cx| {
                        let id = id.clone();
                        this.set(
                            platform,
                            move |s| s.people.retain(|p| p.id != id),
                            window,
                            cx,
                        )
                    }))
                });
            rows.push(someone(
                &x.name,
                format!("ID {}", x.id),
                vec![gone.into_any_element()],
                cx,
            ));
        }
        for g in &s.groups {
            let id = g.id.clone();
            let gone =
                button(format!("bot-off-{id}"), t!("Remove"), Btn::Ghost, cx).when(free, |b| {
                    b.on_click(cx.listener(move |this, _, window, cx| {
                        let id = id.clone();
                        this.set(
                            platform,
                            move |s| s.groups.retain(|g| g.id != id),
                            window,
                            cx,
                        )
                    }))
                });
            let about = t!("Group. Only people on the list are heard there; everyone in it can read the answers.");
            rows.push(someone(
                &g.name,
                about.into(),
                vec![gone.into_any_element()],
                cx,
            ));
        }
        if !v.attempts.is_empty() {
            rows.push(
                div()
                    .pt(z(12.))
                    .pb(z(4.))
                    .text_size(z(13.))
                    .text_color(p.fa)
                    .child(t!("Wrote to the bot and got no answer. Names are as they call themselves; go by the ID."))
                    .into_any_element(),
            );
        }
        for a in &v.attempts {
            let (yes, off) = (a.clone(), a.id.clone());
            let label = match a.kind {
                AttemptKind::Person => t!("Allow"),
                AttemptKind::Group => t!("Allow this group"),
            };
            let allow =
                button(format!("bot-yes-{}", a.id), label, Btn::Plain, cx).when(free, |b| {
                    b.on_click(cx.listener(move |this, _, window, cx| {
                        let a = yes.clone();
                        this.allow(platform, a.kind, a.id, a.name, window, cx)
                    }))
                });
            let dismiss =
                button(format!("bot-no-{}", a.id), t!("Dismiss"), Btn::Ghost, cx).when(free, |b| {
                    b.on_click(cx.listener(move |this, _, window, cx| {
                        let id = off.clone();
                        this.work(
                            platform,
                            move |b| b.dismiss(platform, &id),
                            move |this, got, _, _| {
                                if let Err(e) = got {
                                    this.say(platform, e, true);
                                }
                            },
                            window,
                            cx,
                        )
                    }))
                });
            let buttons = vec![allow.into_any_element(), dismiss.into_any_element()];
            rows.push(someone(&a.name, tried(a), buttons, cx));
        }
        div().flex().flex_col().children(rows)
    }

    fn service(
        &mut self,
        i: usize,
        kind: &'static Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let platform = kind.platform;
        let id = |what: &str| SharedString::from(format!("bot-{what}-{}", platform.id()));
        let there = (self.views.as_ref()).and_then(|v| v.get(i).cloned().flatten());
        let free = self.busy.is_none() && self.views.is_some();
        let busy = self.busy == Some(platform);
        let (state, bad) = match &there {
            None if self.views.is_none() => (String::new(), false),
            None => (t!("Not connected").into(), false),
            Some(v) => {
                let sign = if platform == Platform::Telegram {
                    "@"
                } else {
                    ""
                };
                let who = match v.who.at.as_str() {
                    "" => v.who.name.clone(),
                    at => format!("{} \u{b7} {sign}{at}", v.who.name),
                };
                match &v.problem {
                    Some(e) if who.is_empty() => (e.clone(), true),
                    Some(e) => (format!("{who} \u{b7} {e}"), true),
                    None if v.up => (t!("{who} \u{b7} listening", who = who), false),
                    None => (format!("{who} \u{b7} connecting\u{2026}"), false),
                }
            }
        };
        let buttons: Vec<AnyElement> =
            if there.is_some() {
                let leaving = self.leaving == Some(platform);
                vec![
                    btn(id("test"), t!("Test"), None, Btn::Plain, true, free, cx)
                        .when(free, |b| {
                            b.on_click(cx.listener(move |this, _, window, cx| {
                                this.test(platform, window, cx)
                            }))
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
                            this.disconnect(platform, window, cx)
                        }))
                    })
                    .into_any_element(),
                ]
            } else if self.form != Some(platform) {
                vec![
                    btn(id("on"), t!("Connect"), None, Btn::Plain, true, free, cx)
                        .when(free, |b| {
                            b.on_click(cx.listener(move |this, _, window, cx| {
                                this.clear(window, cx);
                                this.form = Some(platform);
                                this.note = None;
                                this.token.update(cx, |i, cx| i.focus(window, cx));
                                cx.notify();
                            }))
                        })
                        .into_any_element(),
                ]
            } else {
                vec![]
            };
        let form =
            (there.is_none() && self.form == Some(platform)).then(|| self.form_view(kind, cx));
        // A bot that can't start has nothing to set up.
        let setup = (there.as_ref())
            .filter(|v| !v.who.id.is_empty())
            .map(|v| self.setup_view(kind, i, v, window, cx));
        let note = self.note.as_ref().filter(|n| n.platform == platform);
        div()
            .id(id("row"))
            .role(Role::Group)
            .aria_label(platform.label())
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
                            .child(div().text_size(z(13.)).child(platform.label()))
                            .child(
                                div()
                                    .text_size(z(13.))
                                    .line_height(relative(1.45))
                                    .text_color(if bad { danger_text(p) } else { p.fa })
                                    .child(state),
                            )
                            .children(there.as_ref().filter(|v| !v.token.is_empty()).map(|v| {
                                div()
                                    .text_size(z(13.))
                                    .line_height(relative(1.45))
                                    .text_color(p.fa)
                                    .child(v.token)
                            })),
                    )
                    .when(busy, |d| {
                        d.child(crate::page::spinner(id("busy"), 14., p.mu))
                    })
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
            .children(setup)
            .into_any_element()
    }
}

fn tried(a: &Attempt) -> String {
    use chrono::TimeZone as _;
    let when = (chrono::Local.timestamp_millis_opt(a.at).single())
        .map_or_else(String::new, |t| t.format("%-d %b, %H:%M").to_string());
    let times = match a.count {
        0 | 1 => String::new(),
        n => format!(" {}", t!("\u{b7} {n} messages", n = n)),
    };
    let group = match a.kind {
        AttemptKind::Person if !a.group.is_empty() => {
            format!(" {}", t!("\u{b7} in {group}", group = a.group))
        }
        _ => String::new(),
    };
    format!("ID {}{group} \u{b7} {when}{times}", a.id)
}

/// A name with what it means on the left, its control on the right.
fn line(name: &'static str, about: String, tone: Hsla, control: Div) -> AnyElement {
    div()
        .py(z(8.))
        .flex()
        .items_center()
        .gap(z(16.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(z(2.))
                .child(div().text_size(z(13.)).child(name))
                .child(
                    div()
                        .text_size(z(13.))
                        .line_height(relative(1.45))
                        .text_color(tone)
                        .child(about),
                ),
        )
        .child(control)
        .into_any_element()
}

/// A person or group on a list, with what can be done.
fn someone(name: &str, about: String, buttons: Vec<AnyElement>, cx: &App) -> AnyElement {
    let p = pal(cx);
    let name = if name.is_empty() {
        t!("No name yet")
    } else {
        name
    };
    div()
        .py(z(8.))
        .flex()
        .items_center()
        .gap(z(8.))
        .border_t_1()
        .border_color(p.hair)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(z(2.))
                .child(div().text_size(z(13.)).truncate().child(name.to_string()))
                .child(
                    div()
                        .text_size(z(13.))
                        .line_height(relative(1.45))
                        .text_color(p.fa)
                        .child(about),
                ),
        )
        .children(buttons)
        .into_any_element()
}

impl Render for BotsRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<AnyElement> = KINDS
            .iter()
            .enumerate()
            .map(|(i, kind)| self.service(i, kind, window, cx))
            .collect();
        div().flex().flex_col().children(rows)
    }
}

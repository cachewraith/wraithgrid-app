//! A project's team on its page (`TeamSection.tsx`, #79): agents saved once (role, account,
//! model/effort/mode, first message, own branch folder or the project's), started together as
//! chats; their running state, add/edit/remove in place. The plan of a start (`lib/team.ts`) is
//! here too; the window runs it (`shell/team.rs`).

use crate::tokens::cpx;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use wraithgrid_i18n::{t, tn};

use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use wraithgrid_core::config::{is_chat_model, Account, Config, Pane, TeamAgent};
use wraithgrid_core::ids::new_id;
use wraithgrid_core::paths::{slugify, worktree_root_label};
use wraithgrid_core::types::{ChatEffort, ChatMode, TEAM_MAX};
use wraithgrid_team::{Board, Setup};
use wraithgrid_usage::auto_switch::peak_use;
use wraithgrid_usage::format::fmt_until;
use wraithgrid_usage::model::{live_window, AccountLimits, UsageWindow};

const MENU_W: f32 = 190.0;

/// The agent's own branch: `team/<role>` (its worktree folder is `team-<role>`).
pub fn team_branch(role: &str) -> String {
    let slug = slugify(role);
    format!("team/{}", if slug.is_empty() { "agent" } else { &slug })
}

/// A started agent's state word (`stateOf`): a pane with no status yet is still starting, so it
/// counts as working.
fn state_word(status: Option<&str>) -> &'static str {
    match status.unwrap_or("starting") {
        "approval" => "needs you",
        "running" | "starting" | "background" => "working",
        _ => "idle",
    }
}

/// What Start team does with one agent.
#[derive(Debug, PartialEq)]
pub enum TeamStep<'a> {
    /// Already open: show it rather than start it twice.
    Focus(&'a TeamAgent, String),
    Start(&'a TeamAgent, &'a Account),
    /// Its account was removed: skipped.
    Skip(&'a TeamAgent),
}

/// `planTeam`.
pub fn plan_team<'a>(
    team: &[&'a TeamAgent],
    accounts: &'a [Account],
    panes: &[Pane],
) -> Vec<TeamStep<'a>> {
    team.iter()
        .map(|&agent| {
            if let Some(p) = panes
                .iter()
                .find(|p| p.team_agent_id.as_deref() == Some(&agent.id))
            {
                return TeamStep::Focus(agent, p.id.clone());
            }
            match accounts
                .iter()
                .find(|a| Some(&a.id) == agent.account_id.as_ref())
            {
                Some(account) => TeamStep::Start(agent, account),
                None => TeamStep::Skip(agent),
            }
        })
        .collect()
}

/// Why some agents may not run (`teamWarnings`): a missing account, or one at its 5-hour or
/// weekly limit.
pub fn team_warnings<'a>(
    steps: &[TeamStep<'a>],
    limits: &BTreeMap<String, AccountLimits>,
    now: i64,
) -> Vec<(&'a TeamAgent, String)> {
    steps
        .iter()
        .filter_map(|s| match s {
            TeamStep::Skip(a) => Some((*a, t!("account missing · skipped").to_string())),
            TeamStep::Start(a, account) => peak_use(limits.get(&account.id), now)
                .filter(|p| p.pct >= 100)
                .map(|p| {
                    (
                        *a,
                        t!(
                            "{limit} limit {pct}%",
                            limit = p.window.label(),
                            pct = p.pct
                        ),
                    )
                }),
            TeamStep::Focus(..) => None,
        })
        .collect()
}

/// The team's open panes, in the team's order.
pub fn team_pane_ids(team: &[TeamAgent], panes: &[Pane]) -> Vec<String> {
    team.iter()
        .flat_map(|a| {
            panes
                .iter()
                .filter(|p| p.team_agent_id.as_deref() == Some(&a.id))
                .map(|p| p.id.clone())
        })
        .collect()
}

/// Accounts that two or more agents use: they share its limit (#100). (account, roles)
pub fn shared_accounts(team: &[TeamAgent]) -> Vec<(String, Vec<String>)> {
    let mut by: Vec<(String, Vec<String>)> = vec![];
    for a in team {
        let Some(id) = &a.account_id else { continue };
        match by.iter_mut().find(|(k, _)| k == id) {
            Some((_, roles)) => roles.push(a.role.clone()),
            None => by.push((id.clone(), vec![a.role.clone()])),
        }
    }
    by.retain(|(_, roles)| roles.len() > 1);
    by
}

/// "Builder and Tests", "A, B and C".
fn list_roles(roles: &[String]) -> String {
    match roles {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => t!("{list} and {last}", list = rest.join(", "), last = last),
    }
}

/// `CHAT_MODE_LABEL`.
fn mode_label(m: ChatMode) -> &'static str {
    match m {
        ChatMode::Default => t!("Ask before edits"),
        ChatMode::AcceptEdits => t!("Accept edits"),
        ChatMode::Plan => t!("Plan"),
        ChatMode::Auto => t!("Auto"),
        ChatMode::DontAsk => t!("Don't ask"),
        ChatMode::BypassPermissions => t!("Full access"),
    }
}

/// "opus · high · plan", or "default" when nothing is set.
fn settings_line(a: &TeamAgent) -> String {
    let parts: Vec<String> = [
        a.model.clone(),
        a.effort.map(|e| e.as_str().to_string()),
        a.chat_mode.map(|m| mode_label(m).to_lowercase()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        "default".into()
    } else {
        parts.join(" · ")
    }
}

fn blank(account_id: Option<String>) -> TeamAgent {
    TeamAgent {
        id: new_id("t"),
        role: String::new(),
        account_id,
        model: None,
        effort: None,
        chat_mode: None,
        prompt: String::new(),
        folder: "worktree".into(),
    }
}

pub enum TeamEvent {
    /// Add or replace an agent: (project, agent).
    Save(String, TeamAgent),
    /// (project, agent id)
    Remove(String, String),
    /// Start the team, or one agent of it: (project, only).
    Start(String, Option<String>),
    Stop(String),
    /// Make this agent the project's coordinator, or none: (project, agent id).
    Coordinator(String, Option<String>),
    /// Show a chat of the run, by its stable id.
    Reveal(String),
    /// Ask to merge a branch: (project, branch).
    Merge(String, String),
}

/// The agent being edited in place, or a new one.
struct AgentForm {
    agent: TeamAgent,
    new: bool,
    role: Entity<InputState>,
    model: Entity<InputState>,
    prompt: Entity<TextareaState>,
}

pub struct TeamSection {
    config: Config,
    ws_id: String,
    statuses: HashMap<String, &'static str>,
    limits: BTreeMap<String, AccountLimits>,
    form: Option<AgentForm>,
    /// The agent whose menu is open, at a point of the window.
    menu: Option<(String, Point<Pixels>)>,
    /// The form's select whose list is open (Account, Effort or Mode).
    open_pick: Option<&'static str>,
    /// The coordinated run (#282), the last one once it ended.
    board: Option<Arc<Board>>,
    tight: crate::page::Tight,
}

impl TeamSection {
    pub fn new(
        config: Config,
        ws_id: String,
        statuses: HashMap<String, &'static str>,
        tight: crate::page::Tight,
    ) -> Self {
        TeamSection {
            tight,
            config,
            ws_id,
            statuses,
            limits: BTreeMap::new(),
            form: None,
            menu: None,
            open_pick: None,
            board: None,
        }
    }

    pub fn project(&self) -> &str {
        &self.ws_id
    }

    pub fn set_board(&mut self, ws: &str, board: Option<Arc<Board>>, cx: &mut Context<Self>) {
        if self.ws_id == ws {
            self.board = board;
            cx.notify();
        }
    }

    /// The team agent that coordinates, when one is set.
    fn coordinator(&self) -> Option<String> {
        let ws = self.config.workspaces.iter().find(|w| w.id == self.ws_id)?;
        Setup::of(&ws.extra).map(|s| s.agent)
    }

    pub fn set_data(
        &mut self,
        config: Config,
        statuses: HashMap<String, &'static str>,
        cx: &mut Context<Self>,
    ) {
        self.config = config;
        self.statuses = statuses;
        cx.notify();
    }

    pub fn set_limits(&mut self, limits: BTreeMap<String, AccountLimits>, cx: &mut Context<Self>) {
        if self.limits != limits {
            self.limits = limits;
            cx.notify();
        }
    }

    fn team(&self) -> Vec<TeamAgent> {
        self.config
            .workspaces
            .iter()
            .find(|w| w.id == self.ws_id)
            .map(|w| w.team.clone())
            .unwrap_or_default()
    }

    fn edit(&mut self, agent: TeamAgent, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.open_pick = None;
        let role = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Reviewer"))
                .default_value(agent.role.clone())
        });
        let model = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("default"))
                .default_value(agent.model.clone().unwrap_or_default())
        });
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!(
                    "You review every change in this repo for security and missing tests."
                ))
                .auto_grow(3, 8)
                .default_value(agent.prompt.clone())
        });
        // Typing changes the branch shown and what Save allows; Enter saves, as a form submits.
        for input in [&role, &model] {
            cx.subscribe(input, |this, _, e: &InputEvent, cx| match e {
                InputEvent::PressEnter { .. } => this.save(cx),
                _ => cx.notify(),
            })
            .detach();
        }
        cx.observe(&prompt, |_, _, cx| cx.notify()).detach();
        role.update(cx, |r, cx| r.focus(window, cx));
        self.form = Some(AgentForm {
            agent,
            new,
            role,
            model,
            prompt,
        });
        cx.notify();
    }

    /// The form's agent as it would be saved, if Save is allowed.
    fn ready(&self, cx: &App) -> Option<TeamAgent> {
        let f = self.form.as_ref()?;
        let role: String = f.role.read(cx).value().trim().chars().take(40).collect();
        let model = f.model.read(cx).value().trim().to_string();
        let prompt: String = f
            .prompt
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(4000)
            .collect();
        let ok = !role.is_empty()
            && f.agent.account_id.is_some()
            && (model.is_empty() || is_chat_model(&model));
        ok.then(|| TeamAgent {
            role,
            model: (!model.is_empty()).then_some(model),
            prompt,
            ..f.agent.clone()
        })
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Some(agent) = self.ready(cx) {
            self.form = None;
            cx.emit(TeamEvent::Save(self.ws_id.clone(), agent));
            cx.notify();
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    fn agent_menu(&self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let started = self
            .config
            .workspaces
            .iter()
            .find(|w| w.id == self.ws_id)
            .is_some_and(|w| {
                w.panes
                    .iter()
                    .any(|p| p.team_agent_id.as_deref() == Some(id))
            });
        let item = |key: &'static str, label: &'static str, danger: bool| {
            div()
                .id(key)
                .role(Role::MenuItem)
                .aria_label(label)
                .px_2()
                .py_1()
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .child(crate::motion::glow(
                    None,
                    theme.secondary,
                    crate::tokens::r2(),
                ))
                .when(danger, |d| d.text_color(theme.danger))
                .child(label)
        };
        let (edit, start, remove) = (id.to_string(), id.to_string(), id.to_string());
        let leads = self.coordinator().as_deref() == Some(id);
        let lead = (!leads).then(|| id.to_string());
        div()
            .id("team-menu")
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(px(MENU_W))
            .p_1()
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_lg()
            .text_size(rems(0.8125))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                item("team-menu-edit", t!("Edit"), false).on_click(cx.listener(
                    move |this, _, window, cx| {
                        if let Some(a) = this.team().into_iter().find(|a| a.id == edit) {
                            this.edit(a, false, window, cx);
                        }
                    },
                )),
            )
            .child(
                item(
                    "team-menu-start",
                    if started {
                        t!("Show this agent")
                    } else {
                        t!("Start this agent")
                    },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    cx.emit(TeamEvent::Start(this.ws_id.clone(), Some(start.clone())));
                    cx.notify();
                })),
            )
            .child(
                item(
                    "team-menu-lead",
                    match leads {
                        true => t!("Stop coordinating"),
                        false => t!("Make coordinator"),
                    },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    cx.emit(TeamEvent::Coordinator(this.ws_id.clone(), lead.clone()));
                    cx.notify();
                })),
            )
            .child(
                div()
                    .mt_1()
                    .pt_1()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        item("team-menu-remove", t!("Remove"), true).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.menu = None;
                                cx.emit(TeamEvent::Remove(this.ws_id.clone(), remove.clone()));
                                cx.notify();
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn form_view(&self, f: &AgentForm, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let tight = self.tight.get();
        // Little room: the fields under each other.
        let wide = |d: Div, n: f32| if tight { d.w_full() } else { share(d, n) };
        let a = &f.agent;
        let p = crate::page::pal(cx);
        let label = |t: &'static str| {
            div()
                .text_size(crate::page::z(12.))
                .text_color(p.mu)
                .child(t)
        };
        // `select.inpt` (2.16's `<select>`): Account, Effort and Mode.
        let open = self.open_pick;
        let set_open = |id: &'static str| {
            move |this: &mut Self, on: bool, _: &mut Context<Self>| {
                this.open_pick = on.then_some(id);
            }
        };
        let mut account_ids: Vec<String> = vec![];
        let mut account_names: Vec<String> = vec![];
        if let Some(id) = a
            .account_id
            .as_ref()
            .filter(|id| self.config.account(id).is_none())
        {
            account_ids.push(id.clone());
            account_names.push(t!("Account missing").into());
        }
        for x in &self.config.accounts {
            account_ids.push(x.id.clone());
            account_names.push(format!("{} · {}", x.name, x.cli.spec().label));
        }
        let account_at = a
            .account_id
            .as_ref()
            .and_then(|id| account_ids.iter().position(|x| x == id));
        let accounts = crate::select::select(
            "team-acct",
            t!("Account"),
            account_names,
            account_at,
            open == Some("team-acct"),
            set_open("team-acct"),
            move |this, i, _| {
                if let Some(f) = &mut this.form {
                    f.agent.account_id = account_ids.get(i).cloned();
                }
            },
            window,
            cx,
        );
        let efforts: Vec<Option<ChatEffort>> = std::iter::once(None)
            .chain(ChatEffort::ALL.iter().copied().map(Some))
            .collect();
        let effort = crate::select::select(
            "team-effort",
            t!("Effort"),
            efforts
                .iter()
                .map(|e| e.map_or("default", |e| e.as_str()).to_string())
                .collect(),
            efforts.iter().position(|e| *e == a.effort),
            open == Some("team-effort"),
            set_open("team-effort"),
            move |this, i, _| {
                if let Some(f) = &mut this.form {
                    f.agent.effort = efforts.get(i).copied().flatten();
                }
            },
            window,
            cx,
        );
        let modes: Vec<ChatMode> = ChatMode::ALL.to_vec();
        let mode = crate::select::select(
            "team-mode",
            t!("Mode"),
            modes.iter().map(|m| mode_label(*m).to_string()).collect(),
            modes
                .iter()
                .position(|m| *m == a.chat_mode.unwrap_or(ChatMode::Default)),
            open == Some("team-mode"),
            set_open("team-mode"),
            move |this, i, _| {
                if let Some(f) = &mut this.form {
                    let m = modes.get(i).copied().unwrap_or(ChatMode::Default);
                    f.agent.chat_mode = (m != ChatMode::Default).then_some(m);
                }
            },
            window,
            cx,
        );
        let role_now = f.role.read(cx).value().to_string();
        let model_now = f.model.read(cx).value().trim().to_string();
        let model_ok = model_now.is_empty() || is_chat_model(&model_now);
        let radio = |value: &'static str, title: AnyElement, note: SharedString| {
            let on = a.folder == value;
            div()
                .id(SharedString::from(format!("team-folder-{value}")))
                .role(Role::RadioButton)
                .aria_label(value)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .flex()
                .gap_2()
                .cursor_pointer()
                .child(
                    div()
                        .mt(cpx(3.))
                        .size(cpx(12.))
                        .flex_shrink_0()
                        .rounded_full()
                        .border_1()
                        .border_color(if on {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .when(on, |d| d.bg(theme.foreground)),
                )
                .child(
                    div().flex().flex_col().child(title).child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(note),
                    ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(f) = &mut this.form {
                        f.agent.folder = value.into();
                    }
                    cx.notify();
                }))
        };
        let ready = self.ready(cx).is_some();
        let button = |id: &'static str, text: &'static str| {
            crate::page::btn(id, text, None, crate::page::Btn::Ghost, false, true, cx)
        };
        let remove = (!f.new).then(|| f.agent.id.clone());
        div()
            .id("team-edit")
            .px(crate::page::z(10.))
            .pt(crate::page::z(16.))
            .pb(crate::page::z(18.))
            .flex()
            .flex_col()
            .gap(crate::page::z(14.))
            .border_b_1()
            .border_color(p.hair)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    // An open list closes first.
                    if this.open_pick.take().is_some() {
                        return cx.notify();
                    }
                    this.cancel(cx);
                }
            }))
            // `.team-edit`: Role 160px | Account 1fr | Model, Effort, Mode 1.4fr (those three
            // `1fr 0.8fr 1.5fr`, 10 apart), 16 between the columns.
            .child(
                div()
                    .flex()
                    .when(tight, |d| d.flex_col())
                    .gap(crate::page::z(16.))
                    .child(field_col(label(t!("Role")), crate::page::field(&f.role, false, false, cx)).when(!tight, |d| d.w(crate::page::z(160.)).flex_none()))
                    .child(wide(field_col(label(t!("Account")), accounts), 1.))
                    .child(wide(
                        div()
                            .flex()
                            .when(tight, |d| d.flex_col())
                            .gap(crate::page::z(10.))
                            .child(wide(
                                field_col(
                                    label(t!("Model")),
                                    crate::page::field(&f.model, false, !model_ok, cx),
                                ),
                                1.,
                            ))
                            .child(wide(field_col(label(t!("Effort")), effort), 0.8))
                            .child(wide(field_col(label(t!("Mode")), mode), 1.5)),
                        1.4,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .items_baseline()
                            .child(label(t!("First message")))
                            // `.team-f em`: mono 11px, 4px after the name.
                            .child(
                                div()
                                    .ml(crate::page::z(4.))
                                    .font_family(crate::terminal::mono(cx))
                                    .text_size(crate::page::z(12.))
                                    .text_color(p.fa)
                                    .child(t!("optional, sent when it starts")),
                            ),
                    )
                    .child(Textarea::new(&f.prompt)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(label(t!("Folder")))
                    .child(radio(
                        "worktree",
                        div()
                            .flex()
                            .gap_1()
                            .child(t!("Its own branch folder"))
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(crate::terminal::mono(cx))
                                    .text_color(theme.muted_foreground)
                                    .child(team_branch(&role_now)),
                            )
                            .into_any_element(),
                        t!("A git worktree under {prefs}, so agents can't overwrite each other. Not a git repo: the project folder, with a notice.", prefs = worktree_root_label(wraithgrid_core::prefs::text(
                                &self.config.settings.prefs,
                                "worktreeFolder"
                            )))
                        .into(),
                    ))
                    .child(radio(
                        "shared",
                        div().child(t!("The project folder")).into_any_element(),
                        t!("Shared with the other agents: they can overwrite each other's edits.")
                            .into(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when_some(remove, |d, id| {
                        d.child(button("team-remove", t!("Remove")).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.form = None;
                                cx.emit(TeamEvent::Remove(this.ws_id.clone(), id.clone()));
                                cx.notify();
                            },
                        )))
                    })
                    .child(div().flex_1())
                    .child(
                        button("team-cancel", t!("Cancel"))
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        crate::page::btn("team-save", t!("Save"), None, crate::page::Btn::Plain, false, ready, cx)
                            .when(ready, |d| d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))),
                    ),
            )
            .into_any_element()
    }
}

/// `.team-f`: a field's small name over its control, 6 apart.
fn field_col(name: impl IntoElement, control: impl IntoElement) -> Div {
    div()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap(crate::page::z(6.))
        .child(name)
        .child(control)
}

/// `n` shares of a row (`minmax(0, n fr)`).
fn share(mut d: Div, n: f32) -> Div {
    d.style().flex_grow = Some(n);
    d.style().flex_shrink = Some(1.);
    d.style().flex_basis = Some(relative(0.).into());
    d.min_w(px(0.))
}

impl EventEmitter<TeamEvent> for TeamSection {}

/// "42%" next to an account, amber from the auto-switch threshold (#100); the tooltip has both
/// windows and their resets.
fn account_use(
    limits: Option<&AccountLimits>,
    now: i64,
    warn_at: i64,
    id: String,
    cx: &App,
) -> Option<AnyElement> {
    let peak = peak_use(limits, now)?;
    let limits = limits?;
    let line = |name: &str, w: Option<UsageWindow>| {
        live_window(w, now).map(|l| {
            t!(
                "{name} {pct}% · resets in {time}",
                name = name,
                pct = (l.utilization * 100.0).round() as i64,
                time = fmt_until(l.resets_at, now)
            )
        })
    };
    let tip = [
        line(t!("5-hour"), limits.five_hour),
        line(t!("Weekly"), limits.seven_day),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");
    let theme = cx.theme();
    Some(
        div()
            .id(SharedString::from(format!("team-use-{id}")))
            .flex_none()
            .text_size(crate::page::z(12.))
            .text_color(if peak.pct >= warn_at {
                theme.warning
            } else {
                theme.muted_foreground
            })
            .child(format!("{}%", peak.pct))
            .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            .into_any_element(),
    )
}

impl Render for TeamSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let now = wraithgrid_usage::now_ms();
        let Some(ws) = self
            .config
            .workspaces
            .iter()
            .find(|w| w.id == self.ws_id)
            .cloned()
        else {
            return div().id("team");
        };
        let team = &ws.team;
        let pane_of = |a: &TeamAgent| {
            ws.panes
                .iter()
                .find(|p| p.team_agent_id.as_deref() == Some(&a.id))
        };
        let running = team.iter().filter(|a| pane_of(a).is_some()).count();
        let editing = self.form.as_ref().map(|f| f.agent.id.clone());
        let p = crate::page::pal(cx);
        let warn_at = self.config.settings.auto_switch_at;
        // (text, color).
        let state_of = |a: &TeamAgent| -> (&'static str, Hsla) {
            if editing.as_ref() == Some(&a.id) {
                return ("editing", theme.muted_foreground);
            }
            if a.account_id
                .as_ref()
                .is_none_or(|id| self.config.account(id).is_none())
            {
                return (t!("skipped"), theme.muted_foreground);
            }
            let Some(pane) = pane_of(a) else {
                return (t!("not started"), theme.muted_foreground);
            };
            match state_word(self.statuses.get(&pane.id).copied()) {
                "needs you" => (t!("needs you"), theme.warning),
                "working" => (t!("working"), theme.success),
                _ => (t!("idle"), theme.muted_foreground),
            }
        };
        // `.team-m`: the UI font at 11px, quiet (`refresh.css` took them off mono).
        let meta = |t: String| {
            div()
                .text_size(crate::page::z(12.))
                .text_color(p.fa)
                .truncate()
                .child(t)
        };
        let meta_icon = |icon: &str, t: String| {
            div()
                .flex()
                .items_center()
                .gap(cpx(5.))
                .min_w(px(0.))
                .text_size(crate::page::z(12.))
                .text_color(p.fa)
                .children(crate::icons::named(icon, crate::page::z(12.), p.fa))
                .child(div().min_w(px(0.)).truncate().child(t))
        };

        let leads = self.coordinator();
        let tight = self.tight.get();
        let mut rows: Vec<AnyElement> = vec![];
        for a in team {
            let account = a.account_id.as_ref().and_then(|id| self.config.account(id));
            let (state, tone) = state_of(a);
            let sel = editing.as_ref() == Some(&a.id);
            let (menu_at, menu_btn) = (a.id.clone(), a.id.clone());
            let acct = match account {
                Some(x) => div()
                    .flex()
                    .items_center()
                    .gap(cpx(6.))
                    .min_w(px(0.))
                    .child(crate::shell::provider_mark(
                        x.cli.as_str(),
                        &x.name,
                        13.,
                        cx,
                    ))
                    .child(
                        div()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(x.name.clone()),
                    )
                    .children(account_use(
                        self.limits.get(&x.id),
                        now,
                        warn_at,
                        a.id.clone(),
                        cx,
                    )),
                None => div().text_color(theme.warning).child(t!("Account missing")),
            };
            let row = div()
                .id(SharedString::from(format!("team-row-{}", a.id)))
                .a11y_toggle(a.role.clone(), sel);
            let role = div()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(a.role.clone()),
                )
                .when(leads.as_ref() == Some(&a.id), |d| {
                    d.child(meta("coordinator".into()))
                });
            rows.push(
                crate::page::line(row, if tight { 48. } else { 40. }, cx)
                    .when(sel, |d| d.bg(p.fill))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.menu = Some((menu_at.clone(), e.position));
                            cx.notify();
                        }),
                    )
                    .map(|d| {
                        // Little room: the account under the name; the rest is in Edit.
                        if tight {
                            let col = div().flex_1().min_w(px(0.)).py(cpx(6.));
                            return d.child(col.child(role).child(acct));
                        }
                        d.child(role.w(cpx(130.)).flex_none())
                            .child(div().flex_1().min_w(px(0.)).child(acct))
                            .child(div().flex_1().min_w(px(0.)).child(meta(settings_line(a))))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(if a.folder == "worktree" {
                                        meta_icon("Branch", team_branch(&a.role))
                                    } else {
                                        meta_icon("Folder", t!("project folder").into())
                                    }),
                            )
                    })
                    .child(
                        div()
                            .w(cpx(84.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .text_size(crate::page::z(12.))
                            .text_color(tone)
                            .child(state),
                    )
                    .child(
                        crate::page::icon_btn(
                            SharedString::from(format!("team-more-{}", a.id)),
                            t!("Agent {role}", role = a.role),
                            "More",
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, e: &ClickEvent, window, cx| {
                                let at = point(
                                    (e.position().x - px(MENU_W))
                                        .min(window.viewport_size().width - px(MENU_W + 8.))
                                        .max(cpx(8.)),
                                    e.position().y + cpx(10.),
                                );
                                this.menu = Some((menu_btn.clone(), at));
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element(),
            );
            if let Some(f) = self.form.as_ref().filter(|f| f.agent.id == a.id) {
                rows.push(self.form_view(f, window, cx));
            }
        }
        let shares = shared_accounts(team).into_iter().map(|(id, roles)| {
            let name = self
                .config
                .account(&id)
                .map_or(t!("an account").to_string(), |a| a.name.clone());
            div()
                .py_2()
                .border_b_1()
                .border_color(p.hair)
                .text_size(crate::page::z(12.))
                .text_color(p.fa)
                .child(t!(
                    "{roles} share {name}: one limit",
                    roles = list_roles(&roles),
                    name = name
                ))
        });
        let new_form = self
            .form
            .as_ref()
            .filter(|f| f.new && !team.iter().any(|a| a.id == f.agent.id))
            .map(|f| self.form_view(f, window, cx));
        let default_account = ws
            .account_id
            .clone()
            .filter(|id| self.config.account(id).is_some())
            .or_else(|| self.config.accounts.first().map(|a| a.id.clone()));
        let add = (new_form.is_none() && team.len() < TEAM_MAX).then(|| {
            div()
                .id("team-add")
                .a11y_button(t!("Add agent"))
                .h(crate::page::z(36.))
                .flex()
                .items_center()
                .gap(crate::page::z(8.))
                .cursor_pointer()
                .text_size(crate::page::z(13.))
                .text_color(p.fa)
                .hover(|d| d.text_color(p.tx))
                .children(crate::icons::named("Plus", crate::page::z(14.), p.fa))
                .child(t!("Add agent"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit(blank(default_account.clone()), true, window, cx)
                }))
        });
        let summary = if team.is_empty() {
            t!("Save a set of agents and start them together").to_string()
        } else if running > 0 {
            t!(
                "{running} of {team} running",
                running = running,
                team = team.len()
            )
        } else {
            tn!(team.len(), "{n} agent", "{n} agents")
        };
        let ws_id = ws.id.clone();
        let board = self.board.clone();
        let on = board.as_ref().is_some_and(|b| b.on());
        let action = (!team.is_empty() || on).then(|| {
            use crate::page::{btn, Btn};
            if running > 0 || on {
                btn(
                    "team-start",
                    if on { t!("Stop all") } else { t!("Stop team") },
                    Some("Stop"),
                    Btn::Ghost,
                    true,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(TeamEvent::Stop(ws_id.clone()))))
                .into_any_element()
            } else {
                btn(
                    "team-start",
                    t!("Start team"),
                    Some("Play"),
                    Btn::Plain,
                    true,
                    true,
                    cx,
                )
                .on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(TeamEvent::Start(ws_id.clone(), None))),
                )
                .into_any_element()
            }
        });
        // A run that ended stays to be read until the next one.
        let tasks = board.map(|b| {
            let still = |chat: &str| {
                let (_, pane) = wraithgrid_core::chats::find(&self.config, chat)?;
                let status = self.statuses.get(&pane.id);
                Some(status.is_none_or(|s| state_word(Some(s)) == "idle"))
            };
            crate::team_tasks::tasks_view(&ws.id, &b, still, tight, cx)
        });
        let viewport = window.viewport_size();
        let menu = self
            .menu
            .clone()
            .filter(|(id, _)| team.iter().any(|a| &a.id == id))
            .map(|(id, at)| self.agent_menu(&id, at, cx));

        div()
            .id("team")
            .flex()
            .flex_col()
            .child(crate::page::tight_head(
                t!("Team"),
                Some(summary),
                action,
                tight,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .children(shares)
                    .children(new_form)
                    .children(add),
            )
            .children(tasks)
            .when_some(menu, |d, menu| {
                // A scrim over the window closes the menu on any click outside it.
                d.child(
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id("team-scrim")
                                .occlude()
                                .w(viewport.width)
                                .h(viewport.height)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.menu = None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(|this, _, _, cx| {
                                        this.menu = None;
                                        cx.notify();
                                    }),
                                )
                                .child(menu),
                        ),
                    )
                    .with_priority(1),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        blank, list_roles, plan_team, settings_line, shared_accounts, team_branch, team_pane_ids,
        team_warnings, TeamStep,
    };
    use wraithgrid_core::config::{Account, Extra, Pane, TeamAgent};
    use wraithgrid_core::types::{ChatEffort, ChatMode};
    use wraithgrid_usage::model::{AccountLimits, UsageWindow};

    fn agent(id: &str, role: &str, account: Option<&str>) -> TeamAgent {
        TeamAgent {
            id: id.into(),
            role: role.into(),
            account_id: account.map(Into::into),
            ..blank(None)
        }
    }

    fn account(id: &str) -> Account {
        Account {
            id: id.into(),
            name: id.into(),
            cli: wraithgrid_core::agent_cli::AgentCli::Claude,
            config_dir: String::new(),
            color: String::new(),
            signed_in: true,
            imported: false,
            icon: String::new(),
            folder_id: None,
            extra: Extra::default(),
        }
    }

    fn pane(id: &str, agent: Option<&str>) -> Pane {
        Pane {
            id: id.into(),
            account_id: None,
            cwd: "~/x".into(),
            args: vec![],
            shell: false,
            title: id.into(),
            resume: true,
            has_conversation: false,
            view: wraithgrid_core::types::PaneView::Chat,
            chat_session_id: None,
            model: None,
            effort: None,
            chat_mode: None,
            team_agent_id: agent.map(Into::into),
            pinned: false,
            drawer: None,
            settled: false,
            snooze_until: None,
            last_turn_at: None,
            task: None,
            file: None,
            extra: Extra::default(),
        }
    }

    #[test]
    fn branches_are_team_slash_the_role_slug() {
        assert_eq!(team_branch("Code Reviewer!"), "team/code-reviewer");
        assert_eq!(team_branch("!!"), "team/agent");
    }

    #[test]
    fn plans_open_agents_as_focus_and_skips_missing_accounts() {
        let team = [
            agent("t1", "A", Some("a1")),
            agent("t2", "B", Some("gone")),
            agent("t3", "C", Some("a1")),
        ];
        let accounts = [account("a1")];
        let panes = [pane("p1", Some("t3"))];
        let refs: Vec<&TeamAgent> = team.iter().collect();
        let steps = plan_team(&refs, &accounts, &panes);
        assert!(matches!(steps[0], TeamStep::Start(a, _) if a.id == "t1"));
        assert!(matches!(steps[1], TeamStep::Skip(a) if a.id == "t2"));
        assert_eq!(steps[2], TeamStep::Focus(&team[2], "p1".into()));
        let warns = team_warnings(&steps, &BTreeMap::new(), 0);
        assert_eq!(warns.len(), 1);
        assert_eq!(warns[0].1, "account missing · skipped");
    }

    #[test]
    fn warns_about_an_account_at_its_limit() {
        let team = [agent("t1", "A", Some("a1"))];
        let accounts = [account("a1")];
        let refs: Vec<&TeamAgent> = team.iter().collect();
        let steps = plan_team(&refs, &accounts, &[]);
        let limits = BTreeMap::from([(
            "a1".to_string(),
            AccountLimits {
                five_hour: Some(UsageWindow {
                    utilization: 1.0,
                    resets_at: 10_000,
                }),
                seven_day: None,
                at: 0,
            },
        )]);
        let warns = team_warnings(&steps, &limits, 0);
        assert_eq!(warns[0].1, "5-hour limit 100%");
    }

    #[test]
    fn shared_accounts_list_their_roles_in_team_order() {
        let team = [
            agent("t1", "Builder", Some("a1")),
            agent("t2", "Solo", Some("a2")),
            agent("t3", "Tests", Some("a1")),
        ];
        let shared = shared_accounts(&team);
        assert_eq!(
            shared,
            vec![("a1".into(), vec!["Builder".into(), "Tests".into()])]
        );
        assert_eq!(list_roles(&shared[0].1), "Builder and Tests");
        assert_eq!(
            list_roles(&["A".into(), "B".into(), "C".into()]),
            "A, B and C"
        );
        let panes = [
            pane("p3", Some("t3")),
            pane("p1", Some("t1")),
            pane("x", None),
        ];
        assert_eq!(team_pane_ids(&team, &panes), vec!["p1", "p3"]);
    }

    #[test]
    fn settings_line_reads_like_the_row() {
        let mut a = agent("t1", "A", None);
        assert_eq!(settings_line(&a), "default");
        a.model = Some("opus".into());
        a.effort = Some(ChatEffort::High);
        a.chat_mode = Some(ChatMode::Plan);
        assert_eq!(settings_line(&a), "opus · high · plan");
    }

    #[test]
    fn a_pane_with_no_status_yet_is_starting() {
        use super::state_word;
        assert_eq!(state_word(None), "working");
        assert_eq!(state_word(Some("starting")), "working");
        assert_eq!(state_word(Some("background")), "working");
        assert_eq!(state_word(Some("approval")), "needs you");
        assert_eq!(state_word(Some("idle")), "idle");
        assert_eq!(state_word(Some("exited")), "idle");
    }
}

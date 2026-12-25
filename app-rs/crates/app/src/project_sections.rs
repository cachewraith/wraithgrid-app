//! The project page's sections below the team (`ProjectActionsSection.tsx`, `McpView.tsx`'s
//! `ProjectMcpSection`, `WorktreeSetupSection.tsx`, `CliSessionsSection.tsx`): the project's
//! actions (named commands run in a new terminal in its folder), the MCP servers only it uses
//! (claude's project scope), what a new worktree gets (files copied, a command run, a PORT
//! base), and the sessions its accounts' CLIs keep for its folders that are no chat here yet.
//! Saving and running go to the window (`SectionEvent`); listing runs here, in the background.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use wraithgrid_i18n::{mark, t, tn, tr};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

mod memory;
pub use memory::MemorySection;

use crate::a11y::A11y as _;
use crate::page::{btn, field, icon_btn, labeled, line, pal, tight_head, z, Btn, PageWidth, Tight};
use wraithgrid_chat::cli_sessions::{
    merge_sessions, CliAccount, CliSession, ProjectFolder, SessionCache, SessionCli,
};
use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::config::{
    valid_copy_pattern, Account, Config, ProjectAction, Workspace, WorktreeSetup,
};
use wraithgrid_core::ids::new_id;
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_mods::mods::{ClaudeCli, ClaudeRunner as _, RunOptions};
use wraithgrid_mods::{McpDeps, McpManager, McpServer};

/// `PROJECT_ACTIONS_MAX`, `PROJECT_ACTION_NAME_MAX`, `PROJECT_ACTION_COMMAND_MAX`.
const ACTIONS_MAX: usize = 20;
const ACTION_NAME_MAX: usize = 40;
const ACTION_COMMAND_MAX: usize = 2000;
/// `PORT_BASE_MAX`.
const PORT_BASE_MAX: i64 = 65000;
/// A project's folders looked in for CLI sessions: its own, its worktrees', its chats'.
const FOLDERS_MAX: usize = 32;
const REMOTE: &str = mark!("Only on this computer for now");

/// What the sections ask of the window.
pub enum SectionEvent {
    /// Add or replace an action: (project, action).
    SaveAction(String, ProjectAction),
    /// (project, action id)
    RemoveAction(String, String),
    /// Runs it in a new terminal: (project, action id).
    RunAction(String, String),
    SetWorktreeSetup(String, WorktreeSetup),
    /// Opens a CLI's session as a chat that resumes it: (project, row).
    OpenCliSession(String, CliSession),
}

fn workspace<'a>(config: &'a Config, id: &str) -> Option<&'a Workspace> {
    config.workspaces.iter().find(|w| w.id == id)
}

/// `cleanAction`: trimmed and cut to the limits; None when the name or command is blank.
pub fn clean_action(a: &ProjectAction) -> Option<ProjectAction> {
    let cut = |s: &str, max: usize| s.trim().chars().take(max).collect::<String>();
    let name = cut(&a.name, ACTION_NAME_MAX).trim().to_string();
    let command = cut(&a.command, ACTION_COMMAND_MAX).trim().to_string();
    if name.is_empty() || command.is_empty() {
        return None;
    }
    Some(ProjectAction {
        id: a.id.clone(),
        name,
        command,
        icon: a.icon.chars().take(64).collect(),
    })
}

/// `upsertAction`: adds it (at the end, while under the limit) or replaces the one with its id.
pub fn upsert_action(list: &mut Vec<ProjectAction>, a: &ProjectAction) {
    let Some(clean) = clean_action(a) else { return };
    match list.iter().position(|x| x.id == a.id) {
        Some(at) => list[at] = clean,
        None if list.len() < ACTIONS_MAX => list.push(clean),
        None => {}
    }
}

/// `actionInput`: what a terminal is sent to run it, the command and Enter.
pub fn action_input(command: &str) -> String {
    format!(
        "{}\r",
        command.replace("\r\n", "\n").replace('\r', "\n").trim()
    )
}

// ---- Actions --------------------------------------------------------------------------------

struct ActionForm {
    id: String,
    new: bool,
    name: Entity<InputState>,
    command: Entity<InputState>,
}

pub struct ActionsSection {
    config: Config,
    ws_id: String,
    form: Option<ActionForm>,
    tight: Tight,
}

impl EventEmitter<SectionEvent> for ActionsSection {}

impl ActionsSection {
    pub fn new(config: Config, ws_id: String, tight: Tight) -> Self {
        ActionsSection {
            config,
            ws_id,
            form: None,
            tight,
        }
    }

    pub fn set_data(&mut self, config: Config, cx: &mut Context<Self>) {
        self.config = config;
        cx.notify();
    }

    fn edit(&mut self, a: ProjectAction, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Dev server"))
                .default_value(a.name.clone())
        });
        let command = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("bun run dev")
                .default_value(a.command.clone())
        });
        for input in [&name, &command] {
            cx.subscribe(input, |this, _, e: &InputEvent, cx| match e {
                InputEvent::PressEnter { .. } => this.save(cx),
                _ => cx.notify(),
            })
            .detach();
        }
        name.update(cx, |i, cx| i.focus(window, cx));
        self.form = Some(ActionForm {
            id: a.id,
            new,
            name,
            command,
        });
        cx.notify();
    }

    fn ready(&self, cx: &App) -> Option<ProjectAction> {
        let f = self.form.as_ref()?;
        clean_action(&ProjectAction {
            id: f.id.clone(),
            name: f.name.read(cx).value().to_string(),
            command: f.command.read(cx).value().to_string(),
            icon: String::new(),
        })
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.ready(cx) {
            self.form = None;
            cx.emit(SectionEvent::SaveAction(self.ws_id.clone(), a));
            cx.notify();
        }
    }

    fn form_view(&self, f: &ActionForm, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        let ok = self.ready(cx).is_some();
        let (ws, id) = (self.ws_id.clone(), f.id.clone());
        // `.pa-edit`: on `--sel`, as the row it edits.
        div()
            .id(SharedString::from(format!("pa-edit-{}", f.id)))
            .role(Role::Group)
            .aria_label(if f.new {
                t!("New action")
            } else {
                t!("Edit action")
            })
            .px(z(10.))
            .pt(z(16.))
            .pb(z(18.))
            .bg(cx.theme().list_active)
            .border_b_1()
            .border_color(p.hair)
            .flex()
            .flex_col()
            .gap(z(14.))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.form = None;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .when(self.tight.get(), |d| d.flex_col())
                    .gap(z(16.))
                    .child(cell(0.6, self.tight.get()).child(labeled(
                        t!("Name"),
                        None,
                        field(&f.name, false, false, cx),
                        cx,
                    )))
                    .child(cell(1.4, self.tight.get()).child(labeled(
                        t!("Command"),
                        Some(t!("runs in the project folder").into()),
                        field(&f.command, true, false, cx),
                        cx,
                    ))),
            )
            .child(
                div()
                    .flex()
                    .gap(z(8.))
                    .when(!f.new, |d| {
                        d.child(
                            btn("pa-del", t!("Delete"), None, Btn::Ghost, false, true, cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.form = None;
                                    cx.emit(SectionEvent::RemoveAction(ws.clone(), id.clone()));
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        btn("pa-cancel", t!("Cancel"), None, Btn::Ghost, false, true, cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.form = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        btn("pa-save", t!("Save"), None, Btn::Plain, false, ok, cx).when(ok, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                        }),
                    ),
            )
            .into_any_element()
    }
}

/// A form's field: `n` shares of the row, or the whole of it when `tight`.
fn cell(n: f32, tight: bool) -> Div {
    if tight {
        div().w_full()
    } else {
        grow(n)
    }
}

/// A flex child that takes `n` shares of the row (`minmax(0, n fr)`).
fn grow(n: f32) -> Div {
    let mut d = div().min_w(px(0.)).flex_basis(relative(0.));
    d.style().flex_grow = Some(n);
    d.style().flex_shrink = Some(1.);
    d
}

/// `.team-add`: a quiet row that adds one more.
fn add_row(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    let p = pal(cx);
    div()
        .id(id)
        .a11y_button(label)
        .h(z(36.))
        .flex()
        .items_center()
        .gap(z(8.))
        .cursor_pointer()
        .text_size(z(13.))
        .text_color(p.fa)
        .hover(move |s| s.text_color(p.tx))
        .children(crate::icons::named("Plus", z(14.), p.fa))
        .child(label)
}

impl Render for ActionsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        let Some(ws) = workspace(&self.config, &self.ws_id).cloned() else {
            return div().id("pa");
        };
        let n = ws.actions.len();
        let tight = self.tight.get();
        let editing = self.form.as_ref().map(|f| f.id.clone());
        // `.pa-row:hover` in `--hover`, `.pa-row.sel` in `--sel`.
        let sel_bg = cx.theme().list_active;
        let mut rows: Vec<AnyElement> = vec![];
        for a in &ws.actions {
            let sel = editing.as_deref() == Some(a.id.as_str());
            let (run_ws, run_id, edit) = (ws.id.clone(), a.id.clone(), a.clone());
            let command_tip = a.command.clone();
            let name = div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(a.name.clone());
            // The whole command in its tooltip.
            let command = div()
                .id(SharedString::from(format!("pa-cmd-{}", a.id)))
                .truncate()
                .font_family(crate::fonts::mono())
                .text_size(z(12.))
                .text_color(p.fa)
                .tooltip(move |window, cx| {
                    crate::tooltip::tip(command_tip.clone()).build(window, cx)
                })
                .child(a.command.clone());
            let row = div().id(SharedString::from(format!("pa-row-{}", a.id)));
            rows.push(
                line(row, if tight { 48. } else { 40. }, cx)
                    .when(sel, |d| d.bg(sel_bg))
                    .map(|d| {
                        if tight {
                            return d.child(grow(1.).py(z(6.)).child(name).child(command));
                        }
                        d.child(grow(0.6).min_w(z(90.)).child(name))
                            .child(grow(1.4).child(command))
                    })
                    .child(
                        btn(
                            SharedString::from(format!("pa-run-{}", a.id)),
                            t!("Run"),
                            Some("Play"),
                            Btn::Ghost,
                            true,
                            true,
                            cx,
                        )
                        .aria_label(t!("Run {name}", name = a.name))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SectionEvent::RunAction(run_ws.clone(), run_id.clone()))
                        })),
                    )
                    .child(
                        icon_btn(
                            SharedString::from(format!("pa-edit-btn-{}", a.id)),
                            t!("Edit {name}", name = a.name),
                            "Rename",
                            cx,
                        )
                        .tooltip(|window, cx| crate::tooltip::tip(t!("Edit")).build(window, cx))
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.edit(edit.clone(), false, window, cx),
                        )),
                    )
                    .into_any_element(),
            );
            if let Some(f) = self.form.as_ref().filter(|f| f.id == a.id) {
                rows.push(self.form_view(f, cx));
            }
        }
        let new_form = self
            .form
            .as_ref()
            .filter(|f| f.new)
            .map(|f| self.form_view(f, cx));
        let add = (new_form.is_none() && n < ACTIONS_MAX).then(|| {
            add_row("pa-add", t!("Add action"), cx).on_click(cx.listener(|this, _, window, cx| {
                let a = ProjectAction {
                    id: new_id("act"),
                    name: String::new(),
                    command: String::new(),
                    icon: String::new(),
                };
                this.edit(a, true, window, cx)
            }))
        });
        let note = if n > 0 {
            t!("{n} saved · also in the top bar and search", n = n)
        } else {
            t!("Commands you run often, each in a new terminal in this folder").into()
        };
        div()
            .id("pa")
            .role(Role::Group)
            .aria_label(t!("Actions"))
            .flex()
            .flex_col()
            .child(tight_head(t!("Actions"), Some(note), None, tight, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .children(new_form)
                    .children(add),
            )
    }
}

// ---- New worktrees --------------------------------------------------------------------------

/// `parsePatterns`: comma- or line-separated, trimmed, none empty.
pub fn parse_patterns(text: &str) -> Vec<String> {
    text.split([',', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

/// What the form would save, whether it differs from `setup`, the first pattern that can't
/// be copied, and whether the port is valid.
pub fn worktree_next(
    setup: &WorktreeSetup,
    copy: &str,
    command: &str,
    base: &str,
) -> (WorktreeSetup, bool, Option<String>, bool) {
    let patterns = parse_patterns(copy);
    let bad = patterns.iter().find(|p| !valid_copy_pattern(p)).cloned();
    let port = base.parse::<i64>().ok();
    let port_ok = port.is_some_and(|p| (0..=PORT_BASE_MAX).contains(&p));
    let next = WorktreeSetup {
        copy: patterns
            .into_iter()
            .filter(|p| valid_copy_pattern(p))
            .collect(),
        // Untouched (empty) while a suggestion stands: keep following the lockfile.
        command: if setup.command.is_none() && command.trim().is_empty() {
            None
        } else {
            Some(command.trim().to_string())
        },
        base_port: if port_ok {
            port.unwrap_or(setup.base_port)
        } else {
            setup.base_port
        },
    };
    let changed = next.copy.join(", ") != setup.copy.join(", ")
        || next.command != setup.command
        || next.base_port != setup.base_port;
    (next, changed, bad, port_ok)
}

/// The hint under the form.
pub fn worktree_hint(bad: Option<&str>, port_ok: bool, port: i64) -> String {
    match bad {
        Some(b) => t!(
            "“{b}” can’t be copied: use a path inside the project.",
            b = b
        ),
        None if port_ok && port > 0 => t!(
            "Worktree 1 runs on PORT {port}, worktree 2 on {port2}… (Preview too). 0: no PORT.",
            port = port + 1,
            port2 = port + 2
        ),
        None => t!("No PORT is set.").into(),
    }
}

pub struct WorktreeSection {
    config: Config,
    ws_id: String,
    copy: Entity<InputState>,
    command: Entity<InputState>,
    base: Entity<InputState>,
    suggested: Option<String>,
    /// The page's width (`@container main`): at 760px or less the fields stack.
    width: PageWidth,
    tight: Tight,
}

impl EventEmitter<SectionEvent> for WorktreeSection {}

impl WorktreeSection {
    pub fn new(config: Config, ws_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let setup = workspace(&config, &ws_id)
            .map(|w| w.worktree_setup.clone())
            .unwrap_or_default();
        let copy = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(".env*")
                .default_value(setup.copy.join(", "))
        });
        let command = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("bun install")
                .default_value(setup.command.clone().unwrap_or_default())
        });
        let base =
            cx.new(|cx| InputState::new(window, cx).default_value(setup.base_port.to_string()));
        for input in [&copy, &command, &base] {
            cx.subscribe(input, |this, _, e: &InputEvent, cx| match e {
                InputEvent::PressEnter { .. } => this.save(cx),
                _ => cx.notify(),
            })
            .detach();
        }
        // The port takes digits only.
        cx.subscribe_in(&base, window, |_, input, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::Change) {
                let v = input.read(cx).value().to_string();
                let digits: String = v.chars().filter(char::is_ascii_digit).collect();
                if digits != v {
                    input.update(cx, |i, cx| i.set_value(digits, window, cx));
                }
            }
        })
        .detach();
        // `git:setupSuggest`: what the lockfile says to run.
        let folder = workspace(&config, &ws_id).and_then(Workspace::project_folder);
        if let Some(folder) = folder {
            let command = command.clone();
            cx.spawn_in(window, async move |this, cx| {
                let dir = resolve_user_path(&folder, &home_dir());
                let got = cx
                    .background_spawn(async move {
                        wraithgrid_git::suggest_setup_command(&wraithgrid_git::top_level_names(
                            &dir,
                        ))
                    })
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(s) = got.clone() {
                        command.update(cx, |i, cx| i.set_placeholder(s, window, cx));
                    }
                    this.suggested = got;
                    cx.notify();
                });
            })
            .detach();
        }
        WorktreeSection {
            config,
            ws_id,
            copy,
            command,
            base,
            suggested: None,
            width: PageWidth::default(),
            tight: Tight::default(),
        }
    }

    /// The page it is drawn on measures its width (`.wts-form` at ≤760px is one column).
    pub fn with_width(mut self, width: PageWidth, tight: Tight) -> Self {
        self.width = width;
        self.tight = tight;
        self
    }

    pub fn set_data(&mut self, config: Config, cx: &mut Context<Self>) {
        self.config = config;
        cx.notify();
    }

    fn setup(&self) -> WorktreeSetup {
        workspace(&self.config, &self.ws_id)
            .map(|w| w.worktree_setup.clone())
            .unwrap_or_default()
    }

    fn next(&self, cx: &App) -> (WorktreeSetup, bool, Option<String>, bool) {
        worktree_next(
            &self.setup(),
            &self.copy.read(cx).value(),
            &self.command.read(cx).value(),
            &self.base.read(cx).value(),
        )
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (next, changed, bad, port_ok) = self.next(cx);
        if changed && bad.is_none() && port_ok {
            cx.emit(SectionEvent::SetWorktreeSetup(self.ws_id.clone(), next));
        }
    }
}

impl Render for WorktreeSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        let setup = self.setup();
        let (next, changed, bad, port_ok) = self.next(cx);
        let typed = self.command.read(cx).value().trim().to_string();
        let then_note = if setup.command.is_none() && typed.is_empty() {
            if self.suggested.is_some() {
                t!("suggested from the lockfile")
            } else {
                t!("nothing found to install")
            }
        } else if !typed.is_empty() {
            t!("your command")
        } else {
            t!("nothing")
        };
        let can_save = changed && bad.is_none() && port_ok;
        let hint = worktree_hint(bad.as_deref(), port_ok, next.base_port);
        let ws_id = self.ws_id.clone();
        // `@container main (max-width: 760px)`: the three fields in one column.
        let narrow = self.tight.get() || self.width.get() <= 760.;
        let col = |d: Div, grow_by: f32| {
            if narrow {
                d.w_full()
            } else {
                grow(grow_by).child(d)
            }
        };
        div()
            .id("wts")
            .role(Role::Group)
            .aria_label(t!("Worktree setup"))
            .flex()
            .flex_col()
            .child(tight_head(
                t!("New worktrees"),
                Some(
                    t!("Set up each branch folder Wraithgrid makes, before its agent starts")
                        .into(),
                ),
                None,
                self.tight.get(),
                cx,
            ))
            .child(
                div()
                    .pt(z(14.))
                    .pb(z(12.))
                    .border_b_1()
                    .border_color(p.hair)
                    .flex()
                    .flex_col()
                    .gap(z(12.))
                    .child(
                        div()
                            .flex()
                            .when(narrow, |d| d.flex_col().gap(z(12.)))
                            .when(!narrow, |d| d.gap(z(14.)))
                            .child(col(
                                div().child(labeled(
                                    t!("Copy from the project"),
                                    Some(t!("uncommitted files, e.g. .env*").into()),
                                    field(&self.copy, true, bad.is_some(), cx),
                                    cx,
                                )),
                                1.,
                            ))
                            .child(col(
                                div().child(labeled(
                                    t!("Then run"),
                                    Some(then_note.into()),
                                    field(&self.command, true, false, cx),
                                    cx,
                                )),
                                1.2,
                            ))
                            .child(
                                div()
                                    .when(narrow, |d| d.w_full())
                                    .when(!narrow, |d| d.w(z(120.)).flex_none())
                                    .child(labeled(
                                        t!("PORT base"),
                                        Some("+n".into()),
                                        field(&self.base, true, !port_ok, cx),
                                        cx,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(z(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(z(12.))
                                    .text_color(if bad.is_some() { p.warn } else { p.fa })
                                    .child(hint),
                            )
                            .when(setup.command.is_some(), |d| {
                                let next = next.clone();
                                d.child(
                                    btn(
                                        "wts-suggest",
                                        t!("Use the suggestion"),
                                        None,
                                        Btn::Ghost,
                                        false,
                                        true,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.command
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            cx.emit(SectionEvent::SetWorktreeSetup(
                                                ws_id.clone(),
                                                WorktreeSetup {
                                                    command: None,
                                                    ..next.clone()
                                                },
                                            ));
                                        },
                                    )),
                                )
                            })
                            .child(
                                btn(
                                    "wts-save",
                                    t!("Save"),
                                    None,
                                    Btn::Plain,
                                    false,
                                    can_save,
                                    cx,
                                )
                                .when(can_save, |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                                }),
                            ),
                    ),
            )
    }
}

// ---- MCP servers ----------------------------------------------------------------------------

/// One manager for the window: it remembers what each project listed, for removing.
fn manager() -> Arc<McpManager> {
    static M: OnceLock<Arc<McpManager>> = OnceLock::new();
    M.get_or_init(|| Arc::new(McpManager::new(home_dir())))
        .clone()
}

/// An agent CLI's binary: claude from Settings or PATH; the others from Settings' override,
/// else the first on PATH.
fn cli_binary(
    config: &Config,
    env: &std::collections::BTreeMap<String, String>,
    cli: &str,
) -> Option<PathBuf> {
    let cli = AgentCli::parse(cli)?;
    if cli == AgentCli::Claude {
        return crate::mods_glue::claude_binary(config, env);
    }
    let home = home_dir();
    config
        .settings
        .cli_paths
        .iter()
        .find(|(c, p)| *c == cli && !p.trim().is_empty())
        .map(|(_, p)| resolve_user_path(p.trim(), &home))
        .or_else(|| {
            wraithgrid_core::platform::find_on_path(
                cli.spec().bin,
                |k| env.get(k).cloned(),
                wraithgrid_core::pane_env::Os::current(),
            )
        })
}

/// The MCP manager's needs, from the config (`with_deps`).
fn with_deps<R>(config: &Config, f: impl FnOnce(&McpDeps<'_>) -> R) -> R {
    let base = crate::runtime::spawn_env_now();
    let clis: Vec<(&str, Option<ClaudeCli>)> = wraithgrid_mods::mcp::MCP_CLIS
        .iter()
        .map(|c| (*c, cli_binary(config, &base, c).map(ClaudeCli::new)))
        .collect();
    let run = |cli: &str, args: &[String], opts: &RunOptions<'_>| match clis
        .iter()
        .find(|(c, _)| *c == cli)
    {
        Some((_, Some(bin))) => bin.run(args, opts),
        _ => Err(t!(
            "{cli} was not found on PATH. Set its path in Settings.",
            cli = cli
        )),
    };
    let accounts = crate::mods_glue::accounts(config);
    let env_for = |a: &wraithgrid_mods::Account| crate::mods_glue::env_for(config, &base, a);
    let log = |m: &str| eprintln!("wraithgrid: {m}");
    let secs = wraithgrid_core::prefs::number(&config.settings.prefs, "mcpTimeout");
    f(&McpDeps {
        accounts: &accounts,
        run: &run,
        env_for: &env_for,
        log: &log,
        list_timeout: Duration::from_secs(secs.unsigned_abs()),
    })
}

/// The project's folder for claude's project scope, and its preferred account.
fn mcp_project_dir(ws: &Workspace) -> Result<(PathBuf, Option<String>), String> {
    if ws.machine_id.is_some() {
        return Err(
            t!("MCP servers of a project on another machine are not managed here yet.").into(),
        );
    }
    let mut folder = ws.folder.trim().to_string();
    if folder.is_empty() {
        let mut cwds: Vec<&str> = ws
            .panes
            .iter()
            .chain(ws.history.iter().map(|h| &h.pane))
            .map(|p| p.cwd.as_str())
            .collect();
        cwds.sort_unstable();
        cwds.dedup();
        if let [one] = cwds[..] {
            folder = one.to_string();
        }
    }
    if folder.is_empty() {
        return Err(t!("This project has no folder yet.").into());
    }
    let dir = resolve_user_path(&folder, &home_dir());
    match std::fs::metadata(&dir) {
        Ok(m) if m.is_dir() => Ok((dir, ws.account_id.clone())),
        _ => Err(t!("Project folder not found: {folder}", folder = folder)),
    }
}

/// `mcp:project` / `mcp:projectAdd` / `mcp:projectRemove`, run off the window's thread.
enum McpJob {
    List,
    Add(Box<wraithgrid_mods::NewServer>),
    Remove(String),
}

fn mcp_run(config: &Config, ws_id: &str, job: McpJob) -> Result<Vec<McpServer>, String> {
    let ws = workspace(config, ws_id).ok_or(t!("That project is no longer here."))?;
    let (dir, preferred) = mcp_project_dir(ws)?;
    let m = manager();
    with_deps(config, |d| {
        let acc = wraithgrid_mods::mcp_manager::project_account(d.accounts, preferred.as_deref())
            .ok_or(t!("No claude account yet."))?;
        match job {
            McpJob::Add(server) => m.add_project(d, &server, &acc.id, &dir)?,
            McpJob::Remove(name) => m.remove_project(d, &dir, &name)?,
            McpJob::List => {}
        }
        m.project(d, &acc.id, &dir)
    })
}

/// The add form: a name, and a command (with its arguments) or a URL.
struct McpForm {
    name: Entity<InputState>,
    target: Entity<InputState>,
}

/// `NewServer` from the form: a URL is an http server; anything else a command to run.
pub fn new_server(name: &str, target: &str) -> Result<wraithgrid_mods::NewServer, String> {
    let target = target.trim();
    let json = if target.starts_with("http://") || target.starts_with("https://") {
        serde_json::json!({ "name": name.trim(), "transport": "http", "url": target })
    } else {
        let mut words = target.split_whitespace().map(String::from);
        let command = words.next().unwrap_or_default();
        let args: Vec<String> = words.collect();
        serde_json::json!({ "name": name.trim(), "transport": "stdio", "command": command, "args": args })
    };
    wraithgrid_mods::NewServer::from_json(&json)
}

pub struct McpSection {
    config: Config,
    ws_id: String,
    res: Option<Result<Vec<McpServer>, String>>,
    busy: Option<String>,
    error: Option<String>,
    form: Option<McpForm>,
    asked: bool,
    tight: Tight,
}

impl EventEmitter<SectionEvent> for McpSection {}

impl McpSection {
    pub fn new(config: Config, ws_id: String, tight: Tight, cx: &mut Context<Self>) -> Self {
        let mut s = McpSection {
            config,
            ws_id,
            res: None,
            busy: None,
            error: None,
            form: None,
            asked: false,
            tight,
        };
        s.ask(McpJob::List, cx);
        s
    }

    pub fn set_data(&mut self, config: Config, cx: &mut Context<Self>) {
        self.config = config;
        cx.notify();
    }

    fn has_claude(&self) -> bool {
        self.config
            .accounts
            .iter()
            .any(|a| a.cli == AgentCli::Claude)
    }

    fn ask(&mut self, job: McpJob, cx: &mut Context<Self>) {
        if !self.has_claude() {
            return;
        }
        self.asked = true;
        let (config, ws_id) = (self.config.clone(), self.ws_id.clone());
        let change = !matches!(job, McpJob::List);
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { mcp_run(&config, &ws_id, job) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match (&r, change) {
                    (Err(e), true) => this.error = Some(e.clone()),
                    _ => {
                        this.error = None;
                        this.res = Some(r);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("github"));
        let target = cx.new(|cx| {
            InputState::new(window, cx).placeholder("npx -y @modelcontextprotocol/server-github")
        });
        for input in [&name, &target] {
            cx.subscribe(input, |this, _, e: &InputEvent, cx| match e {
                InputEvent::PressEnter { .. } => this.add(cx),
                _ => cx.notify(),
            })
            .detach();
        }
        name.update(cx, |i, cx| i.focus(window, cx));
        self.form = Some(McpForm { name, target });
        cx.notify();
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.form.as_ref() else { return };
        match new_server(&f.name.read(cx).value(), &f.target.read(cx).value()) {
            Ok(server) => {
                self.form = None;
                self.busy = Some(server.name.clone());
                self.ask(McpJob::Add(Box::new(server)), cx);
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }
}

impl Render for McpSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        if !self.has_claude() {
            return div().id("mcp-proj");
        }
        if !self.asked {
            self.ask(McpJob::List, cx);
        }
        let servers: Vec<McpServer> = match &self.res {
            Some(Ok(s)) => s.clone(),
            _ => vec![],
        };
        let note = match &self.res {
            None => t!("Asking claude…").to_string(),
            Some(Err(e)) => e.clone(),
            Some(Ok(_)) if !servers.is_empty() => {
                t!("{servers} in this project", servers = servers.len())
            }
            Some(Ok(_)) => t!("Servers only this project uses").into(),
        };
        let ready = matches!(self.res, Some(Ok(_))) && self.form.is_none();
        let tight = self.tight.get();
        let add = btn(
            "mcp-add",
            t!("Add server"),
            Some("Plus"),
            Btn::Ghost,
            true,
            ready,
            cx,
        )
        .when(ready, |d| {
            d.on_click(cx.listener(|this, _, window, cx| this.open_form(window, cx)))
        })
        .into_any_element();
        let rows = servers.iter().map(|s| {
            let name = s.name.clone();
            let busy = self.busy.is_some();
            let status = s.status.clone().unwrap_or_default();
            let tone = match status.as_str() {
                "connected" => p.ok,
                "failed" => p.err,
                "needs-auth" => p.warn,
                _ => p.fa,
            };
            let about = div()
                .truncate()
                .font_family(crate::fonts::mono())
                .text_size(z(12.))
                .text_color(p.fa)
                .child(s.target.clone());
            let title = div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(s.name.clone());
            let row = div()
                .id(SharedString::from(format!("mcp-p-{}", s.name)))
                .role(Role::ListItem)
                .aria_label(s.name.clone());
            line(row, if tight { 48. } else { 40. }, cx)
                .map(|d| {
                    if tight {
                        return d.child(grow(1.).py(z(6.)).child(title).child(about));
                    }
                    d.child(title.w(z(130.)).flex_none())
                        .child(
                            div()
                                .flex_none()
                                .text_size(z(12.))
                                .text_color(p.fa)
                                .child(s.transport.clone()),
                        )
                        .child(grow(1.).child(about))
                })
                .when(!status.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(z(12.))
                            .text_color(tone)
                            .child(status.clone()),
                    )
                })
                .when(s.removable, |d| {
                    let label = if self.busy.as_deref() == Some(s.name.as_str()) {
                        t!("Removing…")
                    } else {
                        t!("Remove")
                    };
                    d.child(
                        btn(
                            SharedString::from(format!("mcp-rm-{}", s.name)),
                            label,
                            None,
                            Btn::Ghost,
                            true,
                            !busy,
                            cx,
                        )
                        .aria_label(t!("Remove {name} from the project", name = s.name))
                        .when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.busy = Some(name.clone());
                                this.ask(McpJob::Remove(name.clone()), cx);
                                cx.notify();
                            }))
                        }),
                    )
                })
        });
        let form = self.form.as_ref().map(|f| {
            div()
                .id("mcp-form")
                .role(Role::Group)
                .aria_label(t!("New MCP server"))
                .px(z(10.))
                .pt(z(16.))
                .pb(z(18.))
                .border_t_1()
                .border_b_1()
                .border_color(p.hair)
                .flex()
                .flex_col()
                .gap(z(14.))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.form = None;
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .when(self.tight.get(), |d| d.flex_col())
                        .gap(z(16.))
                        .child(cell(0.6, self.tight.get()).child(labeled(
                            t!("Name"),
                            None,
                            field(&f.name, false, false, cx),
                            cx,
                        )))
                        .child(cell(1.4, self.tight.get()).child(labeled(
                            t!("Command or URL"),
                            Some(t!("runs in the project folder").into()),
                            field(&f.target, true, false, cx),
                            cx,
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .gap(z(8.))
                        .child(div().flex_1())
                        .child(
                            btn(
                                "mcp-cancel",
                                t!("Cancel"),
                                None,
                                Btn::Ghost,
                                false,
                                true,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.form = None;
                                this.error = None;
                                cx.notify();
                            })),
                        )
                        .child(
                            btn("mcp-save", t!("Add"), None, Btn::Plain, false, true, cx)
                                .on_click(cx.listener(|this, _, _, cx| this.add(cx))),
                        ),
                )
        });
        div()
            .id("mcp-proj")
            .role(Role::Group)
            .aria_label(t!("Project MCP servers"))
            .flex()
            .flex_col()
            .child(tight_head(
                t!("MCP servers"),
                Some(note),
                Some(add),
                tight,
                cx,
            ))
            .when(!servers.is_empty(), |d| {
                d.child(div().flex().flex_col().children(rows))
            })
            .children(form)
            .when_some(self.error.clone(), |d, e| {
                d.child(div().mt(z(6.)).text_size(z(13.)).text_color(p.err).child(e))
            })
    }
}

// ---- Sessions from claude and codex ---------------------------------------------------------

fn cache() -> &'static SessionCache {
    static C: OnceLock<SessionCache> = OnceLock::new();
    C.get_or_init(SessionCache::new)
}

/// The project's folder, its worktrees' and its chats' folders, open or closed.
pub fn project_folders(ws: &Workspace, home: &Path) -> Vec<ProjectFolder> {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    std::iter::once(ws.folder.as_str())
        .chain(ws.worktree_ports.iter().map(|w| w.dir.as_str()))
        .chain(ws.panes.iter().map(|p| p.cwd.as_str()))
        .chain(ws.history.iter().map(|h| h.pane.cwd.as_str()))
        .filter(|c| !c.trim().is_empty())
        .filter_map(|c| {
            let path = resolve_user_path(c, home);
            seen.insert(path.clone()).then(|| ProjectFolder {
                configured: c.to_string(),
                path,
            })
        })
        .take(FOLDERS_MAX)
        .collect()
}

/// An account whose CLI keeps sessions that can be read: claude and codex.
pub fn cli_account(a: &Account, home: &Path) -> Option<CliAccount> {
    let cli = match a.cli {
        AgentCli::Claude => SessionCli::Claude,
        AgentCli::Codex => SessionCli::Codex,
        _ => return None,
    };
    Some(CliAccount {
        id: a.id.clone(),
        cli,
        dir: resolve_user_path(&a.config_dir, home),
    })
}

/// Every claude and codex account, the project's own first.
fn cli_accounts(cfg: &Config, ws: &Workspace, home: &Path) -> Vec<CliAccount> {
    let mut list: Vec<&Account> = cfg.accounts.iter().collect();
    list.sort_by_key(|a| Some(&a.id) != ws.account_id.as_ref());
    list.into_iter()
        .filter_map(|a| cli_account(a, home))
        .collect()
}

/// Session ids that already are a chat, open or in History, in any project.
pub fn known_ids(cfg: &Config) -> HashSet<String> {
    cfg.workspaces
        .iter()
        .flat_map(|w| w.panes.iter().chain(w.history.iter().map(|h| &h.pane)))
        .filter_map(|p| p.chat_session_id.clone())
        .collect()
}

/// `agoWords`: "just now", "5 minutes ago", "1 hour ago", "a year ago".
pub fn ago_words(then: i64, now: i64) -> String {
    let s = ((now - then) / 1000).max(0);
    let n = |size: i64| s / size;
    match s {
        31_536_000.. => tn!(n(31_536_000), "{n} year ago", "{n} years ago"),
        2_592_000.. => tn!(n(2_592_000), "{n} month ago", "{n} months ago"),
        604_800.. => tn!(n(604_800), "{n} week ago", "{n} weeks ago"),
        86_400.. => tn!(n(86_400), "{n} day ago", "{n} days ago"),
        3_600.. => tn!(n(3_600), "{n} hour ago", "{n} hours ago"),
        60.. => tn!(n(60), "{n} minute ago", "{n} minutes ago"),
        _ => t!("just now").into(),
    }
}

pub struct CliSessionsSection {
    config: Config,
    ws_id: String,
    open: bool,
    res: Option<Result<Vec<CliSession>, String>>,
    opening: Option<String>,
    /// Why the last Open didn't open, shown in the note (`setError`).
    error: Option<String>,
}

impl EventEmitter<SectionEvent> for CliSessionsSection {}

impl CliSessionsSection {
    pub fn new(config: Config, ws_id: String, cx: &mut Context<Self>) -> Self {
        let s = CliSessionsSection {
            config,
            ws_id,
            open: false,
            res: None,
            opening: None,
            error: None,
        };
        s.load(cx);
        s
    }

    pub fn set_data(&mut self, config: Config, cx: &mut Context<Self>) {
        self.config = config;
        self.opening = None;
        cx.notify();
    }

    /// The window couldn't open a session: why, in the note.
    pub fn open_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.opening = None;
        self.error = Some(error);
        cx.notify();
    }

    /// The palette's "Import a session…" (`projectAnchor: 'cliSessions'`): opened. True once
    /// the CLIs answered (or there is nothing to ask), so the page can stop scrolling to it.
    pub fn reveal(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            self.open = true;
            cx.notify();
        }
        self.res.is_some() || !self.has_cli() || self.remote()
    }

    fn has_cli(&self) -> bool {
        self.config
            .accounts
            .iter()
            .any(|a| matches!(a.cli, AgentCli::Claude | AgentCli::Codex))
    }

    fn remote(&self) -> bool {
        workspace(&self.config, &self.ws_id).is_some_and(|w| w.machine_id.is_some())
    }

    /// `chat:cliSessions`.
    fn load(&self, cx: &mut Context<Self>) {
        if !self.has_cli() || self.remote() {
            return;
        }
        let Some(ws) = workspace(&self.config, &self.ws_id).cloned() else {
            return;
        };
        let home = home_dir();
        let folders = project_folders(&ws, &home);
        let accounts = cli_accounts(&self.config, &ws, &home);
        let known = known_ids(&self.config);
        cx.spawn(async move |this, cx| {
            let rows = cx
                .background_spawn(async move {
                    let per = accounts.iter().map(|a| cache().scan(a, &folders)).collect();
                    merge_sessions(per, &known)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.res = Some(Ok(rows));
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for CliSessionsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        if !self.has_cli() {
            return div().id("cli-ses");
        }
        let remote = self.remote();
        let now = wraithgrid_usage::now_ms();
        let known = known_ids(&self.config);
        let rows: Vec<CliSession> = match &self.res {
            Some(Ok(r)) => r
                .iter()
                .filter(|r| !known.contains(&r.session_id))
                .cloned()
                .collect(),
            _ => vec![],
        };
        let note = if remote {
            Some(tr(REMOTE).to_string())
        } else {
            match &self.res {
                None => Some(t!("Looking…").into()),
                Some(Err(e)) => Some(e.clone()),
                Some(Ok(_)) if self.error.is_some() => self.error.clone(),
                Some(Ok(_)) if self.open && rows.is_empty() => {
                    Some(t!("Nothing new for this project’s folders").into())
                }
                _ => None,
            }
        };
        let title = if remote || !matches!(self.res, Some(Ok(_))) {
            t!("From claude and codex").to_string()
        } else {
            t!("From claude and codex ({rows})", rows = rows.len())
        };
        let open = self.open && !remote;
        let toggle = div()
            .id("cli-tog")
            .role(Role::Button)
            .aria_label(title.clone())
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap(z(6.))
            .when(!remote, |d| d.cursor_pointer())
            .when(remote, |d| d.opacity(0.6))
            .children(crate::icons::named("Chevron", z(14.), p.fa).map(|i| {
                i.with_transformation(Transformation::rotate(radians(if open {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.
                })))
            }))
            .child(
                div()
                    .text_size(z(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.tx)
                    .child(title),
            )
            .when(!remote, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.open = !this.open;
                    cx.notify();
                }))
            });
        let list = rows.iter().map(|r| {
            let account = self
                .config
                .account(&r.account_id)
                .map_or(r.account_id.clone(), |a| a.name.clone());
            let cli = match r.cli {
                SessionCli::Claude => "claude",
                SessionCli::Codex => "codex",
            };
            let busy = self.opening.as_deref() == Some(r.session_id.as_str());
            let (ws, row, tip) = (self.ws_id.clone(), r.clone(), r.title.clone());
            let line_id = SharedString::from(format!("cli-row-{}", r.session_id));
            line(div().id(line_id), 40., cx)
                .child(
                    div()
                        .w(z(150.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(z(6.))
                        .child(crate::shell::provider_mark(cli, &account, 13., cx))
                        .child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(z(13.))
                                .text_color(p.fa)
                                .child(account.clone()),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("cli-t-{}", r.session_id)))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .tooltip(move |window, cx| {
                            crate::tooltip::tip(tip.clone()).build(window, cx)
                        })
                        .child(r.title.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(z(12.))
                        .text_color(p.fa)
                        .child(ago_words(r.modified_at, now)),
                )
                .child(
                    btn(
                        SharedString::from(format!("cli-open-{}", r.session_id)),
                        if busy { t!("Opening…") } else { t!("Open") },
                        None,
                        Btn::Ghost,
                        true,
                        !busy,
                        cx,
                    )
                    .aria_label(t!("Open {title}", title = r.title))
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.opening = Some(row.session_id.clone());
                            this.error = None;
                            cx.emit(SectionEvent::OpenCliSession(ws.clone(), row.clone()));
                            cx.notify();
                        }))
                    }),
                )
        });
        div()
            .id("cli-ses")
            .role(Role::Group)
            .aria_label(t!("Sessions from claude and codex"))
            .flex()
            .flex_col()
            .child(
                div()
                    .min_h(z(36.))
                    .border_b_1()
                    .border_color(p.hair)
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .child(toggle)
                    .when_some(note, |d, n| {
                        d.child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(z(12.))
                                .text_color(p.fa)
                                .child(n),
                        )
                    }),
            )
            .when(open && !rows.is_empty(), |d| {
                d.child(div().flex().flex_col().children(list))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn action(id: &str, name: &str, command: &str) -> ProjectAction {
        ProjectAction {
            id: id.into(),
            name: name.into(),
            command: command.into(),
            icon: String::new(),
        }
    }

    #[test]
    fn actions_are_trimmed_and_blank_ones_refused() {
        assert_eq!(clean_action(&action("a", "  ", "x")), None);
        assert_eq!(clean_action(&action("a", "Dev", " ")), None);
        let a = clean_action(&action("a", "  Dev ", " bun run dev ")).unwrap();
        assert_eq!(
            (a.name.as_str(), a.command.as_str()),
            ("Dev", "bun run dev")
        );
        let mut list = vec![];
        upsert_action(&mut list, &action("a", "Dev", "x"));
        upsert_action(&mut list, &action("a", "Dev 2", "y"));
        upsert_action(&mut list, &action("b", "", "y"));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Dev 2");
        assert_eq!(action_input(" ls\r\n "), "ls\r");
    }

    #[test]
    fn worktree_form_reads_like_the_section() {
        let setup = WorktreeSetup::default();
        let (next, changed, bad, ok) = worktree_next(&setup, ".env*", "", "3000");
        assert!(!changed && bad.is_none() && ok);
        assert_eq!(next.command, None);
        let (next, changed, _, _) =
            worktree_next(&setup, ".env*, config/local.json", "npm ci", "4000");
        assert!(changed);
        assert_eq!(next.copy, vec![".env*", "config/local.json"]);
        assert_eq!(next.command.as_deref(), Some("npm ci"));
        assert_eq!(next.base_port, 4000);
        let (_, _, bad, ok) = worktree_next(&setup, "../secret", "", "70000");
        assert_eq!(bad.as_deref(), Some("../secret"));
        assert!(!ok);
        assert_eq!(
            worktree_hint(None, true, 3000),
            "Worktree 1 runs on PORT 3001, worktree 2 on 3002… (Preview too). 0: no PORT."
        );
        assert_eq!(worktree_hint(None, true, 0), "No PORT is set.");
    }

    #[test]
    fn mcp_servers_from_the_form() {
        let s = new_server("gh", "npx -y server-github").unwrap();
        assert_eq!((s.transport.as_str(), s.command.as_str()), ("stdio", "npx"));
        assert_eq!(s.args, vec!["-y", "server-github"]);
        let s = new_server("docs", "https://example.com/mcp").unwrap();
        assert_eq!(s.transport, "http");
        assert!(new_server("bad name!", "x").is_err());
    }

    #[test]
    fn ago_in_words() {
        let m = 60_000;
        assert_eq!(ago_words(0, 30_000), "just now");
        assert_eq!(ago_words(0, 5 * m), "5 minutes ago");
        assert_eq!(ago_words(0, 60 * m), "1 hour ago");
        assert_eq!(ago_words(0, 2 * 1440 * m), "2 days ago");
    }
}

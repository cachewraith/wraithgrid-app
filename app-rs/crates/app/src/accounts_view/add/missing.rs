//! Add account when the picked CLI is not there (#270): it is looked for before any account is
//! made, the provider list says which are missing, and this step says how to get one. The
//! install command is only shown and copied, never run.

use std::collections::HashMap;
use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::cli_install::{
    check_program, cli_problem, cli_state, install_command, set_path_of, CliState,
};
use wraithgrid_core::config::Config;
use wraithgrid_core::pane_env::Os;
use wraithgrid_core::paths::home_dir;

use super::{AccountsEvent, AccountsView, Step};
use crate::a11y::A11y as _;
use crate::settings::screen::{self as ui, button, dialog_body, dialog_foot, mu, z, Btn};

/// Where the dialog goes on to once the CLI is there.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Then {
    #[default]
    Provider,
    Method,
}

#[derive(Default)]
pub(super) struct CliCheck {
    /// What the last look found.
    states: HashMap<AgentCli, CliState>,
    then: Then,
    running: bool,
    /// The last look was "Check again" and still found nothing.
    rechecked: bool,
    copied: bool,
    /// "Add anyway": the account is for an SSH machine, so nothing here can sign it in.
    pub(super) anyway: bool,
    /// Why the program just picked was not taken.
    pick_error: Option<String>,
    pick: Option<Task<()>>,
    task: Option<Task<()>>,
    marks: Option<Task<()>>,
}

/// Blocks on the login shell's PATH: for background threads.
fn look(cli: AgentCli, set_path: &str) -> CliState {
    let env = crate::runtime::spawn_env();
    cli_state(
        cli,
        set_path,
        |k| env.get(k).cloned(),
        Os::current(),
        &home_dir(),
    )
}

/// Why a sign-in could not start: the same words as everywhere else.
pub(super) fn why_not(config: &Config, cli: AgentCli) -> String {
    let env = crate::runtime::spawn_env_now();
    let state = cli_state(
        cli,
        set_path_of(config, cli),
        |k| env.get(k).cloned(),
        Os::current(),
        &home_dir(),
    );
    cli_problem(cli, &state).map_or_else(
        || t!("Could not start the {bin} sign-in.", bin = cli.spec().bin),
        |p| p.to_string(),
    )
}

/// The list's words for a CLI that is not there.
fn mark(state: Option<&CliState>) -> Option<&'static str> {
    match state? {
        CliState::Found(_) => None,
        CliState::NotInstalled => Some(t!("Not installed")),
        CliState::SetPathMissing(_) => Some(t!("Path not found")),
        CliState::SetPathUnrunnable(_) => Some(t!("Path can't run")),
    }
}

impl CliCheck {
    pub(super) fn running(&self) -> bool {
        self.running
    }

    /// The right of a provider's row: missing, and how many accounts it has.
    pub(super) fn tag(&self, cli: AgentCli, accounts: usize) -> Option<String> {
        let added = (accounts > 0).then(|| t!("{n} added", n = accounts));
        let parts: Vec<String> = mark(self.states.get(&cli))
            .map(String::from)
            .into_iter()
            .chain(added)
            .collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// The row's accessible name.
    pub(super) fn label(&self, cli: AgentCli) -> String {
        match mark(self.states.get(&cli)) {
            Some(m) => format!("{}, {}", cli.spec().label, m.to_lowercase()),
            None => cli.spec().label.to_string(),
        }
    }

    pub(super) fn step(&self) -> usize {
        usize::from(self.then == Then::Method)
    }

    pub(super) fn title(&self, cli: AgentCli) -> String {
        self.states
            .get(&cli)
            .and_then(|s| cli_problem(cli, s))
            .map_or_else(
                || cli.spec().label.to_string(),
                |p| p.title.trim_end_matches('.').to_string(),
            )
    }
}

impl AccountsView {
    /// Looks for every CLI, so the provider list can say which are missing.
    pub(super) fn mark_missing_clis(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<(AgentCli, String)> = AgentCli::ALL
            .iter()
            .map(|c| (*c, set_path_of(&self.config, *c).to_string()))
            .collect();
        let states = cx.background_spawn(async move {
            paths
                .into_iter()
                .map(|(cli, p)| (cli, look(cli, &p)))
                .collect::<Vec<_>>()
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let states = states.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(d) = &mut this.add {
                    d.cli_check.states.extend(states);
                }
                cx.notify();
            });
        });
        if let Some(d) = &mut self.add {
            d.cli_check.marks = Some(task);
        }
    }

    /// Looks for the picked CLI off the UI thread, then goes on or says it is missing.
    pub(super) fn check_cli(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.add else { return };
        let path = set_path_of(&self.config, d.cli).to_string();
        if let Some(d) = &mut self.add {
            d.cli_check.anyway = false;
            d.cli_check.pick_error = None;
        }
        self.run_check(then, path, false, window, cx);
    }

    /// `again`: PATH is looked up afresh first.
    fn run_check(
        &mut self,
        then: Then,
        set_path: String,
        again: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = &mut self.add else { return };
        let (cli, from) = (d.cli, d.step);
        let state = cx.background_spawn(async move {
            if again {
                crate::runtime::refresh_path();
            }
            look(cli, &set_path)
        });
        d.cli_check.running = true;
        d.cli_check.task = Some(cx.spawn_in(window, async move |this, cx| {
            let state = state.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(d) = &mut this.add else { return };
                d.cli_check.running = false;
                // Another provider or step was picked meanwhile.
                if d.cli != cli || d.step != from {
                    return cx.notify();
                }
                let found = matches!(state, CliState::Found(_));
                d.cli_check.states.insert(cli, state);
                d.cli_check.then = then;
                d.cli_check.rechecked = again;
                d.cli_check.copied = false;
                if !found {
                    d.step = Step::Missing;
                } else {
                    match then {
                        Then::Provider => this.after_provider(window, cx),
                        Then::Method => {
                            d.step = Step::Method;
                            this.after_method(window, cx)
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// "Set its path…": the picked program becomes Settings' path for the CLI, once it is
    /// one that can run.
    fn pick_cli(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cli) = self.add.as_ref().map(|d| d.cli) else {
            return;
        };
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        // Held by the dialog: closing it or leaving the step drops the answer.
        let task = cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(d) = &mut this.add else { return };
                if d.cli != cli || d.step != Step::Missing {
                    return;
                }
                if let Err(why) = check_program(cli, &path, Os::current()) {
                    d.cli_check.pick_error = Some(why);
                    return cx.notify();
                }
                d.cli_check.pick_error = None;
                let then = d.cli_check.then;
                let path = path.to_string_lossy().into_owned();
                cx.emit(AccountsEvent::CliPath {
                    cli,
                    path: path.clone(),
                });
                this.run_check(then, path, false, window, cx);
            });
        });
        if let Some(d) = &mut self.add {
            d.cli_check.pick = Some(task);
        }
    }

    /// Past the check without the CLI here: a new login goes straight to its name.
    fn add_anyway(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.add else { return };
        d.cli_check.task = None;
        d.cli_check.pick = None;
        d.cli_check.running = false;
        d.cli_check.anyway = true;
        match then {
            Then::Provider => self.after_provider(window, cx),
            Then::Method => {
                d.step = Step::Method;
                self.after_method(window, cx)
            }
        }
    }

    fn copy_install(&mut self, command: &'static str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()));
        if let Some(d) = &mut self.add {
            d.cli_check.copied = true;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(super::super::COPIED_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(d) = &mut this.add {
                    d.cli_check.copied = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The missing-CLI step's body and buttons.
    pub(super) fn missing_parts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(d) = &self.add else { return vec![] };
        let cli = d.cli;
        let check = &d.cli_check;
        let Some(state) = check.states.get(&cli) else {
            return vec![];
        };
        let Some(problem) = cli_problem(cli, state) else {
            return vec![];
        };
        let theme = cx.theme().clone();
        let (running, then) = (check.running, check.then);
        let command = (*state == CliState::NotInstalled)
            .then(|| install_command(cli, Os::current()))
            .flatten();
        let detail = div()
            .id("add-missing")
            .role(Role::Status)
            .aria_label(problem.to_string())
            .line_height(relative(1.5))
            .child(problem.detail);
        let install = command.map(|command| {
            let shell = if Os::current() == Os::Windows {
                t!("In PowerShell:")
            } else {
                t!("In a terminal:")
            };
            div()
                .flex()
                .flex_col()
                .gap(z(6.))
                .child(ui::label(shell, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(z(8.))
                        .py(z(8.))
                        .pl(z(12.))
                        .pr(z(8.))
                        .rounded(crate::tokens::r2())
                        .bg(ui::fill(cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .font_family(crate::terminal::mono(cx))
                                .text_size(z(12.))
                                .line_height(relative(1.5))
                                .child(command),
                        )
                        .child(
                            button(
                                "add-copy",
                                if check.copied {
                                    t!("Copied")
                                } else {
                                    t!("Copy")
                                },
                                Some("Copy"),
                                Btn::Plain,
                                false,
                                true,
                                cx,
                            )
                            .flex_none()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.copy_install(command, cx)),
                            ),
                        ),
                )
        });
        let link_color = mu(cx);
        let tx = theme.foreground;
        let link = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .a11y_button(text)
                .text_size(z(13.))
                .text_color(link_color)
                .underline()
                .cursor_pointer()
                .hover(|d| d.text_color(tx))
                .child(text)
        };
        let page = cli.spec().install_page;
        let links = div()
            .flex()
            .gap(z(16.))
            .child(
                link("add-install-page", t!("Install instructions"))
                    .on_click(move |_, _, cx| cx.open_url(page)),
            )
            .child(
                link("add-set-path", t!("Set its path…"))
                    .on_click(cx.listener(|this, _, window, cx| this.pick_cli(window, cx))),
            );
        let still = (check.rechecked && !running).then(|| {
            ui::hint(t!("Checked again: still not there."), cx)
                .id("add-still-missing")
                .role(Role::Status)
                .aria_label(t!("Checked again: still not there."))
        });
        let picked = check
            .pick_error
            .clone()
            .map(|why| ui::err_line("add-pick-err", why, cx));
        let remote = !self.config.machines.is_empty();
        let elsewhere = remote.then(|| {
            ui::hint(
                t!("It isn't on this computer. You can still add it to use on an SSH machine."),
                cx,
            )
        });
        let body = dialog_body()
            .gap(z(14.))
            .child(detail)
            .children(install)
            .child(links)
            .children(picked)
            .children(still)
            .children(elsewhere);
        let foot = dialog_foot()
            .child(
                button("add-back", t!("Back"), None, Btn::Ghost, false, true, cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(d) = &mut this.add {
                            d.cli_check.task = None;
                            d.cli_check.pick = None;
                            d.cli_check.running = false;
                            d.step = match then {
                                Then::Provider => Step::Provider,
                                Then::Method => Step::Method,
                            };
                        }
                        cx.notify();
                    }),
                ),
            )
            .child(div().flex_1())
            .when(remote, |f| {
                f.child(
                    button(
                        "add-anyway",
                        t!("Add anyway"),
                        None,
                        Btn::Plain,
                        false,
                        true,
                        cx,
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.add_anyway(then, window, cx)),
                    ),
                )
            })
            .child(
                button(
                    "add-again",
                    if running {
                        t!("Checking…")
                    } else {
                        t!("Check again")
                    },
                    None,
                    Btn::Solid,
                    false,
                    !running,
                    cx,
                )
                .when(!running, |b| {
                    b.on_click(cx.listener(move |this, _, window, cx| {
                        let Some(d) = &this.add else { return };
                        let path = set_path_of(&this.config, d.cli).to_string();
                        this.run_check(then, path, true, window, cx);
                    }))
                }),
            );
        vec![body.into_any_element(), foot.into_any_element()]
    }
}

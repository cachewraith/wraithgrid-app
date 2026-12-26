//! Agent CLIs: where each CLI is found, its extra arguments, what accounts share, and the
//! shell for plain panes (`ClaudeBinaryRow`, `CliPathsRow`, `CliArgsRow`, `SharedRow`,
//! `ShellRow`).

use crate::tokens::cpx;
use beekumi_i18n::t;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{
    chip, chips, error_text, hint, hint_owned, row, set_row, small_button, z, Field, SettingsEvent,
    SettingsView,
};
use beekumi_core::agent_cli::AgentCli;
use beekumi_core::args::format_args;
use beekumi_core::pane_env::Os;
use beekumi_core::paths::{contract_home, home_dir};
use beekumi_core::platform::{check_binary, find_on_path, list_shells};
use beekumi_core::types::*;
use beekumi_mods::shared_config::LinkOutcome;

impl SettingsView {
    /// `detectClaude`: the override or PATH, and whether `--version` answers.
    pub(super) fn detect_claude(&mut self, cx: &mut Context<Self>) {
        self.claude = None;
        let path = self.config.claude_path.clone();
        let check = cx.background_spawn(async move {
            let env = crate::runtime::spawn_env();
            check_binary(
                "claude",
                &path,
                &home_dir(),
                &|k| env.get(k).cloned(),
                Os::current(),
            )
        });
        self._claude_task = Some(cx.spawn(async move |this, cx| {
            let found = check.await;
            let _ = this.update(cx, |this, cx| {
                this.claude = Some(found);
                cx.notify();
            });
        }));
    }

    pub(super) fn find_shells(&mut self, cx: &mut Context<Self>) {
        let list = cx.background_spawn(async {
            let env = crate::runtime::spawn_env();
            let get = |k: &str| env.get(k).cloned();
            list_shells(
                Os::current(),
                &get,
                &|n| find_on_path(n, get, Os::current()),
                &|p| p.exists(),
                &|p| std::fs::read_to_string(p).ok(),
            )
        });
        cx.spawn(async move |this, cx| {
            let shells = list.await;
            let _ = this.update(cx, |this, cx| {
                this.shells = Some(shells);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn pick_shell(
        &mut self,
        path: String,
        args: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shell_custom = false;
        self.pending
            .retain(|(f, _, _)| *f != Field::ShellPath && *f != Field::ShellArgs);
        self.errors
            .retain(|(f, _)| *f != Field::ShellPath && *f != Field::ShellArgs);
        self.input(Field::ShellPath)
            .update(cx, |i, cx| i.set_value(path.clone(), window, cx));
        let text = format_args(&args);
        self.input(Field::ShellArgs)
            .update(cx, |i, cx| i.set_value(text, window, cx));
        self.update(cx, move |s| {
            s.shell_path = path.clone();
            s.shell_args = args.clone();
        });
    }

    /// Overall or per account: links every account, or takes the links out, then reports what
    /// changed in each (`setSharedMode`).
    pub(super) fn choose_shared(&mut self, mode: SharedMode, cx: &mut Context<Self>) {
        if mode == self.config.settings.shared_mode || self.shared_busy {
            return;
        }
        self.update(cx, move |s| s.shared_mode = mode);
        self.shared_busy = true;
        self.shared_error = None;
        self.restarted = None;
        let config = self.config.clone();
        let task = cx.background_spawn(async move { crate::mods_glue::apply_shared_mode(&config) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.shared_busy = false;
                match result {
                    Ok(report) => this.shared_report = Some(report),
                    Err(e) => this.shared_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn claude_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let home = home_dir().to_string_lossy().into_owned();
        let status: AnyElement = match &self.claude {
            None => hint(t!("Checking…"), cx).into_any_element(),
            Some(c) if c.error.is_none() => {
                let path = c
                    .path
                    .as_ref()
                    .map(|p| contract_home(&p.to_string_lossy(), &home))
                    .unwrap_or_default();
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(rems(0.8125))
                    .children(crate::icons::named("Check", cpx(14.), theme.success))
                    .child(if c.overridden {
                        t!("Override:")
                    } else {
                        "Auto-detected:"
                    })
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_shrink(1.)
                            .truncate()
                            .font_family(crate::terminal::mono(cx))
                            .child(path),
                    )
                    .when_some(c.version.clone(), |d, v| {
                        d.child(div().text_xs().text_color(theme.muted_foreground).child(v))
                    })
                    .into_any_element()
            }
            Some(c) => {
                let error = c.error.clone().unwrap_or_default();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(rems(0.8125))
                    .children(crate::icons::named("Warn", cpx(14.), theme.warning))
                    .child(match &c.path {
                        Some(p) => div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(crate::terminal::mono(cx))
                                    .child(contract_home(&p.to_string_lossy(), &home)),
                            )
                            .child(error),
                        None => div().child(t!("{e}. Set its path below.", e = error)),
                    })
                    .into_any_element()
            }
        };
        let has_override = !self.input(Field::ClaudePath).read(cx).value().is_empty();
        row(
            t!("claude binary"),
            t!("Found on your PATH. Override it if you keep several versions."),
            cx,
        )
        .child(div().id("claude-status").role(Role::Status).child(status))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(self.field_row(Field::ClaudePath, Some(false), cx).flex_1())
                .child(
                    small_button("claude-reset", t!("Reset"), has_override, cx).when(
                        has_override,
                        |d| {
                            d.on_click(cx.listener(|this, _, window, cx| {
                                this.set_field(Field::ClaudePath, String::new(), window, cx)
                            }))
                        },
                    ),
                ),
        )
        .into_any_element()
    }

    pub(super) fn cli_paths_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut paths = row(
            t!("Other agent CLIs"),
            t!("Found on your PATH. Set a path to use a binary that is not on it."),
            cx,
        );
        // `.cli-paths`: 6 apart; `.cli-path`: a 110px column of the binary in mono 12px `--mu`,
        // 10 from its field.
        let mu = cx.theme().muted_foreground;
        let mut list = div().flex().flex_col().gap(z(6.));
        for cli in AgentCli::ALL.iter().filter(|c| **c != AgentCli::Claude) {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .child(
                        div()
                            .w(z(110.))
                            .flex_none()
                            .truncate()
                            .text_size(z(12.))
                            .text_color(mu)
                            .font_family(crate::terminal::mono(cx))
                            .child(cli.spec().bin),
                    )
                    .child(div().flex_1().min_w(px(0.)).child(self.field_row(
                        Field::CliPath(*cli),
                        None,
                        cx,
                    ))),
            );
        }
        paths = paths.child(list);
        paths.into_any_element()
    }

    /// One line per chat CLI (`CliArgsRow`): its extra arguments, and what is left out.
    pub(super) fn cli_args_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let lines: Vec<AnyElement> = AgentCli::ALL
            .iter()
            .filter(|c| beekumi_chat::extra_args::pref_key(c.as_str()).is_some())
            .map(|cli| {
                let field = Field::CliArgs(*cli);
                let text = self.input(field).read(cx).value().to_string();
                let note = match beekumi_chat::extra_args::extra_args(
                    cli.as_str(),
                    &text,
                    cfg!(windows),
                ) {
                    Err(e) => Some(t!("{e} Nothing is added.", e = e)),
                    Ok((_, dropped)) if !dropped.is_empty() => Some(t!(
                        "Left out (Beekumi sets them): {dropped}",
                        dropped = dropped.join(" ")
                    )),
                    Ok(_) => None,
                };
                div()
                    .flex()
                    .items_start()
                    .gap(z(8.))
                    .child(
                        div()
                            .w(z(130.))
                            .pt(z(6.))
                            .text_size(z(13.))
                            .text_color(theme.muted_foreground)
                            .child(cli.spec().label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(z(4.))
                            .child(crate::page::soft(
                                super::field_input(&self.input(field), field),
                                cx,
                            ))
                            .when_some(self.error(field), |d, e| d.child(error_text(e, cx)))
                            .when_some(note, |d, n| d.child(hint_owned(n, cx))),
                    )
                    .into_any_element()
            })
            .collect();
        set_row(
            t!("Extra arguments for chats"),
            Some(t!("Added after Beekumi's own when a chat starts, split like a shell line but never run through one.").into()),
            false,
            true,
            div().w_full().flex().flex_col().gap(z(6.)).children(lines),
            cx,
        )
    }

    pub(super) fn shared_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mode = self.config.settings.shared_mode;
        let busy = self.shared_busy;
        let home = home_dir().to_string_lossy().into_owned();
        let shared_chip = |value: SharedMode, label: &'static str, cx: &mut Context<Self>| {
            chip(
                SharedString::from(format!("shared-{}", value.as_str())),
                label,
                mode == value,
                cx,
            )
            .when(busy, |d| d.opacity(0.5).cursor_default())
            .when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| this.choose_shared(value, cx)))
            })
            .into_any_element()
        };
        // One line per account that changed, e.g. "work: linked CLAUDE.md, skills".
        let mut lines: Vec<(String, Vec<String>)> = Vec::new();
        for r in self.shared_report.iter().flatten() {
            let res = &r.result;
            let what = match res.outcome {
                LinkOutcome::AlreadyLinked => continue,
                LinkOutcome::Failed => t!(
                    "could not link {item} ({error})",
                    item = res.item,
                    error = res.error.as_deref().unwrap_or("")
                ),
                LinkOutcome::Linked => match &res.backup {
                    Some(b) => t!(
                        "linked {item}, kept the old one as {home}",
                        item = res.item,
                        home = contract_home(&b.to_string_lossy(), &home)
                    ),
                    None => t!("linked {item}", item = res.item),
                },
                LinkOutcome::Restored => t!("restored its own {item}", item = res.item),
                LinkOutcome::Unlinked => t!("unlinked {item}", item = res.item),
            };
            match lines.iter_mut().find(|(a, _)| *a == r.account) {
                Some((_, whats)) => whats.push(what),
                None => lines.push((r.account.clone(), vec![what])),
            }
        }
        let a = shared_chip(SharedMode::Overall, t!("Overall (one per provider)"), cx);
        let b = shared_chip(SharedMode::PerAccount, t!("Each account its own"), cx);
        row(
            t!("Shared instructions and skills"),
            t!("Overall gives each provider one brain: all claude accounts share one CLAUDE.md and skills, all codex accounts one AGENTS.md and skills, and so on. Logins and history always stay separate."),
            cx,
        )
        .child(chips(vec![a, b]))
        .when(busy, |d| d.child(hint(t!("Updating the accounts…"), cx)))
        .child(hint_owned(
            t!("Kept in ~/.beekumi/shared/<provider>, first copied from that provider's own home (~/.claude, ~/.codex…), which is left as it is. claude: CLAUDE.md, settings, skills, plugins, agents, commands. codex: AGENTS.md, skills, prompts. Files an account already had are kept as backups.")
                .replace(".beekumi", beekumi_home::dir_name(&beekumi_core::paths::home_dir())),
            cx,
        ))
        .when_some(self.shared_error.clone(), |d, e| d.child(error_text(e, cx)))
        .when(!lines.is_empty(), |d| {
            d.child(
                div()
                    .id("shared-report")
                    .role(Role::Status)
                    .p_2()
                    .rounded(crate::tokens::r2())
                    .bg(theme.secondary)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .children(lines.into_iter().map(|(account, whats)| {
                        div()
                            .flex()
                            .gap_1()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{account}:")))
                            .child(whats.join("; "))
                    })),
            )
        })
        .when(self.shared_report.is_some(), |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(hint(t!("Running claude panes read these files at start."), cx))
                    .child(
                        small_button("shared-restart", t!("Restart claude panes"), true, cx).on_click(
                            cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::RestartClaudePanes)),
                        ),
                    )
                    .when_some(self.restarted, |d, n| {
                        d.child(hint_owned(t!("Restarted {n}.", n = n), cx))
                    }),
            )
        })
        .into_any_element()
    }

    pub(super) fn shell_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let home = home_dir().to_string_lossy().into_owned();
        let s = self.config.settings.clone();
        let found = self.shells.clone().unwrap_or_default();
        let known = found.iter().any(|o| o.path == s.shell_path);
        #[derive(PartialEq)]
        enum Mode {
            Auto,
            Known(String),
            Custom,
        }
        let mode = if s.shell_path.is_empty() && !self.shell_custom {
            Mode::Auto
        } else if known && !self.shell_custom {
            Mode::Known(s.shell_path.clone())
        } else {
            Mode::Custom
        };
        // `.apick.shells`: one row per shell, 4 apart; `.aopt` (ui.css): 12px inside, radius 8,
        // no border, `--sel` when chosen; its name (13px, 500) and path (12px `--fa`, one line)
        // side by side, a check at the end.
        let (fill, fill2, fa) = (super::fill(cx), super::fill2(cx), super::faint(cx));
        let option = |id: String, name: String, sub: String, on: bool| {
            div()
                .id(SharedString::from(id))
                .role(Role::RadioButton)
                .aria_label(name.clone())
                .aria_description(sub.clone())
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .w_full()
                .min_w(px(0.))
                .p(z(12.))
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .when(on, |d| d.bg(fill2))
                .when(!on, |d| {
                    d.child(crate::motion::glow(None, fill, crate::tokens::r2()))
                })
                .flex()
                .items_center()
                .gap(z(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .items_baseline()
                        .gap(z(10.))
                        .child(
                            div()
                                .flex_none()
                                .text_size(z(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(name),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .text_size(z(12.))
                                .text_color(fa)
                                .truncate()
                                .child(sub),
                        ),
                )
                .when(on, |d| {
                    d.children(crate::icons::named("Check", z(14.), theme.foreground))
                })
        };
        let mut options: Vec<AnyElement> = vec![option(
            "shell-auto".into(),
            t!("Automatic").into(),
            if cfg!(windows) {
                t!("PowerShell 7, Windows PowerShell, then cmd").into()
            } else {
                t!("Your login shell ($SHELL)").into()
            },
            mode == Mode::Auto,
        )
        .on_click(
            cx.listener(|this, _, window, cx| this.pick_shell(String::new(), vec![], window, cx)),
        )
        .into_any_element()];
        for (i, o) in found.into_iter().enumerate() {
            let sub = [contract_home(&o.path, &home), format_args(&o.args)]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let on = mode == Mode::Known(o.path.clone());
            options.push(
                option(format!("shell-{i}"), o.name.clone(), sub, on)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_shell(o.path.clone(), o.args.clone(), window, cx)
                    }))
                    .into_any_element(),
            );
        }
        options.push(
            option(
                "shell-custom".into(),
                t!("Custom…").into(),
                t!("Any shell: a path or a name on PATH").into(),
                mode == Mode::Custom,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.shell_custom = true;
                cx.notify();
            }))
            .into_any_element(),
        );
        row(
            t!("Shell for plain panes"),
            t!("What Open a plain shell runs. claude panes don't use it: claude starts directly and gets a clean terminal environment whichever shell you use."),
            cx,
        )
        .child(div().flex().flex_col().gap(z(4.)).children(options))
        .when(self.shells.is_none(), |d| d.child(hint(t!("Looking for installed shells…"), cx)))
        .when(mode == Mode::Custom, |d| {
            d.child(self.field_row(Field::ShellPath, Some(false), cx))
                .child(self.field_row(Field::ShellArgs, None, cx))
        })
        .child(hint(t!("Applies to shell panes started from now on."), cx))
        .into_any_element()
    }
}

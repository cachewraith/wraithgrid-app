//! Add account (`AddAccountDialog.tsx`) in three steps: provider, sign-in (a new login, or one
//! already on this machine), then a name. The account is only kept once the last step is
//! confirmed: leaving earlier removes it, and deletes its config dir only if this dialog made
//! it (an imported folder is never touched). Signing in runs the window's login dialog over
//! this one; the step moves on once the account reads as signed in.

use std::collections::HashSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::agent_cli::{AgentCli, SignIn};
use wraithgrid_core::config::{Account, Config};

use super::{AccountsEvent, AccountsView, FolderOp};
use crate::a11y::A11y as _;
use crate::settings::screen::{
    self as ui, button, dialog_body, dialog_foot, dialog_head, dialog_layer, fa, field, mu,
    provider_logo, z, Btn,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Provider,
    Method,
    SignIn,
    Name,
}

/// What the dialog waits for the window to make.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Waiting {
    /// A new login's account: then its sign-in.
    SignIn,
    /// A reused folder's account: then its name.
    Name,
    /// The finished account (no sign-in step): then its folder, and a pane if asked.
    Done { folder: Option<String>, open: bool },
}

/// An account this dialog already added; `made_dir`: its config dir is ours to delete.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Draft {
    id: String,
    made_dir: bool,
}

pub(super) struct AddDialog {
    step: Step,
    cli: AgentCli,
    reuse: bool,
    reuse_dir: Option<String>,
    /// Which CLI homes exist (`~/.claude`, `~/.codex`).
    home_dirs: HashSet<String>,
    draft: Option<Draft>,
    waiting: Option<Waiting>,
    name: Option<Entity<InputState>>,
    folder: Option<String>,
    error: Option<String>,
    _sub: Option<Subscription>,
}

/// The CLIs whose sign-in runs in Wraithgrid's own dialog (`DIALOG_LOGIN_CLIS`).
fn can_dialog(cli: AgentCli) -> bool {
    wraithgrid_core::login::login_flow(cli).is_some()
}

/// The folder each CLI uses when started without Wraithgrid (`HOME_DIRS`).
fn home_dir_of(cli: AgentCli) -> Option<&'static str> {
    match cli {
        AgentCli::Claude => Some(".claude"),
        AgentCli::Codex => Some(".codex"),
        _ => None,
    }
}

fn sign_in_note(cli: AgentCli) -> &'static str {
    if cli.spec().sign_in == SignIn::Shared {
        "One login shared by all its accounts"
    } else if can_dialog(cli) {
        "Sign in here, in your browser"
    } else {
        "Signs in when its first pane starts"
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// A name no other account has: `base`, else `base-2`, `base-3`… (`freeName`).
fn free_name(base: &str, accounts: &[Account], this: Option<&str>) -> String {
    let taken = |n: &str| {
        accounts
            .iter()
            .any(|a| Some(a.id.as_str()) != this && same_name(&a.name, n))
    };
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base}-{i}"))
        .find(|n| !taken(n))
        .expect("some name is free")
}

/// Whether `dir` is already an account's config dir.
fn is_account_dir(config: &Config, dir: &str) -> bool {
    let home = wraithgrid_core::paths::home_dir();
    let r = |d: &str| wraithgrid_core::paths::resolve_user_path(d, &home);
    config.accounts.iter().any(|a| r(&a.config_dir) == r(dir))
}

impl AddDialog {
    /// The login in `~/.claude` (or `~/.codex`) to offer, when it exists and is no account yet.
    fn home_login(&self, config: &Config) -> Option<String> {
        let d = home_dir_of(self.cli)?;
        let dir = format!("~/{d}");
        (self.home_dirs.contains(d) && !is_account_dir(config, &dir)).then_some(dir)
    }

    fn chosen_reuse(&self, config: &Config) -> Option<String> {
        self.reuse_dir.clone().or_else(|| self.home_login(config))
    }

    /// "Import" picks reuse up front; with no login to reuse, a new one is the only choice.
    fn picks_reuse(&self, config: &Config) -> bool {
        self.reuse && self.chosen_reuse(config).is_some()
    }
}

impl AccountsView {
    pub(super) fn open_add(&mut self, import: bool, window: &mut Window, cx: &mut Context<Self>) {
        let home = wraithgrid_core::paths::home_dir();
        let home_dirs = [".claude", ".codex"]
            .into_iter()
            .filter(|d| home.join(d).is_dir())
            .map(String::from)
            .collect();
        self.add = Some(AddDialog {
            step: if import { Step::Method } else { Step::Provider },
            cli: AgentCli::Claude,
            reuse: import,
            reuse_dir: None,
            home_dirs,
            draft: None,
            waiting: None,
            name: None,
            folder: None,
            error: None,
            _sub: None,
        });
        self.error = None;
        self.select(None, window, cx);
        cx.notify();
    }

    /// Leaves the dialog; an account it added and did not finish goes again.
    pub(super) fn close_add(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.add.take() {
            if let Some(draft) = d.draft {
                cx.emit(AccountsEvent::Remove {
                    id: draft.id,
                    delete_dir: draft.made_dir,
                });
            }
        }
        cx.notify();
    }

    fn discard_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.add.as_mut().and_then(|d| d.draft.take()) {
            cx.emit(AccountsEvent::Remove {
                id: draft.id,
                delete_dir: draft.made_dir,
            });
        }
    }

    fn go_name(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. work")
                .default_value(name)
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => this.finish(false, window, cx),
                InputEvent::Change => {
                    if let Some(d) = &mut this.add {
                        d.error = None;
                    }
                }
                _ => {}
            },
        );
        window.focus(&input.focus_handle(cx), cx);
        if let Some(d) = &mut self.add {
            d.name = Some(input);
            d._sub = Some(sub);
            d.error = None;
            d.step = Step::Name;
        }
        cx.notify();
    }

    /// No email to name it from: the provider's name, free of clashes.
    fn default_name(&self, cli: AgentCli) -> String {
        free_name(cli.spec().provider_label, &self.config.accounts, None)
    }

    fn after_provider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.add else { return };
        d.error = None;
        d.reuse_dir = None;
        d.reuse = false;
        let cli = d.cli;
        if can_dialog(cli) || d.home_login(&self.config).is_some() {
            d.step = Step::Method;
            cx.notify();
        } else {
            let name = self.default_name(cli);
            self.go_name(name, window, cx);
        }
    }

    fn after_method(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = self.config.clone();
        let Some(d) = &mut self.add else { return };
        d.error = None;
        let cli = d.cli;
        if d.picks_reuse(&config) {
            let Some(dir) = d.chosen_reuse(&config) else {
                return;
            };
            d.waiting = Some(Waiting::Name);
            cx.emit(AccountsEvent::Import { dir, cli });
            return cx.notify();
        }
        if !can_dialog(cli) {
            let name = self.default_name(cli);
            return self.go_name(name, window, cx);
        }
        d.waiting = Some(Waiting::SignIn);
        let name = free_name(cli.spec().provider_label, &config.accounts, None);
        let color = wraithgrid_core::accounts::next_free_color(&config.accounts);
        cx.emit(AccountsEvent::Add { name, cli, color });
        cx.notify();
    }

    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let home = wraithgrid_core::paths::home_dir()
                .to_string_lossy()
                .into_owned();
            let dir = wraithgrid_core::paths::contract_home(&dir.to_string_lossy(), &home);
            let _ = this.update(cx, |this, cx| {
                if let Some(d) = &mut this.add {
                    d.reuse_dir = Some(dir);
                    d.reuse = true;
                    d.error = None;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn finish(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let config = self.config.clone();
        let Some(d) = &mut self.add else { return };
        let name = d
            .name
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if name.is_empty() {
            d.error = Some("Enter a name.".into());
            return cx.notify();
        }
        let this_id = d.draft.as_ref().map(|x| x.id.clone());
        if config
            .accounts
            .iter()
            .any(|a| Some(&a.id) != this_id.as_ref() && same_name(&a.name, &name))
        {
            d.error = Some("An account with that name already exists.".into());
            return cx.notify();
        }
        let folder = d.folder.clone();
        match d.draft.take() {
            Some(draft) => {
                let id = draft.id;
                self.add = None;
                cx.emit(AccountsEvent::Rename {
                    id: id.clone(),
                    name,
                });
                if folder.is_some() {
                    cx.emit(AccountsEvent::Folder(FolderOp::Move(id.clone(), folder)));
                }
                self.done_adding(id, open, window, cx);
            }
            None => {
                d.waiting = Some(Waiting::Done { folder, open });
                let cli = d.cli;
                let color = wraithgrid_core::accounts::next_free_color(&config.accounts);
                cx.emit(AccountsEvent::Add { name, cli, color });
            }
        }
        cx.notify();
    }

    fn done_adding(&mut self, id: String, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.select(None, window, cx);
        self.mark_fresh(id.clone(), cx);
        if open {
            cx.emit(AccountsEvent::OpenPane { id });
        }
    }

    /// The window made an account (`set_config` saw it).
    pub(super) fn on_added(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(waiting) = self.add.as_mut().and_then(|d| d.waiting.take()) else {
            return;
        };
        match waiting {
            Waiting::SignIn => {
                if let Some(d) = &mut self.add {
                    d.draft = Some(Draft {
                        id: id.clone(),
                        made_dir: true,
                    });
                    d.step = Step::SignIn;
                }
                cx.emit(AccountsEvent::Login { id });
            }
            Waiting::Name => {
                if let Some(d) = &mut self.add {
                    d.draft = Some(Draft {
                        id: id.clone(),
                        made_dir: false,
                    });
                }
                let name = self
                    .config
                    .account(&id)
                    .map(|a| a.name.clone())
                    .unwrap_or_default();
                self.go_name(name, window, cx);
            }
            Waiting::Done { folder, open } => {
                self.add = None;
                if folder.is_some() {
                    cx.emit(AccountsEvent::Folder(FolderOp::Move(id.clone(), folder)));
                }
                self.done_adding(id, open, window, cx);
            }
        }
    }

    /// After every saved config: a draft signed in moves on to its name; an error the window
    /// reported shows in the dialog.
    pub(super) fn add_synced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.add else { return };
        if d.step != Step::SignIn {
            return;
        }
        let Some(draft) = &d.draft else { return };
        match self.config.account(&draft.id) {
            Some(a) if a.signed_in => {
                let name = a.name.clone();
                self.go_name(name, window, cx);
            }
            Some(_) => {}
            None => {
                if let Some(d) = &mut self.add {
                    d.draft = None;
                    d.step = Step::Method;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn option(
        &self,
        id: SharedString,
        on: bool,
        logo: Option<AnyElement>,
        title: AnyElement,
        desc: SharedString,
        extra: Option<String>,
        cx: &App,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let line2 = theme.foreground.opacity(0.16);
        let (tx, f) = (theme.foreground, ui::fill(cx));
        // `.add-opt`: no border, radius 10; `--fill` on hover, `--fill2` when chosen
        // (`parts.css` 653, 1046).
        div()
            .id(id)
            .role(Role::RadioButton)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .w_full()
            .py(z(9.))
            .px(z(12.))
            .flex()
            .items_center()
            .gap(z(12.))
            .rounded(z(10.))
            .cursor_pointer()
            .when(on, |d| d.bg(ui::fill2(cx)))
            .when(!on, |d| d.hover(move |d| d.bg(f)))
            .child(
                div()
                    .flex_none()
                    .size(z(14.))
                    .rounded_full()
                    .border_color(if on { tx } else { line2 })
                    .map(|d| {
                        if on {
                            d.border(z(4.))
                        } else {
                            d.border(z(1.5))
                        }
                    }),
            )
            .children(logo.map(|l| {
                div()
                    .flex_none()
                    .size(z(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(l)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .line_height(relative(1.35))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(z(12.)).text_color(fa(cx)).child(desc)),
            )
            .children(extra.map(|e| {
                div()
                    .flex_none()
                    .text_size(z(12.))
                    .text_color(fa(cx))
                    .child(e)
            }))
    }

    pub(super) fn add_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let d = self.add.as_ref()?;
        let config = &self.config;
        let theme = cx.theme().clone();
        let cli = d.cli;
        let at = match d.step {
            Step::Provider => 0,
            Step::Method | Step::SignIn => 1,
            Step::Name => 2,
        };
        let steps = div()
            .mb(z(10.))
            .flex()
            .gap(z(16.))
            .text_size(z(12.))
            .text_color(fa(cx))
            .children(
                ["Provider", "Sign in", "Name"]
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let color = if i == at {
                            theme.foreground
                        } else if i < at {
                            mu(cx)
                        } else {
                            fa(cx)
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap(z(6.))
                            .text_color(color)
                            .child(
                                div()
                                    .size(z(16.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(if i == at {
                                        theme.foreground
                                    } else {
                                        theme.foreground.opacity(0.16)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(z(10.))
                                    .child((i + 1).to_string()),
                            )
                            .child(*s)
                    }),
            );
        let label = cli.spec().label;
        let title = match d.step {
            Step::Provider => "Add account".to_string(),
            Step::Method => format!("{label} login"),
            Step::SignIn => format!("Sign in to {}", cli.spec().provider_label),
            Step::Name => "Name this account".to_string(),
        };
        let busy = d.waiting.is_some();
        let error = d.error.clone().or(self.error.clone());
        let mut parts: Vec<AnyElement> =
            vec![dialog_head(Some(steps.into_any_element()), title.clone()).into_any_element()];
        match d.step {
            Step::Provider => {
                let opts: Vec<AnyElement> = AgentCli::ALL
                    .iter()
                    .map(|c| {
                        let c = *c;
                        let n = config.accounts.iter().filter(|a| a.cli == c).count();
                        self.option(
                            SharedString::from(format!("add-cli-{}", c.as_str())),
                            c == cli,
                            Some(provider_logo(c.as_str(), c.spec().label, 14., cx)),
                            div().child(c.spec().label).into_any_element(),
                            sign_in_note(c).into(),
                            (n > 0).then(|| format!("{n} added")),
                            cx,
                        )
                        .aria_label(c.spec().label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(d) = &mut this.add {
                                d.cli = c;
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                    })
                    .collect();
                parts.push(
                    dialog_body()
                        .gap(z(0.))
                        .child(
                            ui::hint("Which CLI will this account run? You can add several accounts of each.", cx)
                                .mb(z(10.)),
                        )
                        .child(div().flex().flex_col().gap(z(6.)).children(opts))
                        .into_any_element(),
                );
                parts.push(
                    dialog_foot()
                        .child(
                            button("add-cancel", "Cancel", None, Btn::Ghost, false, true, cx)
                                .on_click(cx.listener(|this, _, _, cx| this.close_add(cx))),
                        )
                        .child(div().flex_1())
                        .child(
                            button("add-next", "Continue", None, Btn::Solid, false, true, cx)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.after_provider(window, cx)
                                })),
                        )
                        .into_any_element(),
                );
            }
            Step::Method => {
                let reuse_dir = d.chosen_reuse(config);
                let pick_reuse = d.picks_reuse(config);
                let new = self
                    .option(
                        "add-new".into(),
                        !pick_reuse,
                        None,
                        div().child("Sign in with a new login").into_any_element(),
                        if can_dialog(cli) {
                            "Opens your browser"
                        } else {
                            "It asks when its first pane starts"
                        }
                        .into(),
                        None,
                        cx,
                    )
                    .aria_label("Sign in with a new login")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(d) = &mut this.add {
                            d.reuse = false;
                        }
                        cx.notify();
                    }));
                let reuse = reuse_dir.clone().map(|dir| {
                    self.option(
                        "add-reuse".into(),
                        pick_reuse,
                        None,
                        div()
                            .flex()
                            .gap(z(5.))
                            .child("Reuse the login in")
                            .child(
                                div()
                                    .font_family(crate::terminal::mono(cx))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(z(12.5))
                                    .child(dir.clone()),
                            )
                            .into_any_element(),
                        if d.reuse_dir.is_some() {
                            "Used where it is; nothing is copied"
                        } else {
                            "The one your terminal uses now; nothing is copied"
                        }
                        .into(),
                        None,
                        cx,
                    )
                    .aria_label(format!("Reuse the login in {dir}"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(d) = &mut this.add {
                            d.reuse = true;
                        }
                        cx.notify();
                    }))
                });
                let link_color = mu(cx);
                let tx = theme.foreground;
                parts.push(
                    dialog_body()
                        .gap(z(0.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(z(6.))
                                .child(new)
                                .children(reuse),
                        )
                        .child(
                            div().mt(z(10.)).flex().child(
                                div()
                                    .id("add-other-dir")
                                    .a11y_button("Use another existing folder…")
                                    .text_size(z(12.5))
                                    .text_color(link_color)
                                    .underline()
                                    .cursor_pointer()
                                    .hover(move |d| d.text_color(tx))
                                    .child("Use another existing folder…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_folder(window, cx)
                                    })),
                            ),
                        )
                        .when_some(error.clone(), |d, e| {
                            d.child(ui::err_line("add-err", e, cx).mt(z(10.)))
                        })
                        .into_any_element(),
                );
                parts.push(
                    dialog_foot()
                        .child(
                            button("add-back", "Back", None, Btn::Ghost, false, true, cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(d) = &mut this.add {
                                        d.error = None;
                                        d.step = Step::Provider;
                                    }
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(div().flex_1())
                        .child(
                            button("add-next", "Continue", None, Btn::Solid, false, !busy, cx)
                                .when(!busy, |b| {
                                    b.on_click(cx.listener(|this, _, window, cx| {
                                        this.after_method(window, cx)
                                    }))
                                }),
                        )
                        .into_any_element(),
                );
            }
            Step::SignIn => {
                let id = d.draft.as_ref().map(|x| x.id.clone()).unwrap_or_default();
                parts.push(
                    dialog_body()
                        .child(ui::hint(
                            format!(
                                "Sign in to {} in the window that opened. This step moves on by itself once the login is done.",
                                cli.spec().provider_label
                            ),
                            cx,
                        ))
                        .when_some(error.clone(), |d, e| d.child(ui::err_line("add-err", e, cx)))
                        .into_any_element(),
                );
                parts.push(
                    dialog_foot()
                        .child(
                            button("add-back", "Back", None, Btn::Ghost, false, true, cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.discard_draft(cx);
                                    if let Some(d) = &mut this.add {
                                        d.step = Step::Method;
                                    }
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(div().flex_1())
                        .child(
                            button(
                                "add-login",
                                "Open sign-in again",
                                None,
                                Btn::Plain,
                                false,
                                true,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |_, _, _, cx| cx.emit(AccountsEvent::Login { id: id.clone() }),
                            )),
                        )
                        .into_any_element(),
                );
            }
            Step::Name => {
                let lead: Vec<String> = [
                    Some(label.to_string()),
                    self.info
                        .get(d.draft.as_ref().map_or("", |x| x.id.as_str()))
                        .and_then(|i| i.plan.clone()),
                    d.picks_reuse(config)
                        .then(|| d.chosen_reuse(config))
                        .flatten(),
                ]
                .into_iter()
                .flatten()
                .collect();
                let folders = config.account_folders.clone();
                let folder = d.folder.clone();
                let folder_pick = (!folders.is_empty()).then(|| {
                    let mut opts: Vec<(Option<String>, String)> = vec![(None, "No folder".into())];
                    opts.extend(folders.iter().map(|f| (Some(f.id.clone()), f.name.clone())));
                    div()
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(ui::label("Folder", cx))
                        .child(div().flex().flex_wrap().gap(z(4.)).children(
                            opts.into_iter().enumerate().map(|(i, (fid, name))| {
                                ui::seg_button(
                                    SharedString::from(format!("add-folder-{i}")),
                                    name,
                                    fid == folder,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(d) = &mut this.add {
                                            d.folder = fid.clone();
                                        }
                                        cx.notify();
                                    },
                                ))
                            }),
                        ))
                });
                let name_field = d.name.clone().map(|input| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(ui::label("Name", cx))
                        .child(field(&input, None, 36., cx))
                        .child(ui::hint("Shown in pickers and pane headers.", cx).text_size(z(12.)))
                });
                parts.push(
                    dialog_body()
                        .gap(z(14.))
                        .child(ui::hint(lead.join(" · "), cx))
                        .children(name_field)
                        .children(folder_pick)
                        .when_some(error.clone(), |d, e| {
                            d.child(ui::err_line("add-err", e, cx))
                        })
                        .into_any_element(),
                );
                parts.push(
                    dialog_foot()
                        .child(
                            button("add-cancel", "Cancel", None, Btn::Ghost, false, true, cx)
                                .on_click(cx.listener(|this, _, _, cx| this.close_add(cx))),
                        )
                        .child(div().flex_1())
                        .child(
                            button(
                                "add-open",
                                "Add and open a pane",
                                None,
                                Btn::Plain,
                                false,
                                !busy,
                                cx,
                            )
                            .when(!busy, |b| {
                                b.on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.finish(true, window, cx)
                                    }),
                                )
                            }),
                        )
                        .child(
                            button("add-ok", "Add account", None, Btn::Solid, false, !busy, cx)
                                .when(!busy, |b| {
                                    b.on_click(cx.listener(|this, _, window, cx| {
                                        this.finish(false, window, cx)
                                    }))
                                }),
                        )
                        .into_any_element(),
                );
            }
        }
        Some(dialog_layer(
            "add-acc",
            title,
            440.,
            parts,
            cx.listener(|this, _, _, cx| this.close_add(cx)),
            window,
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn account(id: &str, name: &str) -> Account {
        Account {
            id: id.into(),
            name: name.into(),
            cli: AgentCli::Claude,
            config_dir: format!("~/.wraithgrid/accounts/{name}"),
            color: "#7c5cff".into(),
            signed_in: true,
            imported: false,
            icon: String::new(),
            folder_id: None,
            extra: wraithgrid_core::config::Extra::new(),
        }
    }

    #[test]
    fn free_name_counts_up_past_taken_ones() {
        let list = vec![account("a", "Claude"), account("b", "claude-2")];
        assert_eq!(free_name("Codex", &list, None), "Codex");
        assert_eq!(free_name("Claude", &list, None), "Claude-3");
        // An account's own name is free for itself.
        assert_eq!(free_name("Claude", &list, Some("a")), "Claude");
    }

    #[test]
    fn notes_say_how_each_cli_signs_in() {
        assert_eq!(
            sign_in_note(AgentCli::Claude),
            "Sign in here, in your browser"
        );
        assert_eq!(home_dir_of(AgentCli::Codex), Some(".codex"));
        assert_eq!(home_dir_of(AgentCli::Gemini), None);
    }
}

//! Add account (`AddAccountDialog.tsx`) in three steps: provider, sign-in (a new login, or one
//! already on this machine), then a name. The account is only kept once the last step is
//! confirmed: leaving earlier removes it, and deletes its config dir only if this dialog made
//! it (an imported folder is never touched). Signing in runs inside this dialog (the login
//! dialog's body, embedded); the name then comes from the email the CLI reports.

use crate::tokens::cpx;
use std::collections::HashSet;
use wraithgrid_i18n::t;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::add_account::{free_name, login_twin, name_from_email, same_name};
use wraithgrid_core::agent_cli::{AgentCli, SignIn};
use wraithgrid_core::config::Config;
use wraithgrid_core::login::{login_service, AuthStatus};

mod missing;
use missing::Then;

use super::{AccountsEvent, AccountsView, FolderOp, LoginInfo};
use crate::a11y::A11y as _;
use crate::login_dialog::{LoginDialog, LoginEvent};
use crate::settings::screen::{
    self as ui, button, dialog_body, dialog_foot, dialog_head, dialog_layer, fa, field, mu,
    provider_logo, z, Btn,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Provider,
    /// The picked CLI is not there: how to get it (`missing.rs`).
    Missing,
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
    /// The Folder select's list is open.
    folder_open: bool,
    /// The sign-in, running inside this dialog while on its step.
    login: Option<(Entity<LoginDialog>, Subscription)>,
    /// Who signed in, as the CLI's status command said.
    who: Option<AuthStatus>,
    error: Option<String>,
    cli_check: missing::CliCheck,
    _sub: Option<Subscription>,
}

impl AddDialog {
    /// Closes the Folder select's list; false when it was not open.
    pub(super) fn close_folder_pick(&mut self) -> bool {
        std::mem::take(&mut self.folder_open)
    }

    /// Stops a sign-in still running (before its folder may go).
    fn stop_login(&mut self, cx: &mut App) {
        if let Some((login, _)) = self.login.take() {
            login.update(cx, |l, _| l.cancel());
        }
    }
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
        AgentCli::Qwen => Some(".qwen"),
        _ => None,
    }
}

fn sign_in_note(cli: AgentCli) -> &'static str {
    if cli.spec().sign_in == SignIn::Shared {
        t!("One login shared by all its accounts")
    } else if can_dialog(cli) {
        t!("Sign in here, in your browser")
    } else {
        t!("Signs in when its first pane starts")
    }
}

/// What the name step says about a sign-in that happens outside this dialog (#269). Whether
/// agy is signed in can't be asked without running it in a terminal.
fn sign_in_hint(cli: AgentCli) -> Option<&'static str> {
    (cli == AgentCli::Agy).then_some(t!(
        "If agy isn't signed in yet, open a terminal pane for this account: it asks you to \
         sign in with Google there, and may open your browser for it."
    ))
}

/// Whether `dir` is already an account's config dir.
fn is_account_dir(config: &Config, dir: &str) -> bool {
    let home = wraithgrid_core::paths::home_dir();
    let r = |d: &str| wraithgrid_core::paths::resolve_user_path(d, &home);
    config.accounts.iter().any(|a| r(&a.config_dir) == r(dir))
}

impl AddDialog {
    /// The login in `~/.claude` (or `~/.codex`, `~/.qwen`) to offer, when it exists and is no account yet.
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
        let home_dirs = [".claude", ".codex", ".qwen"]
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
            folder_open: false,
            login: None,
            who: None,
            error: None,
            cli_check: Default::default(),
            _sub: None,
        });
        self.error = None;
        self.select(None, window, cx);
        self.mark_missing_clis(window, cx);
        cx.notify();
    }

    /// Leaves the dialog; an account it added and did not finish goes again.
    pub(super) fn close_add(&mut self, cx: &mut Context<Self>) {
        if let Some(mut d) = self.add.take() {
            // A sign-in still running there stops before its folder goes.
            d.stop_login(cx);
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
        let Some(d) = self.add.as_mut() else { return };
        d.stop_login(cx);
        d.who = None;
        if let Some(draft) = d.draft.take() {
            cx.emit(AccountsEvent::Remove {
                id: draft.id,
                delete_dir: draft.made_dir,
            });
        }
    }

    fn go_name(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("e.g. work"))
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

    /// The provider is picked and its CLI is there.
    fn after_provider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.add else { return };
        d.error = None;
        d.reuse_dir = None;
        d.reuse = false;
        let cli = d.cli;
        if !d.cli_check.anyway && (can_dialog(cli) || d.home_login(&self.config).is_some()) {
            d.step = Step::Method;
            cx.notify();
        } else {
            let name = self.default_name(cli);
            self.go_name(name, window, cx);
        }
    }

    /// The sign-in is picked and the CLI is there.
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
        if !can_dialog(cli) || d.cli_check.anyway {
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
            d.error = Some(t!("Enter a name.").into());
            return cx.notify();
        }
        let this_id = d.draft.as_ref().map(|x| x.id.clone());
        if config
            .accounts
            .iter()
            .any(|a| Some(&a.id) != this_id.as_ref() && same_name(&a.name, &name))
        {
            d.error = Some(t!("An account with that name already exists.").into());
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
                self.start_login(id, window, cx);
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

    /// After every saved config: a draft that went while signing in takes the dialog back to
    /// the sign-in choice.
    pub(super) fn add_synced(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.add else { return };
        if d.step != Step::SignIn {
            return;
        }
        let Some(draft) = &d.draft else { return };
        if self.config.account(&draft.id).is_none() {
            d.stop_login(cx);
            d.draft = None;
            d.step = Step::Method;
        }
    }

    /// Step 2 for claude/codex (`SignInStep`): the CLI's own login, run inside this dialog.
    fn start_login(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let spawn = self
            .config
            .account(&id)
            .and_then(|a| crate::login_dialog::login_spawn(&self.config, a).map(|s| (s, a)));
        let Some(d) = &mut self.add else { return };
        d.stop_login(cx);
        let Some((spawn, account)) = spawn else {
            // Gone since the check.
            d.error = Some(missing::why_not(&self.config, d.cli));
            return cx.notify();
        };
        let name = account.name.clone();
        let login = cx.new(|cx| LoginDialog::new(spawn, name, true, window, cx));
        let sub = cx.subscribe_in(&login, window, |this, _, e: &LoginEvent, window, cx| {
            match e {
                LoginEvent::SignedIn(s) => this.signed_in(s.clone(), window, cx),
                // Back: the half-made account goes, and the choice shows again.
                LoginEvent::Close => {
                    this.discard_draft(cx);
                    if let Some(d) = &mut this.add {
                        d.error = None;
                        d.step = Step::Method;
                    }
                    cx.notify();
                }
                LoginEvent::UseTerminal => {}
            }
        });
        d.error = None;
        d.login = Some((login, sub));
        cx.notify();
    }

    /// The sign-in worked: the account reads as signed in, and its name comes from the email
    /// (`signedIn`); with no email (codex), the name it has.
    fn signed_in(&mut self, who: AuthStatus, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.add else { return };
        let Some(id) = d.draft.as_ref().map(|x| x.id.clone()) else {
            return;
        };
        d.login = None;
        let email = who.email.clone().filter(|e| !e.trim().is_empty());
        // What the CLI said, for the twin check and the accounts list.
        let info = self.info.entry(id.clone()).or_default();
        info.email = email.clone().or(info.email.take());
        info.plan = who.plan.clone().or(info.plan.take());
        if let Some(d) = &mut self.add {
            d.who = Some(AuthStatus { email, ..who });
        }
        let name = match self
            .add
            .as_ref()
            .and_then(|d| d.who.as_ref()?.email.clone())
        {
            Some(email) => name_from_email(&email, &self.config.accounts, Some(&id)),
            None => self
                .config
                .account(&id)
                .map(|a| a.name.clone())
                .unwrap_or_default(),
        };
        cx.emit(AccountsEvent::SignedIn { id });
        self.go_name(name, window, cx);
    }

    /// Another account already on the login just signed in to (`twin`).
    fn twin(&self) -> Option<(String, String)> {
        let d = self.add.as_ref()?;
        let email = d.who.as_ref()?.email.as_deref()?;
        let this = d.draft.as_ref()?.id.as_str();
        login_twin(
            &self.config.accounts,
            |id| self.info.get(id).and_then(|i: &LoginInfo| i.email.clone()),
            d.cli,
            email,
            Some(this),
        )
        .map(|a| (email.to_string(), a.name.clone()))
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
            .rounded(crate::tokens::r3())
            .cursor_pointer()
            .when(on, |d| d.bg(ui::fill2(cx)))
            .when(!on, |d| {
                d.child(crate::motion::glow(None, f, crate::tokens::r3()))
            })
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

    /// The Folder select (`select.inpt` with "No folder" first): the choice on `--fill` with
    /// a down chevron, and the list under it once clicked.
    fn folder_select(
        &self,
        folders: &[wraithgrid_core::config::AccountFolder],
        current: Option<String>,
        open: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (f, f2) = (ui::fill(cx), ui::fill2(cx));
        let mut opts: Vec<(Option<String>, String)> = vec![(None, t!("No folder").into())];
        opts.extend(folders.iter().map(|f| (Some(f.id.clone()), f.name.clone())));
        let label = opts
            .iter()
            .find(|(id, _)| *id == current)
            .map_or(t!("No folder").to_string(), |(_, n)| n.clone());
        let chevron = crate::icons::named("Chevron", z(12.), fa(cx)).map(|s| {
            s.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2)))
        });
        let button = div()
            .id("add-folder")
            .role(Role::ComboBox)
            .aria_label(t!("Folder"))
            .aria_expanded(open)
            .w_full()
            .h(z(34. * crate::theme::density(cx)))
            .pl(z(12.))
            .pr(z(10.))
            .flex()
            .items_center()
            .gap(z(8.))
            .rounded(crate::tokens::r2())
            .bg(if open { f2 } else { f })
            .text_size(z(13.))
            .cursor_pointer()
            .child(crate::motion::glow(None, f2, crate::tokens::r2()))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(d) = &mut this.add {
                    d.folder_open = !d.folder_open;
                }
                cx.notify();
            }))
            .child(div().flex_1().min_w(px(0.)).truncate().child(label))
            .children(chevron);
        let menu = open.then(|| {
            let items = opts.into_iter().enumerate().map(|(i, (fid, name))| {
                let on = fid == current;
                div()
                    .id(SharedString::from(format!("add-folder-{i}")))
                    .role(Role::ListBoxOption)
                    .aria_label(name.clone())
                    .aria_selected(on)
                    .h(z(28.))
                    .px(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .rounded(crate::tokens::r1())
                    .cursor_pointer()
                    .text_size(z(13.))
                    .when(on, |d| d.bg(f2))
                    .child(crate::motion::glow(None, f2, crate::tokens::r1()))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(d) = &mut this.add {
                            d.folder = fid.clone();
                            d.folder_open = false;
                        }
                        cx.notify();
                    }))
            });
            let list = div()
                .id("add-folder-list")
                .role(Role::ListBox)
                .occlude()
                .w(z(190.))
                .max_h(z(240.))
                .overflow_y_scroll()
                .p(z(4.))
                .mt(z(4.))
                .flex()
                .flex_col()
                .rounded(crate::tokens::r2())
                .border_1()
                .border_color(theme.foreground.opacity(0.1))
                .bg(theme.popover)
                .shadow_md()
                .children(items);
            let size = window.viewport_size();
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .child(
                    // A click beside the list closes it, and nothing under it.
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id("add-folder-scrim")
                                .w(size.width)
                                .h(size.height)
                                .occlude()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(d) = &mut this.add {
                                            d.folder_open = false;
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                ),
                        ),
                    )
                    .with_priority(3),
                )
                .child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopLeft)
                            .snap_to_window_with_margin(cpx(8.))
                            // `refresh-pop` 130ms.
                            .child(crate::motion::rise_in(list, "add-folder-in", 130, 4.)),
                    )
                    .with_priority(4),
                )
        });
        div()
            .relative()
            .w_full()
            .child(button)
            .children(menu)
            .into_any_element()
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
            Step::Missing => d.cli_check.step(),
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
                [t!("Provider"), t!("Sign in"), t!("Name")]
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
            Step::Provider => t!("Add account").to_string(),
            Step::Missing => d.cli_check.title(cli),
            Step::Method => t!("{label} login", label = label),
            Step::SignIn => t!("Sign in to {cli}", cli = login_service(cli)),
            Step::Name => match d.who.as_ref().and_then(|w| w.email.as_ref()) {
                Some(email) => t!("Signed in as {email}", email = email),
                None => t!("Name this account").to_string(),
            },
        };
        let checking = d.cli_check.running();
        let busy = d.waiting.is_some() || checking;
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
                            d.cli_check.tag(c, n),
                            cx,
                        )
                        .aria_label(d.cli_check.label(c))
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
                            ui::hint(t!("Which CLI will this account run? You can add several accounts of each."), cx)
                                .mb(z(10.)),
                        )
                        .child(div().flex().flex_col().gap(z(6.)).children(opts))
                        .into_any_element(),
                );
                parts.push(
                    dialog_foot()
                        .child(
                            button(
                                "add-cancel",
                                t!("Cancel"),
                                None,
                                Btn::Ghost,
                                false,
                                true,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.close_add(cx))),
                        )
                        .child(div().flex_1())
                        .child(
                            button(
                                "add-next",
                                t!("Continue"),
                                None,
                                Btn::Solid,
                                false,
                                !busy,
                                cx,
                            )
                            .when(!busy, |b| {
                                b.on_click(cx.listener(|this, _, window, cx| {
                                    this.check_cli(Then::Provider, window, cx)
                                }))
                            }),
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
                        div()
                            .child(t!("Sign in with a new login"))
                            .into_any_element(),
                        if can_dialog(cli) {
                            t!("Opens your browser")
                        } else {
                            t!("It asks when its first pane starts")
                        }
                        .into(),
                        None,
                        cx,
                    )
                    .aria_label(t!("Sign in with a new login"))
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
                            .child(t!("Reuse the login in"))
                            .child(
                                div()
                                    .font_family(crate::terminal::mono(cx))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(z(13.))
                                    .child(dir.clone()),
                            )
                            .into_any_element(),
                        if d.reuse_dir.is_some() {
                            t!("Used where it is; nothing is copied")
                        } else {
                            t!("The one your terminal uses now; nothing is copied")
                        }
                        .into(),
                        None,
                        cx,
                    )
                    .aria_label(t!("Reuse the login in {dir}", dir = dir))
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
                                    .a11y_button(t!("Use another existing folder…"))
                                    .text_size(z(13.))
                                    .text_color(link_color)
                                    .underline()
                                    .cursor_pointer()
                                    .hover(|d| d.text_color(tx))
                                    .child(t!("Use another existing folder…"))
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
                            button("add-back", t!("Back"), None, Btn::Ghost, false, true, cx)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(d) = &mut this.add {
                                        d.error = None;
                                        d.step = Step::Provider;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(div().flex_1())
                        .child(
                            button(
                                "add-next",
                                t!("Continue"),
                                None,
                                Btn::Solid,
                                false,
                                !busy,
                                cx,
                            )
                            .when(!busy, |b| {
                                b.on_click(cx.listener(|this, _, window, cx| {
                                    this.check_cli(Then::Method, window, cx)
                                }))
                            }),
                        )
                        .into_any_element(),
                );
            }
            Step::Missing => parts.extend(self.missing_parts(cx)),
            Step::SignIn => match d.login.as_ref() {
                // The login's own body and buttons (`LoginBody` + `SignInStep`'s footer).
                Some((login, _)) => parts.push(login.clone().into_any_element()),
                // Its CLI could not be found: say so, and only Back.
                None => {
                    parts.push(
                        dialog_body()
                            .gap(z(12.))
                            .when_some(error.clone(), |d, e| {
                                d.child(ui::err_line("add-err", e, cx))
                            })
                            .into_any_element(),
                    );
                    parts.push(
                        dialog_foot()
                            .child(
                                button("add-back", t!("Back"), None, Btn::Ghost, false, true, cx)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.discard_draft(cx);
                                        if let Some(d) = &mut this.add {
                                            d.error = None;
                                            d.step = Step::Method;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1())
                            .into_any_element(),
                    );
                }
            },
            Step::Name => {
                let draft_id = d.draft.as_ref().map_or("", |x| x.id.as_str());
                let plan = d
                    .who
                    .as_ref()
                    .and_then(|w| w.plan.clone())
                    .or_else(|| self.info.get(draft_id).and_then(|i| i.plan.clone()));
                let lead: Vec<String> = [
                    Some(label.to_string()),
                    plan,
                    d.picks_reuse(config)
                        .then(|| d.chosen_reuse(config))
                        .flatten(),
                ]
                .into_iter()
                .flatten()
                .collect();
                let from_email = d.who.as_ref().is_some_and(|w| w.email.is_some());
                // `.add-msg.warn`: 12.5px, 9 12, radius 10 on `--fill`, the text `--warn`.
                let twin = self.twin().map(|(email, name)| {
                    let text = t!("{email} is already added as “{name}”. Two accounts on one login share the same usage limits.", email = email, name = name);
                    div()
                        .id("add-twin")
                        .role(Role::Status)
                        .aria_label(text.clone())
                        .py(z(9.))
                        .px(z(12.))
                        .rounded(crate::tokens::r3())
                        .bg(ui::fill(cx))
                        .text_size(z(13.))
                        .line_height(relative(1.5))
                        .text_color(theme.warning)
                        .child(text)
                });
                let folders = config.account_folders.clone();
                let folder_pick = (!folders.is_empty()).then(|| {
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(ui::label(t!("Folder"), cx))
                        .child(self.folder_select(
                            &folders,
                            d.folder.clone(),
                            d.folder_open,
                            window,
                            cx,
                        ))
                });
                let name_field = d.name.clone().map(|input| {
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(ui::label(t!("Name"), cx))
                        .child(field(&input, None, 34. * crate::theme::density(cx), cx))
                        .child(
                            ui::hint(
                                if from_email {
                                    t!("From the email. Change it if you like.")
                                } else {
                                    t!("Shown in pickers and pane headers.")
                                },
                                cx,
                            )
                            .text_size(z(12.)),
                        )
                });
                // `.add-row2`: Name and Folder in two columns, 12 apart.
                let row = div()
                    .flex()
                    .items_start()
                    .gap(z(12.))
                    .children(name_field)
                    .children(folder_pick);
                parts.push(
                    dialog_body()
                        .gap(z(14.))
                        .child(ui::hint(lead.join(" · "), cx))
                        .children(sign_in_hint(cli).map(|h| ui::hint(h, cx)))
                        .children(twin)
                        .child(row)
                        .when_some(error.clone(), |d, e| {
                            d.child(ui::err_line("add-err", e, cx))
                        })
                        .into_any_element(),
                );
                parts.push(
                    dialog_foot()
                        .child(
                            button(
                                "add-cancel",
                                t!("Cancel"),
                                None,
                                Btn::Ghost,
                                false,
                                true,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.close_add(cx))),
                        )
                        .child(div().flex_1())
                        .child(
                            button(
                                "add-open",
                                t!("Add and open a pane"),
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
                            button(
                                "add-ok",
                                t!("Add account"),
                                None,
                                Btn::Solid,
                                false,
                                !busy,
                                cx,
                            )
                            .when(!busy, |b| {
                                b.on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.finish(false, window, cx)
                                    }),
                                )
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

    #[test]
    fn notes_say_how_each_cli_signs_in() {
        assert_eq!(
            sign_in_note(AgentCli::Claude),
            "Sign in here, in your browser"
        );
        assert_eq!(home_dir_of(AgentCli::Codex), Some(".codex"));
        assert_eq!(home_dir_of(AgentCli::Gemini), None);
        assert!(sign_in_hint(AgentCli::Agy).is_some_and(|h| h.contains("terminal pane")));
        assert_eq!(sign_in_hint(AgentCli::Claude), None);
    }
}

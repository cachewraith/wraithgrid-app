//! The window's overlays: New pane (`NewPaneDialog.tsx`: Account → Folder → Start, launch args
//! and a branch of its own (a git worktree, #162) under More options), New project, a project's
//! settings, the command palette (`CommandPalette.tsx`: search panes, projects, accounts and
//! commands), quitting with agents running, and short questions. Each emits what was chosen;
//! the window carries it out.
//!
//! Every dialog keeps keyboard focus inside itself (`ModalFocus`), closes on Esc, fits the
//! window (scrolling when taller), and one that a stray click must not lose holds the backdrop
//! itself (`hold_backdrop`). Requests the window's own event enums can't carry yet go out as
//! separate events (`OpenAccounts`, `PinFolders`, `PaletteCommand`, `CreateRemoteProject`).

use crate::tokens::cpx;
use beekumi_i18n::{t, tn};
use std::time::Duration;

use beekumi_core::agent_cli::AgentCli;
use beekumi_core::args::{format_args, parse_args};
use beekumi_core::config::Config;
use beekumi_core::config::Pane;
use beekumi_core::git_url::{normalize_clone_url, repo_label};
use beekumi_core::paths::{contract_home, home_dir, new_worktrees_root, resolve_user_path};
use beekumi_core::shortcuts::binding_hint;
use beekumi_core::types::{PaneView, ShortcutId};
use beekumi_git::{
    add_worktree, clone_repo, repo_dir_name, valid_branch_name, GitCli, WorktreeFrom,
};
use gpui_kit::component::input::{self, Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use crate::folder_picker::Picking;

mod chat_search;
mod race;
mod saved;
mod switcher;
pub use chat_search::{ChatSearch, ChatSearchEvent};
pub use race::{RaceDialog, RaceDialogEvent, RaceTarget};
pub(crate) use saved::new_item as new_saved_item;
pub use saved::{Fill, FillEvent, SavedDialog, SavedEvent, SavedFill};
pub use switcher::{SwitcherEvent, WorkspaceSwitcher};

// ---- Shared pieces -------------------------------------------------------------------------

/// Keeps keyboard focus inside a modal (`Dialog.tsx`): its own handle on the first frame
/// (unless a field in it was focused when it was made), and back inside whenever focus has
/// left, so keys never reach the pane behind and Esc always closes it.
pub(crate) struct ModalFocus {
    handle: Option<FocusHandle>,
    frames: u8,
    child_first: bool,
}

impl ModalFocus {
    /// The dialog itself takes focus when it opens.
    pub fn new() -> Self {
        ModalFocus {
            handle: None,
            frames: 0,
            child_first: false,
        }
    }

    /// A field inside was focused when the dialog was made: leave it there.
    pub fn child_first() -> Self {
        ModalFocus {
            child_first: true,
            ..Self::new()
        }
    }

    /// After something drawn in the dialog's place (the folder picker) closes and focuses a
    /// field of the dialog again.
    pub fn refocus_child(&mut self) {
        self.frames = 0;
        self.child_first = true;
    }

    /// The handle to `track_focus` with; call once per render.
    pub fn keep(&mut self, window: &mut Window, cx: &mut App) -> FocusHandle {
        let handle = self.handle.get_or_insert_with(|| cx.focus_handle()).clone();
        if self.frames == 0 {
            self.frames = 1;
            if !self.child_first {
                window.focus(&handle, cx);
            }
        } else if !handle.contains_focused(window, cx) {
            window.focus(&handle, cx);
        }
        handle
    }
}

/// Draws a dialog that a click beside it must not close (signing in, a worktree being made)
/// on a clear layer of its own over the whole window, which takes those clicks before the
/// window's backdrop sees them. Placed like the window's overlay places dialogs.
pub(crate) fn hold_backdrop(content: AnyElement, window: &Window) -> AnyElement {
    let size = window.viewport_size();
    deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("held-backdrop")
                .occlude()
                .w(size.width)
                .h(size.height)
                .flex()
                .flex_col()
                .items_center()
                // The overlay's own top gap (shell.rs `overlay`), so holding it doesn't move it.
                .pt(cpx(64.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(content),
        ),
    )
    .with_priority(1)
    .into_any_element()
}

/// Opened from "No accounts yet" (New pane, New project): Accounts, with its import form
/// (`import`) or its add form ready (`setAccountsMode`).
pub struct OpenAccounts {
    pub import: bool,
}

/// The folder picker's pins changed: save them (`settings.pinnedFolders`).
pub struct PinFolders(pub Vec<String>);

/// A dialog's title row with its ✕ (`dlg-hd`).
fn header(
    title: impl Into<SharedString>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .text_size(cpx(16.))
                .line_height(cpx(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(
            crate::page::icon_shape(
                "dialog-close",
                t!("Close dialog (Esc)"),
                Some("Close"),
                28.,
                true,
                cx,
            )
            .tooltip(|window, cx| crate::tooltip::tip(t!("Close (Esc)")).build(window, cx))
            .on_click(on_close),
        )
}

/// A React `Icon<name>` (`icons.tsx`) at `size` px in `color`.
fn ic(name: &str, size: f32, color: Hsla) -> AnyElement {
    match crate::icons::named(name, cpx(size), color) {
        Some(svg) => svg.into_any_element(),
        None => div().size(cpx(size)).flex_none().into_any_element(),
    }
}

/// `--fill`, `--fill2` (`--sel`) and `--hair`: the text colour, faintly.
fn fill(theme: &gpui_kit::component::Theme) -> Hsla {
    theme.foreground.opacity(0.055)
}
fn fill2(theme: &gpui_kit::component::Theme) -> Hsla {
    theme.foreground.opacity(0.1)
}
fn hair(theme: &gpui_kit::component::Theme) -> Hsla {
    theme.foreground.opacity(0.08)
}

/// The frame every dialog is drawn in.
/// As tall as the window allows below the overlay's top gap; taller bodies scroll.
fn frame(
    id: &'static str,
    title: impl Into<SharedString>,
    width: f32,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let room = (window.viewport_size().height - cpx(114.)).max(cpx(160.));
    div()
        .id(id)
        .a11y_dialog(title)
        .w(cpx(width))
        .max_w(crate::page::fit(window))
        .max_h(room)
        .overflow_y_scroll()
        .px(cpx(20.))
        .py(cpx(16.))
        .flex()
        .flex_col()
        .gap(cpx(14.))
        .text_size(cpx(13.))
        .rounded(crate::tokens::r3())
        .bg(theme.popover)
        .shadow(crate::page::pop_shadow(cx))
}

/// A footer button. A disabled one is dimmed and takes no clicks.
fn button(
    id: &'static str,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    use crate::page::Btn;
    let kind = if primary { Btn::Primary } else { Btn::Ghost };
    crate::page::btn(id, label, None, kind, false, enabled, cx)
}

/// A hint line (`.hint`).
fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// An error line (`.hint.err`, `role="alert"`).
fn error_line(id: &'static str, text: String, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Alert)
        .aria_label(text.clone())
        .text_size(rems(0.8125))
        .text_color(cx.theme().danger)
        .child(text)
}

/// A field's label (`.lbl`).
fn label(text: &'static str, cx: &App) -> Div {
    div()
        .text_size(cpx(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().foreground)
        .child(text)
}

/// An account to pick (`np-acct`): its initial, name, CLI and whether it is signed in.
#[derive(Clone)]
struct AccountChoice {
    id: String,
    name: String,
    cli: AgentCli,
    config_dir: String,
    signed_in: bool,
    /// Its new panes can be chats, so there is a choice between the chat and the CLI.
    chat: bool,
}

fn account_choices(config: &Config) -> Vec<AccountChoice> {
    config
        .accounts
        .iter()
        .map(|a| AccountChoice {
            id: a.id.clone(),
            name: a.name.clone(),
            cli: a.cli,
            config_dir: a.config_dir.clone(),
            signed_in: a.signed_in,
            chat: a.signed_in && config.opens_chat(a.cli),
        })
        .collect()
}

/// An account in New chat's list (`np-acct`): its initial, name and CLI, a check when picked.
fn account_row(a: &AccountChoice, on: bool, enabled: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (hover, sel) = (fill(theme), fill2(theme));
    div()
        .id(SharedString::from(format!("acct-{}", a.id)))
        .role(Role::RadioButton)
        .aria_label(format!(
            "{} {}{}",
            a.name,
            a.cli.spec().provider_label,
            if a.signed_in {
                ""
            } else {
                t!(", not signed in")
            }
        ))
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex_none()
        .h(cpx(32.))
        .px(cpx(8.))
        .flex()
        .items_center()
        .gap(cpx(10.))
        .min_w_0()
        .rounded(crate::tokens::r2())
        .when(on, |d| d.bg(sel))
        .when(enabled && !on, |d| {
            d.child(crate::motion::glow(None, hover, crate::tokens::r2()))
        })
        .when(enabled, |d| d.cursor_pointer())
        .when(!enabled, |d| d.opacity(0.5))
        .child(crate::shell::provider_mark(
            a.cli.as_str(),
            &a.name,
            16.,
            cx,
        ))
        .child(
            div()
                .text_size(cpx(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(a.name.clone()),
        )
        .child(
            div()
                .text_size(cpx(12.))
                .text_color(theme.muted_foreground)
                .whitespace_nowrap()
                .child(a.cli.spec().provider_label),
        )
        .when(!a.signed_in, |d| {
            d.child(
                div()
                    .text_size(cpx(12.))
                    .text_color(theme.warning)
                    .whitespace_nowrap()
                    .child(t!("not signed in")),
            )
        })
        .child(div().flex_1())
        .when(on, |d| d.child(ic("Check", 14., theme.foreground)))
}

/// New chat's folder (`np-folder`): a filled row with its icon, the folder's name and parent,
/// its branch and "Change", which opens the folder picker.
fn folder_button(
    folder: &str,
    branch: Option<String>,
    bad: bool,
    on_change: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let shown = if folder.trim().is_empty() {
        "~"
    } else {
        folder.trim()
    };
    let (name, parent) = beekumi_core::folders::split_folder(shown);
    np_folder(
        "np-folder",
        t!("Folder {shown}. Change", shown = shown),
        name,
        beekumi_core::folders::middle_truncate(&parent, 48),
        branch,
        bad,
        true,
        true,
        cx,
    )
    .on_click(on_change)
}

/// `.np-folder`: the folder icon, a name (`.np-fn`) and a quieter line after it (`.np-fp`),
/// a branch, "Change"; dimmed while it can't be used (the caller adds the click then).
#[allow(clippy::too_many_arguments)]
fn np_folder(
    id: &'static str,
    aria: String,
    name: String,
    detail: String,
    branch: Option<String>,
    bad: bool,
    change: bool,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (bg, bg_hover) = (fill(theme), fill2(theme));
    div()
        .id(id)
        .a11y_button(aria)
        .flex_none()
        .h(cpx(32.))
        .px(cpx(10.))
        .flex()
        .items_center()
        .gap(cpx(8.))
        .min_w_0()
        .rounded(crate::tokens::r2())
        .bg(bg)
        .when(bad, |d| {
            d.border_1().border_color(theme.danger.opacity(0.55))
        })
        .when(enabled, |d| {
            d.cursor_pointer()
                .child(crate::motion::glow(None, bg_hover, crate::tokens::r2()))
        })
        .when(!enabled, |d| d.opacity(0.6))
        .child(ic("Folder", 14., theme.muted_foreground))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_baseline()
                .gap(cpx(8.))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_none()
                        .text_size(cpx(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(name),
                )
                .when(!detail.is_empty(), |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(cpx(12.))
                            .text_color(theme.muted_foreground)
                            .child(detail),
                    )
                }),
        )
        .children(branch.map(|b| branch_badge(&b, cx)))
        .when(change, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(cpx(12.))
                    .text_color(theme.muted_foreground)
                    .child(t!("Change")),
            )
        })
}

/// The chosen folder, checked off the UI thread: it exists, and its git branch.
#[derive(Clone)]
struct FolderCheck {
    folder: String,
    branch: Option<String>,
    error: Option<String>,
}

/// Checks `folder` a moment after typing stops; `done` gets the result if it is still the
/// folder in the field.
fn check_folder<T: 'static>(
    folder: String,
    cx: &mut Context<T>,
    done: fn(&mut T, FolderCheck, &mut Context<T>),
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
        let f = folder.clone();
        let listed = cx
            .background_spawn(async move { beekumi_core::folders::list_folder(&f, &home_dir()) })
            .await;
        let check = match listed.result {
            Ok(l) => FolderCheck {
                folder,
                branch: l.branch,
                error: None,
            },
            Err(e) => FolderCheck {
                folder,
                branch: None,
                error: Some(e),
            },
        };
        let _ = this.update(cx, |this, cx| done(this, check, cx));
    })
}

/// The git branch badge after a folder field (`np-br`).
fn branch_badge(branch: &str, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex_shrink_0()
        .max_w(cpx(160.))
        .px(cpx(7.))
        .py(px(1.))
        .flex()
        .items_center()
        .gap(cpx(4.))
        .text_size(cpx(12.))
        .text_color(theme.muted_foreground)
        .child(ic("Branch", 12., theme.muted_foreground))
        .child(div().min_w_0().truncate().child(branch.to_string()))
}

/// The folder field and its "Choose…" button (the in-app picker), with the folder's branch.
fn folder_row(
    folder: &Entity<InputState>,
    branch: Option<String>,
    on_choose: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(crate::page::field(folder, false, false, cx)),
        )
        .children(branch.map(|b| branch_badge(&b, cx)))
        .child(
            crate::page::btn(
                "choose-folder",
                t!("Choose…"),
                None,
                crate::page::Btn::Plain,
                false,
                true,
                cx,
            )
            .a11y_button(t!("Choose a folder"))
            .on_click(on_choose),
        )
}

// ---- New pane ------------------------------------------------------------------------------

pub enum NewPaneEvent {
    Start {
        account: Option<String>,
        cwd: String,
        args: Vec<String>,
        /// A chat, else the CLI itself in a terminal.
        chat: bool,
        /// The project's "Work on a new branch" to remember (#162); None from the Git menu.
        worktree_panes: Option<bool>,
    },
    /// The folder picker's pins changed: save them (`settings.pinnedFolders`).
    PinFolders(Vec<String>),
    Cancel,
}

pub struct NewPaneDialog {
    focus: ModalFocus,
    accounts: Vec<AccountChoice>,
    account: Option<String>,
    /// "Open a plain shell instead".
    shell: bool,
    /// "Open as": the CLI itself in a terminal, not a chat.
    as_cli: bool,
    folder: Entity<InputState>,
    args: Entity<InputState>,
    /// Recent folders, home as `~`.
    recent: Vec<String>,
    more: bool,
    error: Option<String>,
    shell_name: String,
    /// "Work on a new branch (git worktree)", and that branch's name.
    worktree: bool,
    branch: Entity<InputState>,
    /// Opened from the Git menu for a pane (`branchFrom`): not remembered for the project.
    branch_from: bool,
    /// Settings → Git: what a suggested branch starts with (`branchPrefix`) and where new
    /// worktrees go (`worktreeFolder`, empty for `~/.beekumi/worktrees`).
    branch_prefix: String,
    worktree_folder: String,
    /// The project runs on another machine: its folder is there, so nothing is checked here
    /// and no worktree is made.
    remote: bool,
    busy: bool,
    check: Option<FolderCheck>,
    _check: Option<Task<()>>,
    picking: Picking,
    _subscriptions: Vec<Subscription>,
}

/// A branch name to start from, free in practice: `task-1105-0942` (month, day, time).
pub fn suggest_branch<Tz: chrono::TimeZone>(now: chrono::DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    now.format("task-%m%d-%H%M").to_string()
}

impl NewPaneDialog {
    /// Opened for one account (Accounts' "Open a pane"): it starts picked.
    pub(crate) fn pick_account(&mut self, id: String, cx: &mut Context<Self>) {
        if self.accounts.iter().any(|a| a.id == id) {
            self.account = Some(id);
            self.shell = false;
            cx.notify();
        }
    }

    pub fn new(config: &Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let project = config.active();
        let s = &config.settings;
        // The project's own defaults come first, then the app-wide ones.
        let account = [
            project.account_id.as_ref(),
            s.default_account_id.as_ref(),
            config.accounts.first().map(|a| &a.id),
        ]
        .into_iter()
        .flatten()
        .find(|id| config.account(id).is_some())
        .cloned();
        let folder = if !project.folder.is_empty() {
            project.folder.clone()
        } else {
            config
                .recent_folders
                .first()
                .cloned()
                .unwrap_or_else(|| s.default_cwd.clone())
        };
        let home = home_dir().to_string_lossy().into_owned();
        let folder_state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Folder"))
                .default_value(contract_home(&folder, &home))
        });
        let args_state = cx.new(|cx| InputState::new(window, cx).placeholder("--resume"));
        let remote = project.machine_id.is_some();
        let pref = |k: &str| {
            s.prefs
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let (branch_prefix, worktree_folder) = (pref("branchPrefix"), pref("worktreeFolder"));
        // Settings → New chats work on a new branch: on unless the project says otherwise.
        let worktree = (project.worktree_panes || pref("newChatWhere") == "worktree") && !remote;
        let branch_state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("feat/rate-limit")
                .default_value(if worktree {
                    format!("{branch_prefix}{}", suggest_branch(chrono::Local::now()))
                } else {
                    String::new()
                })
        });
        let mut subs: Vec<Subscription> = [&args_state, &branch_state]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event: &InputEvent, _, cx| {
                    if let InputEvent::Change = event {
                        this.error = None;
                        cx.notify();
                    }
                })
            })
            .collect();
        subs.push(cx.subscribe_in(
            &folder_state,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.error = None;
                    this.recheck(cx);
                }
            },
        ));
        let shell_name = if s.shell_path.is_empty() {
            if cfg!(windows) {
                "PowerShell".into()
            } else {
                "$SHELL".into()
            }
        } else {
            s.shell_path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(&s.shell_path)
                .to_string()
        };
        let mut dialog = NewPaneDialog {
            // The folder is a button that opens the picker (`np-folder`): the dialog itself
            // takes the keys, so Enter starts and Esc cancels.
            focus: ModalFocus::new(),
            accounts: account_choices(config),
            shell: config.accounts.is_empty(),
            as_cli: !config.new_as_chat(),
            account,
            folder: folder_state,
            args: args_state,
            recent: config
                .recent_folders
                .iter()
                .map(|f| contract_home(f, &home))
                .collect(),
            more: config.accounts.is_empty(),
            error: None,
            shell_name,
            worktree,
            branch: branch_state,
            branch_from: false,
            branch_prefix,
            worktree_folder,
            remote,
            busy: false,
            check: None,
            _check: None,
            picking: Picking::new(config),
            _subscriptions: subs,
        };
        dialog.recheck(cx);
        dialog
    }

    /// Set up from the Git menu (#162): that pane's folder and account, a new branch suggested,
    /// so Enter starts it.
    pub fn branch_from(
        &mut self,
        pane: &Pane,
        config: &Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pane.shell {
            self.shell = true;
        } else if let Some(id) = pane
            .account_id
            .as_ref()
            .filter(|id| config.account(id).is_some())
        {
            self.shell = false;
            self.as_cli = pane.view == PaneView::Terminal;
            self.account = Some(id.clone());
        }
        let home = home_dir().to_string_lossy().into_owned();
        let folder = contract_home(&pane.cwd, &home);
        self.folder
            .update(cx, |s, cx| s.set_value(folder, window, cx));
        let branch = format!(
            "{}{}",
            self.branch_prefix,
            suggest_branch(chrono::Local::now())
        );
        self.branch
            .update(cx, |s, cx| s.set_value(branch, window, cx));
        self.worktree = true;
        self.branch_from = true;
        self.more = true;
        self.recheck(cx);
        window.focus(&self.branch.focus_handle(cx), cx);
        self.focus.refocus_child();
        cx.notify();
    }

    fn folder_text(&self, cx: &App) -> String {
        self.folder.read(cx).value().trim().to_string()
    }

    fn recheck(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder_text(cx);
        if self.remote || folder.is_empty() {
            self._check = None;
            self.check = None;
            return cx.notify();
        }
        self._check = Some(check_folder(folder, cx, |this: &mut Self, c, cx| {
            this.check = Some(c);
            cx.notify();
        }));
        cx.notify();
    }

    /// The check of the folder now in the field, once it has come back.
    fn folder_check(&self, cx: &App) -> Option<&FolderCheck> {
        let folder = self.folder_text(cx);
        self.check.as_ref().filter(|c| c.folder == folder)
    }

    fn can_start(&self, cx: &App) -> bool {
        !self.busy
            && !self.folder_text(cx).is_empty()
            && self.folder_check(cx).is_none_or(|c| c.error.is_none())
            && (self.shell || self.account.is_some())
            && (!self.worktree || !self.branch.read(cx).value().trim().is_empty())
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if !self.can_start(cx) {
            return;
        }
        let folder = self.folder_text(cx);
        let args = if self.shell {
            vec![]
        } else {
            parse_args(&self.args.read(cx).value())
        };
        let account = if self.shell {
            None
        } else {
            self.account.clone()
        };
        let chat = !self.as_cli;
        let worktree_panes = (!self.branch_from && !self.remote).then_some(self.worktree);
        if self.remote {
            // The folder is on the other machine: its host says if it is missing.
            return cx.emit(NewPaneEvent::Start {
                account,
                cwd: folder,
                args,
                chat,
                worktree_panes,
            });
        }
        let branch = self
            .worktree
            .then(|| self.branch.read(cx).value().trim().to_string());
        self.busy = branch.is_some();
        self.error = None;
        let chosen_root = self.worktree_folder.clone();
        cx.notify();
        // Off the UI thread: the folder is checked again, then the worktree made, if asked.
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_spawn(async move {
                    let home = home_dir();
                    let dir = resolve_user_path(&folder, &home);
                    match std::fs::metadata(&dir) {
                        Ok(m) if m.is_dir() => {}
                        Ok(_) => return Err(t!("Not a folder: {folder}", folder = folder)),
                        Err(_) => return Err(t!("Folder not found: {folder}", folder = folder)),
                    }
                    let Some(branch) = branch else {
                        return Ok(folder);
                    };
                    let root = new_worktrees_root(&home, &chosen_root)?;
                    add_worktree(
                        &GitCli::default(),
                        &dir,
                        &branch,
                        &root,
                        false,
                        WorktreeFrom::New,
                    )
                    .map(|dir| contract_home(&dir.to_string_lossy(), &home.to_string_lossy()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match made {
                    Ok(cwd) => cx.emit(NewPaneEvent::Start {
                        account,
                        cwd,
                        args,
                        chat,
                        worktree_panes,
                    }),
                    Err(e) => this.fail(e, cx),
                }
            });
        })
        .detach();
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    fn set_folder(&mut self, folder: String, window: &mut Window, cx: &mut Context<Self>) {
        self.folder
            .update(cx, |s, cx| s.set_value(folder, window, cx));
        self.recheck(cx);
    }

    /// `worktreeRootLabel`: the chosen worktree folder without a trailing slash, or the usual.
    fn worktree_root_label(&self) -> String {
        beekumi_core::paths::worktree_root_label(&self.worktree_folder)
    }

    /// What Start will run, as the Electron dialog shows it.
    fn will_run(&self, cx: &App) -> String {
        let folder = self.folder.read(cx).value().to_string();
        let folder = if folder.trim().is_empty() {
            "<folder>".to_string()
        } else {
            folder
        };
        let branch = self.branch.read(cx).value().trim().to_string();
        let run_in = if self.worktree && !branch.is_empty() {
            format!("{}/…/{branch}", self.worktree_root_label())
        } else {
            folder.clone()
        };
        let account = self
            .account
            .as_ref()
            .and_then(|id| self.accounts.iter().find(|a| &a.id == id));
        match account.filter(|_| !self.shell) {
            None if self.shell => format!("cd {folder} && {}", self.shell_name),
            None => "<account>".into(),
            Some(a) => {
                let spec = a.cli.spec();
                let env = spec
                    .config_dir_var
                    .map(|v| format!("{v}={} ", a.config_dir))
                    .unwrap_or_default();
                let args = parse_args(&self.args.read(cx).value());
                let args = if args.is_empty() {
                    String::new()
                } else {
                    format!(" {}", format_args(&args))
                };
                format!("{env}{}{args}   (in {run_in})", spec.bin)
            }
        }
    }
}

impl EventEmitter<NewPaneEvent> for NewPaneDialog {}
impl EventEmitter<OpenAccounts> for NewPaneDialog {}

impl Focusable for NewPaneDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.folder.focus_handle(cx)
    }
}

impl Render for NewPaneDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(picker) = self.picking.picker.clone() {
            self.focus.refocus_child();
            return picker.into_any_element();
        }
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let accounts: AnyElement = if self.accounts.is_empty() {
            div()
                .p_2()
                .rounded(crate::tokens::r2())
                .bg(fill(&theme))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_size(rems(0.8125))
                .child(t!("No accounts yet. An agent pane needs one."))
                .child(
                    button("np-import", t!("Import ~/.claude"), false, true, cx).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(OpenAccounts { import: true })),
                    ),
                )
                .child(
                    button("np-add-account", t!("Add account"), false, true, cx).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(OpenAccounts { import: false })),
                    ),
                )
                .into_any_element()
        } else {
            let shell = self.shell;
            div()
                .id("np-accts")
                .role(Role::RadioGroup)
                .aria_label(t!("Account"))
                .max_h(cpx(208.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(cpx(2.))
                .children(self.accounts.iter().map(|a| {
                    let id = a.id.clone();
                    let on = !shell && self.account.as_ref() == Some(&a.id);
                    account_row(a, on, !shell, cx).when(!shell, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.account = Some(id.clone());
                            cx.notify();
                        }))
                    })
                }))
                .into_any_element()
        };
        let current = self.folder_text(cx);
        let hover = fill(&theme);
        let recent = self
            .recent
            .iter()
            .filter(|f| **f != current)
            .take(4)
            .enumerate()
            .map(|(i, f)| {
                let folder = f.clone();
                let (name, parent) = beekumi_core::folders::split_folder(f);
                div()
                    .id(SharedString::from(format!("recent-{i}")))
                    .a11y_button(f.clone())
                    .px(cpx(10.))
                    .py(cpx(4.))
                    .rounded(crate::tokens::r2())
                    .flex()
                    .items_baseline()
                    .gap(cpx(8.))
                    .min_w_0()
                    .cursor_pointer()
                    .child(crate::motion::glow(None, hover, crate::tokens::r2()))
                    .child(div().flex_none().text_size(cpx(13.)).child(name))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(cpx(12.))
                            .text_color(theme.muted_foreground)
                            .child(beekumi_core::folders::middle_truncate(&parent, 56)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_folder(folder.clone(), window, cx);
                    }))
            })
            .collect::<Vec<_>>();
        let title = if self.branch_from {
            t!("New pane on a new branch")
        } else if !self.shell {
            t!("New chat")
        } else {
            t!("New pane")
        };
        let can_start = self.can_start(cx);
        let check = self.folder_check(cx).cloned();
        let more_on = [
            (!self.args.read(cx).value().trim().is_empty() && !self.shell).then_some("args"),
            self.shell.then_some("shell"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let busy = self.busy;
        let cli = self.chat_or_cli();
        // A branch of its own needs a git folder on this machine.
        let placed =
            !self.remote && (self.worktree || check.as_ref().is_some_and(|c| c.branch.is_some()));
        let folder_field = div()
            .flex()
            .flex_col()
            .gap(cpx(6.))
            .child(label(t!("Folder"), cx))
            .child(folder_button(
                &current,
                check.as_ref().and_then(|c| c.branch.clone()),
                check.as_ref().is_some_and(|c| c.error.is_some()),
                cx.listener(|this, _, window, cx| {
                    let folder = this.folder.clone();
                    Picking::open(
                        &folder,
                        |d: &mut Self| &mut d.picking,
                        |pins, cx| cx.emit(NewPaneEvent::PinFolders(pins)),
                        this,
                        window,
                        cx,
                    )
                }),
                cx,
            ))
            .when_some(check.and_then(|c| c.error), |d, e| {
                d.child(error_line("np-folder-error", e, cx))
            })
            .when(self.remote, |d| {
                d.child(hint(
                    t!("This project runs on another machine: the folder is there."),
                    cx,
                ))
            })
            .when(!recent.is_empty(), |d| {
                d.child(div().flex().flex_col().gap(px(1.)).children(recent))
            });
        let (mu, fg) = (theme.muted_foreground, theme.foreground);
        // `np-more-i`: turned up while closed, as in the React dialog.
        let more_open = self.more;
        let chevron = crate::icons::named("Chevron", cpx(14.), mu).map(|svg| {
            crate::motion::turn(
                "np-more-chev",
                more_open,
                svg,
                -std::f32::consts::FRAC_PI_2,
                0.,
            )
        });
        let more = div()
            .id("more")
            .role(Role::Button)
            .aria_label(t!("More options"))
            .aria_expanded(self.more)
            .flex()
            .items_center()
            .gap(cpx(6.))
            .pl(cpx(2.))
            .pr(cpx(6.))
            .py(cpx(4.))
            .text_size(cpx(13.))
            .text_color(mu)
            .cursor_pointer()
            .hover(|d| d.text_color(fg))
            .children(chevron)
            .child(t!("More options"))
            .when(!self.more && !more_on.is_empty(), |d| {
                d.child(div().text_color(fg).child(more_on))
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.more = !this.more;
                cx.notify();
            }));
        let body = div()
            .px(cpx(20.))
            .pt(cpx(6.))
            .pb(cpx(16.))
            .flex()
            .flex_col()
            .gap(cpx(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(cpx(6.))
                    .child(label(t!("Account"), cx))
                    .child(accounts),
            )
            .children(cli.map(|cli| self.view_option(cli, cx)))
            .child(folder_field)
            .when(placed, |d| d.child(self.place_option(cx)))
            .child(div().flex().child(more))
            .children({
                // `np-in` 0.14s: the options come in as they open.
                let section = crate::motion::folding("np-more", self.more).then(|| {
                    let opts = div()
                        .id("np-more-bd")
                        .flex()
                        .flex_col()
                        .gap(cpx(16.))
                        .mt(cpx(-6.));
                    self.more_options(opts, cx)
                });
                crate::motion::reveal("np-more", self.more, move || div().children(section))
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line("np-error", e, cx))
            });
        let footer = div()
            .px(cpx(20.))
            .py(cpx(12.))
            .border_t_1()
            .border_color(hair(&theme))
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_size(cpx(13.))
                    .text_color(mu)
                    .child(t!("Enter to start · Esc to cancel")),
            )
            .child(
                button("cancel", t!("Cancel"), false, true, cx)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(NewPaneEvent::Cancel))),
            )
            .child(
                button(
                    "start",
                    if self.busy {
                        t!("Creating worktree…")
                    } else if self.as_cli && cli.is_some() {
                        t!("Open the CLI")
                    } else if !self.shell {
                        t!("Start chat")
                    } else {
                        t!("Create pane")
                    },
                    true,
                    can_start,
                    cx,
                )
                .when(can_start, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.start(cx)))
                }),
            );
        let dialog = frame("new-pane-dialog", title, 480., window, cx)
            .p_0()
            .gap_0()
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => cx.emit(NewPaneEvent::Cancel),
                    // Enter anywhere in it starts (a one-line field passes Enter on).
                    "enter" => this.start(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .pl(cpx(20.))
                    .pr(cpx(12.))
                    .pt(cpx(14.))
                    .pb(cpx(6.))
                    .child(header(
                        title,
                        cx.listener(|_, _, _, cx| cx.emit(NewPaneEvent::Cancel)),
                        cx,
                    )),
            )
            .child(body)
            .child(footer)
            .into_any_element();
        // A worktree being made must not be lost to a click beside the dialog.
        if busy {
            hold_backdrop(dialog, window)
        } else {
            dialog
        }
    }
}

impl NewPaneDialog {
    /// Launch args, a branch of its own (#162), a plain shell instead, and what will run.
    fn more_options(&self, d: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let shell = self.shell;
        let quick = |id: &'static str, text: &'static str, cx: &mut Context<Self>| {
            crate::page::btn(id, text, None, crate::page::Btn::Plain, true, !shell, cx)
                .font_family(crate::terminal::mono(cx))
                .when(!shell, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| {
                        this.args.update(cx, |s, cx| s.set_value(text, window, cx));
                        cx.notify();
                    }))
                })
        };
        let d = d
            .child(label(t!("Launch args (optional)"), cx))
            .child(
                div()
                    .when(shell, |d| d.opacity(0.45))
                    .child(crate::page::field(&self.args, true, false, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(quick("np-resume", "--resume", cx))
                    .child(quick("np-continue", "-c", cx))
                    .child(hint(t!("Continue the last conversation with -c."), cx)),
            );
        d.child(
            toggle_row(
                "np-shell",
                t!("Open a plain shell instead"),
                t!(
                    "Runs {shell_name} in the same folder.",
                    shell_name = self.shell_name
                ),
                self.shell,
                cx,
            )
            .when(!self.accounts.is_empty(), |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.shell = !this.shell;
                    cx.notify();
                }))
            }),
        )
        .child(label(t!("Will run"), cx))
        .child(
            div()
                .p_2()
                .rounded(crate::tokens::r2())
                .bg(fill(&theme))
                .text_xs()
                .font_family(crate::terminal::mono(cx))
                .child(self.will_run(cx)),
        )
    }

    /// The picked account's CLI, when it can be opened as a chat or as itself. A machine's
    /// project only has terminals.
    fn chat_or_cli(&self) -> Option<AgentCli> {
        let id = self
            .account
            .as_ref()
            .filter(|_| !self.shell && !self.remote)?;
        let account = self.accounts.iter().find(|a| &a.id == id)?;
        account.chat.then_some(account.cli)
    }

    /// "Open as": Beekumi's chat, or the CLI's own screen in a terminal.
    fn view_option(&self, cli: AgentCli, cx: &mut Context<Self>) -> Div {
        let on = self.as_cli;
        let seg = |id: &'static str, text: String, as_cli: bool, cx: &mut Context<Self>| {
            crate::settings::screen::seg_item(id, text, on == as_cli, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.as_cli = as_cli;
                    cx.notify();
                },
            ))
        };
        let name = cli.spec().provider_label;
        div()
            .flex()
            .flex_col()
            .gap(cpx(6.))
            .child(label(t!("Open as"), cx))
            .child(
                div().flex().child(
                    crate::settings::screen::seg_track(cx)
                        .id("np-view")
                        .role(Role::RadioGroup)
                        .aria_label(t!("Open as"))
                        .child(seg("np-chat", t!("Chat").into(), false, cx))
                        .child(seg("np-cli", t!("{name} CLI", name = name), true, cx)),
                ),
            )
            .child(hint(
                if on {
                    t!("{name}'s own screen, in a terminal tab.", name = name)
                } else {
                    t!(
                        "Beekumi's view of the conversation, with {name} behind it.",
                        name = name
                    )
                },
                cx,
            ))
    }

    /// Where the chat works: the folder itself, or a git worktree on a branch of its own
    /// (#162), with the branch's name.
    fn place_option(&self, cx: &mut Context<Self>) -> Div {
        let seg = |id: &'static str, text: &'static str, on: bool, cx: &mut Context<Self>| {
            crate::settings::screen::seg_item(id, text, on, cx).when(!on, |d| {
                d.on_click(cx.listener(|this, _, window, cx| this.turn_worktree(window, cx)))
            })
        };
        let on = self.worktree;
        div()
            .flex()
            .flex_col()
            .gap(cpx(6.))
            .child(label(t!("Where it works"), cx))
            .child(
                div().flex().child(
                    crate::settings::screen::seg_track(cx)
                        .id("np-place")
                        .role(Role::RadioGroup)
                        .aria_label(t!("Where it works"))
                        .child(seg("np-in-folder", t!("In the folder itself"), !on, cx))
                        .child(seg("np-worktree", t!("On its own branch"), on, cx)),
                ),
            )
            .when(on, |d| {
                d.child(crate::page::field(&self.branch, true, false, cx))
                    .child(hint(
                        t!("A git worktree off the folder's current commit, in {worktree_root_label}.{branch_from}", worktree_root_label = self.worktree_root_label(), branch_from = if self.branch_from {
                                String::new() } else { format!(" {}", t!("New panes in this project start this way until you turn it off.")) }),
                        cx,
                    ))
            })
    }

    fn turn_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.worktree && self.branch.read(cx).value().trim().is_empty() {
            let branch = format!(
                "{}{}",
                self.branch_prefix,
                suggest_branch(chrono::Local::now())
            );
            self.branch
                .update(cx, |s, cx| s.set_value(branch, window, cx));
        }
        self.worktree = !self.worktree;
        self.error = None;
        // Shown now: its name is next, and Enter there starts.
        if self.worktree {
            window.focus(&self.branch.focus_handle(cx), cx);
        }
        cx.notify();
    }
}

/// A row with a title, its explanation and a switch (`.trow`).
fn toggle_row(
    id: &'static str,
    title: &'static str,
    explain: String,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    div()
        .id(id)
        .role(Role::Switch)
        .aria_label(title)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex()
        .items_center()
        .gap_3()
        .cursor_pointer()
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(explain),
                ),
        )
        .child(
            crate::switch::Switch::new(SharedString::from(format!("{id}-sw")))
                .color(crate::theme::accent(cx))
                .checked(on),
        )
}

// ---- Command palette -----------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum PaletteAction {
    FocusPane {
        workspace: String,
        pane: String,
    },
    Project(String),
    /// "Preview: open for <project>".
    Preview(String),
    NewPane,
    NewTerminal,
    ToggleZoom,
    ClosePane,
    Settings,
    Accounts,
    Changes,
    Usage,
    Mods,
    Scheduled,
    /// The focused pane's branch (#162).
    SwitchBranch,
    BranchPane,
    OpenBranch,
    Shortcuts,
}

/// The palette's commands beyond `PaletteAction` (`CommandPalette.tsx`), sent as their own
/// event for the window to carry out.
#[derive(Clone, Debug, PartialEq)]
pub enum PaletteCommand {
    NewProject,
    /// Start a project's team, or stop it while its agents run (#79).
    Team {
        workspace: String,
        start: bool,
    },
    NewScheduledJob,
    ToggleSidebar,
    /// Switch light/dark theme (`dark`: to dark).
    SetTheme {
        dark: bool,
    },
    /// "New claude pane as <account>", in the most recent folder.
    NewPaneAs {
        account: String,
        cwd: String,
    },
    /// The focused chat (`CommandPalette.tsx`): pin or unpin, settle, back to the list, or
    /// snooze until a preset's time (ms).
    /// "Race this prompt…", and a race's page ("Race: compare N runners").
    Race,
    OpenRace(String),
    Fork(String),
    /// "Save what this chat learned" to its folder's project memory.
    Learn(String),
    TogglePin(String),
    Settle(String),
    Wake(String),
    Snooze(String, i64),
    /// "Stop running process": Ctrl+C to a pty (a chat's drawer or the focused terminal),
    /// and "Force stop" once it outlived that (#207).
    StopProcess(String),
    ForceStop(String),
    /// "Switch project…": the project switcher (`WorkspaceSwitcher`, #223).
    SwitchProject,
    /// "Search in all chats…" (`dialogs/chat_search.rs`, #278).
    SearchChats,
    /// "Layout: 3×2 grid": the active project's panes into a preset (#227).
    Layout(beekumi_core::layout::Preset),
    /// "Run action: {name}": a project action in a new terminal (#226).
    RunAction {
        workspace: String,
        action: String,
    },
    /// A saved prompt or command by its id, and the list of them (#279, `saved.rs`).
    RunSaved(String),
    Saved,
    /// "Running processes…": the Running screen.
    Running,
    /// "Import a session from claude/codex…": the project page at its CLI sessions.
    CliSessions,
    /// "MCP servers": Settings → MCP servers.
    Mcp,
    /// A plugin's command, its side panel, and Settings → Plugins (#290).
    Plugin {
        plugin: String,
        command: String,
    },
    PluginPanel(String),
    Plugins,
}

/// A preset's icon in `icons.tsx` (`PRESET_ICON`).
pub(crate) fn preset_icon(p: beekumi_core::layout::Preset) -> &'static str {
    use beekumi_core::layout::Preset;
    match p {
        Preset::One => "Preset1",
        Preset::Two => "Preset2",
        Preset::Four => "Preset4",
        Preset::Three => "Preset3",
        Preset::Six => "Preset6",
    }
}

/// The focused chat, as the palette offers its commands.
pub struct PaletteChat {
    pub id: String,
    pub title: String,
    pub project: String,
    pub pinned: bool,
    /// A chat view (not a terminal): it can be forked.
    pub chat: bool,
    /// Settled or snoozed: the palette offers "Back to the list".
    pub snoozed: bool,
    pub settled: bool,
    /// The snooze presets from now: label and wake time (ms), and that time as written.
    pub snooze: Vec<(String, i64, String)>,
}

/// What a palette row does.
#[derive(Clone, PartialEq)]
enum Does {
    Run(PaletteAction),
    Command(PaletteCommand),
    /// "Snooze chat…": the list becomes that chat's snooze presets.
    SnoozeMenu,
}

pub enum PaletteEvent {
    Run(PaletteAction),
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Panes,
    Saved,
    Commands,
    Plugins,
    Projects,
    Accounts,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Group::Panes => t!("Panes"),
            Group::Saved => t!("Saved"),
            Group::Commands => t!("Commands"),
            Group::Plugins => t!("Plugins"),
            Group::Projects => t!("Projects"),
            Group::Accounts => t!("Accounts"),
        }
    }
}

/// What a palette row shows before its label (`cp-ic`).
#[derive(Clone)]
enum Mark {
    /// A React `Icon<name>`.
    Icon(&'static str),
    /// An account's CLI (its mark), with the account's name.
    Account(&'static str, String),
    /// A project's own icon (`ProjectIcon`), the folder when it has none.
    Project(String),
    /// A file's icon, by its name.
    File(String),
}

struct Item {
    group: Group,
    label: String,
    detail: String,
    action: Does,
    mark: Mark,
    /// Its shortcut, as written (`kbd`).
    hint: String,
}

/// The icon React's palette gives a row (`CommandPalette.tsx`).
fn mark_for(action: &Does) -> Mark {
    let name = match action {
        Does::Run(a) => match a {
            PaletteAction::FocusPane { .. } => "Chat",
            PaletteAction::Project(_) => "Folder",
            PaletteAction::Preview(_) => "Globe",
            PaletteAction::NewPane => "Compose",
            PaletteAction::NewTerminal => "Terminal",
            PaletteAction::ToggleZoom => "Zoom",
            PaletteAction::ClosePane => "Close",
            PaletteAction::Settings => "Settings",
            PaletteAction::Accounts => "UserPlus",
            PaletteAction::Changes => "Diff",
            PaletteAction::Usage => "Gauge",
            PaletteAction::Mods => "Mods",
            PaletteAction::Scheduled => "Clock",
            PaletteAction::SwitchBranch | PaletteAction::BranchPane | PaletteAction::OpenBranch => {
                "Branch"
            }
            PaletteAction::Shortcuts => "Keyboard",
        },
        Does::Command(c) => match c {
            PaletteCommand::NewProject => "Folder",
            PaletteCommand::Team { start: true, .. } => "Play",
            PaletteCommand::Team { start: false, .. } => "Stop",
            PaletteCommand::NewScheduledJob => "Clock",
            PaletteCommand::ToggleSidebar => "Sidebar",
            PaletteCommand::SetTheme { dark: true } => "Moon",
            PaletteCommand::SetTheme { dark: false } => "Sun",
            PaletteCommand::NewPaneAs { .. } => "Chat",
            PaletteCommand::Race | PaletteCommand::OpenRace(_) => "Race",
            PaletteCommand::Fork(_) => "Fork",
            PaletteCommand::Learn(_) => "Bookmark",
            PaletteCommand::TogglePin(_) => "Pin",
            PaletteCommand::Settle(_) => "Settle",
            PaletteCommand::Wake(_) => "ArrowUp",
            PaletteCommand::Snooze(..) => "Snooze",
            PaletteCommand::StopProcess(_) | PaletteCommand::ForceStop(_) => "Stop",
            PaletteCommand::Layout(p) => preset_icon(*p),
            PaletteCommand::SwitchProject => "Sidebar",
            PaletteCommand::SearchChats => "Search",
            PaletteCommand::RunAction { .. } => "Terminal",
            PaletteCommand::RunSaved(_) | PaletteCommand::Saved => "Bookmark",
            PaletteCommand::Running => "Activity",
            PaletteCommand::CliSessions => "Import",
            PaletteCommand::Mcp => "Server",
            PaletteCommand::Plugin { .. } | PaletteCommand::Plugins => "Plug",
            PaletteCommand::PluginPanel(_) => "SideChat",
        },
        Does::SnoozeMenu => "Snooze",
    };
    Mark::Icon(name)
}

/// The shortcut a row's command has in the keymap, as written ("Ctrl+Shift+N").
fn hint_for(action: &Does, keys: &[(ShortcutId, String)]) -> String {
    let id = match action {
        Does::Run(PaletteAction::NewPane) => ShortcutId::NewPane,
        Does::Run(PaletteAction::Changes) => ShortcutId::Diff,
        Does::Run(PaletteAction::Shortcuts) => ShortcutId::Shortcuts,
        Does::Run(PaletteAction::Settings) => ShortcutId::Settings,
        Does::Run(PaletteAction::ToggleZoom) => ShortcutId::ToggleZoom,
        Does::Run(PaletteAction::ClosePane) => ShortcutId::ClosePane,
        Does::Command(PaletteCommand::ToggleSidebar) => ShortcutId::ToggleSidebar,
        Does::Command(PaletteCommand::SearchChats) => ShortcutId::SearchChats,
        _ => return String::new(),
    };
    keys.iter()
        .find(|(i, _)| *i == id)
        .map(|(_, h)| h.clone())
        .unwrap_or_default()
}

/// The active project's actions (`CommandPalette.tsx`): each opens a terminal in its folder that
/// runs the command.
fn action_items(ws: &beekumi_core::config::Workspace) -> Vec<Item> {
    ws.actions
        .iter()
        .map(|a| {
            let action = Does::Command(PaletteCommand::RunAction {
                workspace: ws.id.clone(),
                action: a.id.clone(),
            });
            Item {
                group: Group::Commands,
                label: t!("Run action: {name}", name = a.name),
                detail: a.command.clone(),
                mark: mark_for(&action),
                hint: String::new(),
                action,
            }
        })
        .collect()
}

/// The focused chat's palette rows, and the snooze presets' rows for "Snooze chat…"'s second
/// step (`CommandPalette.tsx`, `snoozeItemsFor`).
fn chat_items(chat: PaletteChat) -> (Vec<Item>, Vec<Item>) {
    let command = |label: String, detail: String, action: Does| Item {
        group: Group::Commands,
        label,
        detail,
        mark: mark_for(&action),
        hint: String::new(),
        action,
    };
    let id = chat.id.clone();
    let pin = command(
        if chat.pinned {
            t!("Unpin chat: {title}", title = chat.title)
        } else {
            t!("Pin chat: {title}", title = chat.title)
        },
        chat.project.clone(),
        Does::Command(PaletteCommand::TogglePin(id.clone())),
    );
    let place = if chat.settled || chat.snoozed {
        command(
            t!("Back to the list: {title}", title = chat.title),
            if chat.snoozed {
                t!("snoozed")
            } else {
                t!("settled")
            }
            .into(),
            Does::Command(PaletteCommand::Wake(id.clone())),
        )
    } else {
        command(
            t!("Settle chat: {title}", title = chat.title),
            t!("done for now; back on its next turn").into(),
            Does::Command(PaletteCommand::Settle(id.clone())),
        )
    };
    let snooze_menu = command(
        t!("Snooze chat…").into(),
        t!("{title}: hide it until later", title = chat.title),
        Does::SnoozeMenu,
    );
    let presets = chat
        .snooze
        .into_iter()
        .map(|(label, at, when)| {
            command(
                t!("Snooze until {label}", label = label.to_lowercase()),
                when,
                Does::Command(PaletteCommand::Snooze(id.clone(), at)),
            )
        })
        .collect();
    let mut rows = vec![pin, place, snooze_menu];
    if chat.chat {
        rows.insert(
            0,
            command(
                t!("Fork chat: {title}", title = chat.title),
                t!("A new chat that carries this conversation on").into(),
                Does::Command(PaletteCommand::Fork(id.clone())),
            ),
        );
        rows.insert(
            1,
            command(
                t!("Save what this chat learned: {title}", title = chat.title),
                t!("Up to 5 project facts into the folder's memory").into(),
                Does::Command(PaletteCommand::Learn(id.clone())),
            ),
        );
    }
    (rows, presets)
}

pub struct Palette {
    query: Entity<InputState>,
    items: Vec<Item>,
    selected: usize,
    /// "Snooze chat…" picked: the list is that chat's presets (`snoozeItemsFor`).
    snooze_items: Vec<Item>,
    snoozing: bool,
    scroll: ScrollHandle,
    focus: ModalFocus,
    _subscription: Subscription,
}

/// `PANE_STATUS_LABEL`: the word a pane row ends on.
pub(crate) fn pane_status_label(s: &str) -> &'static str {
    match s {
        "starting" => t!("starting"),
        "running" => t!("running"),
        "background" => t!("in background"),
        "done" => t!("done"),
        "approval" => t!("needs approval"),
        "exited" => t!("exited"),
        "login" => t!("login needed"),
        _ => t!("idle"),
    }
}

/// `matches` (lib/search.ts): every word of `query` appears in `text` (case-insensitive).
pub fn fuzzy_match(text: &str, query: &str) -> bool {
    let hay = text.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| hay.contains(w))
}

impl Palette {
    pub fn new(config: &Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut items = Vec::new();
        let cmd = |label: &str, action: Does| Item {
            group: Group::Commands,
            label: label.into(),
            detail: String::new(),
            mark: mark_for(&action),
            hint: String::new(),
            action,
        };
        for w in &config.workspaces {
            for p in &w.panes {
                let account = p.account_id.as_deref().and_then(|id| config.account(id));
                let mark = match (p.view, account.filter(|_| !p.shell)) {
                    (PaneView::Diff, _) => Mark::Icon("Diff"),
                    (PaneView::Preview, _) => Mark::Icon("Globe"),
                    (PaneView::File, _) => Mark::File(p.title.clone()),
                    (_, Some(a)) => Mark::Account(a.cli.as_str(), a.name.clone()),
                    _ => Mark::Icon("Terminal"),
                };
                let account = match p.view {
                    PaneView::File => t!("file").to_string(),
                    PaneView::Diff => t!("changes").to_string(),
                    PaneView::Preview => t!("preview").to_string(),
                    _ => account.map_or("shell".to_string(), |a| a.name.clone()),
                };
                items.push(Item {
                    mark,
                    hint: String::new(),
                    group: Group::Panes,
                    label: if p.title.is_empty() {
                        t!("pane").into()
                    } else {
                        p.title.clone()
                    },
                    detail: format!("{account} · {}", w.name),
                    action: Does::Run(PaletteAction::FocusPane {
                        workspace: w.id.clone(),
                        pane: p.id.clone(),
                    }),
                });
            }
        }
        let dark = crate::theme::resolve(config, crate::theme::system_dark(window)).mode
            == beekumi_themes::ThemeName::Dark;
        items.push(cmd(t!("New pane…"), Does::Run(PaletteAction::NewPane)));
        items.push(cmd(
            t!("New terminal"),
            Does::Run(PaletteAction::NewTerminal),
        ));
        items.push(cmd(
            t!("Show / hide the git diff"),
            Does::Run(PaletteAction::Changes),
        ));
        items.extend(action_items(config.active()));
        for w in config.workspaces.iter().filter(|w| !w.team.is_empty()) {
            let on = w.panes.iter().any(|p| {
                w.team
                    .iter()
                    .any(|a| Some(&a.id) == p.team_agent_id.as_ref())
            });
            items.push(Item {
                mark: Mark::Icon(if on { "Stop" } else { "Play" }),
                hint: String::new(),
                group: Group::Commands,
                label: if on {
                    t!("Stop team: {name}", name = w.name)
                } else {
                    t!("Start team: {name}", name = w.name)
                },
                detail: w
                    .team
                    .iter()
                    .map(|a| a.role.clone())
                    .collect::<Vec<_>>()
                    .join(" · "),
                action: Does::Command(PaletteCommand::Team {
                    workspace: w.id.clone(),
                    start: !on,
                }),
            });
        }
        items.push(cmd(
            t!("New scheduled job…"),
            Does::Command(PaletteCommand::NewScheduledJob),
        ));
        items.push(cmd(t!("Scheduled"), Does::Run(PaletteAction::Scheduled)));
        items.push(Item {
            detail: t!("Chats, terminals and dev servers in the background, with Stop").into(),
            ..cmd(
                t!("Running processes…"),
                Does::Command(PaletteCommand::Running),
            )
        });
        let active = config.active();
        if active.machine_id.is_none() {
            items.push(cmd(
                &t!("Preview: open for {name}", name = active.name),
                Does::Run(PaletteAction::Preview(active.id.clone())),
            ));
        }
        if config.workspaces.iter().any(|w| w.id == active.id) {
            items.push(cmd(
                t!("Import a session from claude/codex…"),
                Does::Command(PaletteCommand::CliSessions),
            ));
        }
        items.push(cmd(
            t!("Search in all chats…"),
            Does::Command(PaletteCommand::SearchChats),
        ));
        items.push(cmd(
            t!("New project…"),
            Does::Command(PaletteCommand::NewProject),
        ));
        items.push(cmd(
            t!("Switch project…"),
            Does::Command(PaletteCommand::SwitchProject),
        ));
        items.push(cmd(
            if config.settings.sidebar_collapsed {
                t!("Expand sidebar")
            } else {
                t!("Collapse sidebar")
            },
            Does::Command(PaletteCommand::ToggleSidebar),
        ));
        items.push(cmd(
            if dark {
                t!("Switch to light theme")
            } else {
                t!("Switch to dark theme")
            },
            Does::Command(PaletteCommand::SetTheme { dark: !dark }),
        ));
        for p in beekumi_core::layout::Preset::ALL {
            items.push(cmd(
                &t!("Layout: {label}", label = p.label()),
                Does::Command(PaletteCommand::Layout(p)),
            ));
        }
        for (label, action) in [
            (t!("Zoom pane / back to grid"), PaletteAction::ToggleZoom),
            (t!("Close pane"), PaletteAction::ClosePane),
            (t!("Accounts"), PaletteAction::Accounts),
            (t!("Usage"), PaletteAction::Usage),
            (t!("Claude mods"), PaletteAction::Mods),
            (t!("Settings"), PaletteAction::Settings),
            (t!("Keyboard shortcuts"), PaletteAction::Shortcuts),
        ] {
            if action == PaletteAction::Settings {
                items.push(cmd(t!("MCP servers"), Does::Command(PaletteCommand::Mcp)));
                items.push(cmd(t!("Plugins"), Does::Command(PaletteCommand::Plugins)));
            }
            items.push(cmd(label, Does::Run(action)));
        }
        for (i, w) in config.workspaces.iter().enumerate() {
            items.push(Item {
                mark: Mark::Project(w.icon.clone()),
                // Ctrl+Shift+1…9 (`SHORTCUT_HINT.workspaceN`), as the sidebar's tooltips.
                hint: if i < 9 {
                    crate::shell::project_key_hint(i + 1)
                } else {
                    String::new()
                },
                group: Group::Projects,
                label: w.name.clone(),
                detail: tn!(w.panes.len(), "{n} pane", "{n} panes"),
                action: Does::Run(PaletteAction::Project(w.id.clone())),
            });
        }
        let cwd = config
            .recent_folders
            .first()
            .cloned()
            .unwrap_or_else(|| config.settings.default_cwd.clone());
        let home = home_dir().to_string_lossy().into_owned();
        for a in &config.accounts {
            items.push(Item {
                mark: Mark::Account(a.cli.as_str(), a.name.clone()),
                hint: String::new(),
                group: Group::Accounts,
                label: t!(
                    "New {cli} pane as {name}",
                    cli = a.cli.as_str(),
                    name = a.name
                ),
                detail: t!("in {dir}", dir = contract_home(&cwd, &home)),
                action: Does::Command(PaletteCommand::NewPaneAs {
                    account: a.id.clone(),
                    cwd: cwd.clone(),
                }),
            });
        }
        let keys: Vec<(ShortcutId, String)> = crate::keymap::bindings(&config.settings.shortcuts)
            .into_iter()
            .map(|(id, b)| (id, binding_hint(&b, crate::keymap::MAC)))
            .collect();
        for item in &mut items {
            let hint = hint_for(&item.action, &keys);
            if !hint.is_empty() {
                item.hint = hint;
            }
        }
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Search panes, projects, accounts and commands"))
        });
        let sub = cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                this.select(0, cx);
            }
        });
        window.focus(&query.focus_handle(cx), cx);
        Palette {
            query,
            items,
            selected: 0,
            snooze_items: Vec::new(),
            snoozing: false,
            scroll: ScrollHandle::new(),
            focus: ModalFocus::child_first(),
            _subscription: sub,
        }
    }

    /// Each pane row's branch after its account and project (`s.git[p.id]?.branch`); before
    /// `add_statuses`, so the status word stays last.
    pub fn add_branches(&mut self, branches: &std::collections::HashMap<String, String>) {
        for item in &mut self.items {
            if let Does::Run(PaletteAction::FocusPane { pane, .. }) = &item.action {
                if let Some(b) = branches.get(pane).filter(|b| !b.is_empty()) {
                    item.detail = format!("{} · {b}", item.detail);
                }
            }
        }
    }

    /// Each pane row's status word after its account and project ("· idle",
    /// `PANE_STATUS_LABEL`).
    pub fn add_statuses(&mut self, statuses: &std::collections::HashMap<String, &'static str>) {
        for item in &mut self.items {
            if let Does::Run(PaletteAction::FocusPane { pane, .. }) = &item.action {
                if let Some(s) = statuses.get(pane) {
                    item.detail = format!("{} · {}", item.detail, pane_status_label(s));
                }
            }
        }
    }

    /// The focused chat's commands after Show changes (`CommandPalette.tsx`): Pin or Unpin,
    /// Settle (or Back to the list while settled or snoozed), and Snooze chat… with its presets
    /// as a second step. Called before `add_git_commands`, which goes in front of them.
    pub fn add_chat_commands(&mut self, chat: PaletteChat) {
        let at = self
            .items
            .iter()
            .position(|i| i.action == Does::Run(PaletteAction::Changes))
            .map_or(self.items.len(), |i| i + 1);
        let (add, snooze) = chat_items(chat);
        for (n, item) in add.into_iter().enumerate() {
            self.items.insert(at + n, item);
        }
        self.snooze_items = snooze;
    }

    /// "Race this prompt…" (in a git folder here) and each race's page, after the chat's own.
    /// "Stop running process" for `pty` (`name` says whose), first among the commands; and
    /// "Force stop running process" when a Stop was sent a while ago and it still runs.
    pub fn add_stop_commands(&mut self, pty: String, name: String, force: bool) {
        let at = self
            .items
            .iter()
            .position(|i| i.group == Group::Commands)
            .unwrap_or(self.items.len());
        let mut add = vec![(
            t!("Stop running process").to_string(),
            t!("Ctrl+C in {name}", name = name),
            PaletteCommand::StopProcess(pty.clone()),
        )];
        if force {
            add.insert(
                0,
                (
                    t!("Force stop running process").to_string(),
                    t!(
                        "Still running in {name}: SIGTERM, then SIGKILL; the shell stays",
                        name = name
                    ),
                    PaletteCommand::ForceStop(pty),
                ),
            );
        }
        for (n, (label, detail, command)) in add.into_iter().enumerate() {
            let action = Does::Command(command);
            self.items.insert(
                at + n,
                Item {
                    group: Group::Commands,
                    label,
                    detail,
                    mark: mark_for(&action),
                    hint: String::new(),
                    action,
                },
            );
        }
    }

    /// The diff command says what it will do (`Hide changes` / `Show changes (git diff)`).
    pub fn set_diff_open(&mut self, open: bool) {
        if let Some(it) = self
            .items
            .iter_mut()
            .find(|i| i.action == Does::Run(PaletteAction::Changes))
        {
            it.label = if open {
                t!("Hide changes").into()
            } else {
                t!("Show changes (git diff)").into()
            };
        }
    }

    /// The plugins' own rows, after the app's commands.
    pub fn add_plugins(&mut self, rows: Vec<(String, String, PaletteCommand)>) {
        let last = self.items.iter().rposition(|i| i.group == Group::Commands);
        let at = last.map_or(self.items.len(), |i| i + 1);
        let rows = rows.into_iter().map(|(label, detail, command)| {
            let action = Does::Command(command);
            Item {
                group: Group::Plugins,
                label,
                detail,
                mark: mark_for(&action),
                hint: String::new(),
                action,
            }
        });
        self.items.splice(at..at, rows);
    }

    pub fn add_races(&mut self, raceable: bool, races: Vec<(String, usize, String)>) {
        let at = self
            .items
            .iter()
            .position(|i| i.action == Does::SnoozeMenu)
            .or_else(|| {
                self.items
                    .iter()
                    .position(|i| i.action == Does::Run(PaletteAction::Changes))
            })
            .map_or(self.items.len(), |i| i + 1);
        let mut add = vec![];
        if raceable {
            let action = Does::Command(PaletteCommand::Race);
            add.push(Item {
                group: Group::Commands,
                label: t!("Race this prompt…").into(),
                detail: t!("several agents, each on its own branch; keep the best").into(),
                mark: mark_for(&action),
                hint: String::new(),
                action,
            });
        }
        for (id, n, prompt) in races {
            let action = Does::Command(PaletteCommand::OpenRace(id));
            add.push(Item {
                group: Group::Commands,
                label: t!("Race: compare {n} runners", n = n),
                detail: prompt,
                mark: mark_for(&action),
                hint: String::new(),
                action,
            });
        }
        for (n, item) in add.into_iter().enumerate() {
            self.items.insert(at + n, item);
        }
    }

    /// The rows on show: the snooze presets after "Snooze chat…", else everything.
    fn list(&self) -> &[Item] {
        if self.snoozing {
            &self.snooze_items
        } else {
            &self.items
        }
    }

    /// The focused pane's git commands, after Show changes (#162). `local`: worktrees are made
    /// on this computer only.
    pub fn add_git_commands(&mut self, branch: Option<String>, local: bool) {
        let at = self
            .items
            .iter()
            .position(|i| i.action == Does::Run(PaletteAction::Changes))
            .map_or(self.items.len(), |i| i + 1);
        let mut add = vec![(
            t!("Switch branch…"),
            branch.unwrap_or_default(),
            PaletteAction::SwitchBranch,
        )];
        if local {
            add.push((
                t!("New pane on a new branch…"),
                t!("its own folder (git worktree)").into(),
                PaletteAction::BranchPane,
            ));
            add.push((
                t!("Open a branch in a new pane…"),
                String::new(),
                PaletteAction::OpenBranch,
            ));
        }
        for (n, (label, detail, action)) in add.into_iter().enumerate() {
            self.items.insert(
                at + n,
                Item {
                    mark: Mark::Icon("Branch"),
                    hint: String::new(),
                    group: Group::Commands,
                    label: label.into(),
                    detail,
                    action: Does::Run(action),
                },
            );
        }
    }

    fn matches(&self, cx: &App) -> Vec<usize> {
        let q = self.query.read(cx).value().to_string();
        let items = self.list();
        (0..items.len())
            .filter(|&i| fuzzy_match(&format!("{} {}", items[i].label, items[i].detail), &q))
            .collect()
    }

    fn select(&mut self, n: usize, cx: &mut Context<Self>) {
        self.selected = n;
        self.scroll.scroll_to_item(n);
        cx.notify();
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(&i) = self.matches(cx).get(self.selected) {
            self.run_item(i, window, cx);
        }
    }

    fn run_item(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.list().get(i) else {
            return;
        };
        match item.action.clone() {
            Does::Run(action) => cx.emit(PaletteEvent::Run(action)),
            Does::Command(command) => cx.emit(command),
            Does::SnoozeMenu => {
                self.snoozing = true;
                self.query.update(cx, |q, cx| {
                    q.set_value("", window, cx);
                    q.set_placeholder(t!("Snooze until…"), window, cx);
                });
                self.select(0, cx);
            }
        }
    }
}

impl EventEmitter<PaletteEvent> for Palette {}
impl EventEmitter<PaletteCommand> for Palette {}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let (mu, fg, sel) = (theme.muted_foreground, theme.foreground, fill2(&theme));
        let matches = self.matches(cx);
        let selected = self.selected.min(matches.len().saturating_sub(1));
        let rows =
            matches
                .iter()
                .enumerate()
                .map(|(n, &i)| {
                    let item = &self.list()[i];
                    let on = n == selected;
                    let head = (n == 0 || self.list()[matches[n - 1]].group != item.group)
                        .then(|| item.group.label());
                    let mark = match &item.mark {
                        Mark::Icon(name) => ic(name, 16., if on { fg } else { mu }),
                        Mark::Account(cli, name) => crate::shell::provider_mark(cli, name, 16., cx),
                        Mark::File(name) => crate::file_icons::file(name, 16., mu),
                        Mark::Project(icon) => {
                            crate::shell::project_mark(icon, 16., if on { fg } else { mu })
                        }
                    };
                    // One child per item (header and row), so the scroll handle's index is the item's.
                    div()
                        .flex()
                        .flex_col()
                        .when_some(head, |d, h| {
                            d.child(
                                div()
                                    .px(cpx(10.))
                                    .pt(cpx(10.))
                                    .pb(cpx(4.))
                                    .text_size(cpx(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(mu)
                                    .child(h),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("palette-{i}")))
                                .role(Role::ListBoxOption)
                                .aria_label(format!("{} {}", item.label, item.detail))
                                .aria_selected(on)
                                .when(on, |d| d.aria_active_descendant())
                                .min_h(cpx(34.))
                                .px(cpx(10.))
                                .py(cpx(5.))
                                .rounded(crate::tokens::r2())
                                .flex()
                                .items_center()
                                .gap(cpx(10.))
                                .cursor_pointer()
                                .map(|d| {
                                    crate::motion::fill_fade(
                                        d,
                                        format!("palette-fill-{i}"),
                                        on,
                                        None,
                                        sel,
                                    )
                                })
                                .child(
                                    div()
                                        .w(cpx(20.))
                                        .flex_none()
                                        .flex()
                                        .justify_center()
                                        .child(mark),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_baseline()
                                        .gap(cpx(10.))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .max_w_full()
                                                .truncate()
                                                .text_size(cpx(13.))
                                                .text_color(fg)
                                                .child(item.label.clone()),
                                        )
                                        .when(!item.detail.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(cpx(12.))
                                                    .text_color(mu)
                                                    .child(item.detail.clone()),
                                            )
                                        }),
                                )
                                .when(!item.hint.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(cpx(12.))
                                            .text_color(mu)
                                            .child(item.hint.clone()),
                                    )
                                })
                                // The selection follows the pointer, as in the React list.
                                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                    if this.selected != n {
                                        this.selected = n;
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_item(i, window, cx)
                                })),
                        )
                })
                .collect::<Vec<_>>();
        let count = matches.len();
        let query = self.query.read(cx).value().to_string();
        div()
            .id("palette")
            .a11y_dialog(t!("Search panes and commands"))
            .track_focus(&focus)
            .w(cpx(600.))
            .max_w(crate::page::fit(window))
            // It ends inside a short window; the list in it scrolls.
            .max_h(cpx(520.).min((window.viewport_size().height - cpx(80.)).max(cpx(160.))))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(theme.popover)
            .shadow(crate::page::pop_shadow(cx))
            .overflow_hidden()
            .capture_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    // Esc closes the palette, from a sub-list too (`Dialog`).
                    "escape" => cx.emit(PaletteEvent::Cancel),
                    "enter" => this.run(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            // The search field takes up and down as actions (they never arrive as keys).
            .capture_action(cx.listener(move |this, _: &input::MoveDown, _, cx| {
                if count > 0 {
                    this.select((selected + 1).min(count - 1), cx);
                }
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(move |this, _: &input::MoveUp, _, cx| {
                if count > 0 {
                    this.select(selected.saturating_sub(1), cx);
                }
                cx.stop_propagation();
            }))
            // `.srch`: a magnifier, the field on no box, Esc; a hairline under it.
            .child(
                div()
                    .flex_none()
                    .min_h(cpx(56.))
                    .px(cpx(16.))
                    .flex()
                    .items_center()
                    .gap(cpx(10.))
                    .border_b_1()
                    .border_color(hair(&theme))
                    .child(ic("Search", 16., mu))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.query)
                                .appearance(false)
                                .px_0()
                                .text_size(cpx(16.)),
                        ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(cpx(12.))
                            .text_color(mu)
                            .child("Esc"),
                    ),
            )
            .child(
                div()
                    .id("palette-list")
                    .role(Role::ListBox)
                    .flex()
                    .flex_col()
                    .min_h(px(0.))
                    .max_h(cpx(460.))
                    .p(cpx(8.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(count == 0, |d| {
                        // `.wsl-empty`: 16px, 13px in the faint colour, centred.
                        d.child(
                            div()
                                .p(cpx(16.))
                                .text_size(cpx(13.))
                                .text_center()
                                .text_color(theme.muted_foreground.opacity(0.89))
                                .child(t!("Nothing matches “{query}”.", query = query)),
                        )
                    })
                    .children(rows),
            )
    }
}

// ---- Quit with agents running --------------------------------------------------------------

pub enum QuitEvent {
    /// `keep`: leave the agents running in the background host; else stop them and quit.
    Choose {
        keep: bool,
        remember: bool,
    },
    Cancel,
}

/// "N agents are running": keep them, stop them and quit, or cancel (`chooseOnClose`).
pub struct QuitDialog {
    live: usize,
    /// Those that can't be kept: they run in this app (side chats, no host for chats). By name.
    tied: Vec<String>,
    /// The host is an older version's, which takes no chats.
    older: bool,
    remember: bool,
    focus: ModalFocus,
}

impl QuitDialog {
    pub fn new(live: usize, tied: Vec<String>, older: bool) -> Self {
        QuitDialog {
            live,
            tied,
            older,
            remember: false,
            focus: ModalFocus::new(),
        }
    }
}

/// Which agents stop with the app: the first few by name.
fn tied_line(names: &[String]) -> String {
    const SHOWN: usize = 3;
    let (shown, more) = names.split_at(names.len().min(SHOWN));
    let mut parts = shown.to_vec();
    if !more.is_empty() {
        parts.push(t!("{n} more", n = more.len()));
    }
    let last = parts.pop().unwrap_or_default();
    let list = match parts.is_empty() {
        true => last,
        false => t!("{list} and {last}", list = parts.join(", "), last = last),
    };

    let list = list.replacen(
        t!("the side"),
        t!("The side"),
        usize::from(list.starts_with(t!("the side"))),
    );
    match names.len() {
        1 => t!(
            "{list} runs in this window, not in the background, and stops when Beekumi quits.",
            list = list
        ),
        _ => t!(
            "{list} run in this window, not in the background, and stop when Beekumi quits.",
            list = list
        ),
    }
}

impl EventEmitter<QuitEvent> for QuitDialog {}

impl Render for QuitDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let message = match self.live {
            0 => t!("Agents may still be running").to_string(),
            1 => t!("1 agent is running").to_string(),
            n => t!("{n} agents are running", n = n),
        };
        frame("quit-dialog", message.clone(), 460., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => cx.emit(QuitEvent::Cancel),
                    // Enter takes the highlighted choice: keep running.
                    "enter" => cx.emit(QuitEvent::Choose {
                        keep: true,
                        remember: this.remember,
                    }),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(header(message, cx.listener(|_, _, _, cx| cx.emit(QuitEvent::Cancel)), cx))
            .child(div().text_size(rems(0.8125)).text_color(theme.muted_foreground).child(
                t!("Keep them running in the background, and Beekumi shows them again, screen and all, next time it opens. Or stop them now."),
            ))
            .when(!self.tied.is_empty(), |d| {
                let why = if self.older {
                    t!("The background host is from an older Beekumi: Stop agents and quit replaces it.")
                } else {
                    ""
                };
                let text = format!("{} {why}", tied_line(&self.tied));
                d.child(
                    div()
                        .text_size(rems(0.8125))
                        .text_color(theme.muted_foreground)
                        .child(text.trim_end().to_string()),
                )
            })
            .child(
                div()
                    .id("remember")
                    .role(Role::CheckBox)
                    .aria_label(t!("Remember my choice (Settings → When the window closes)"))
                    .aria_toggled(if self.remember { Toggled::True } else { Toggled::False })
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(rems(0.8125))
                    .cursor_pointer()
                    .child(crate::page::check_mark(self.remember, cx))
                    .child(t!("Remember my choice (Settings → When the window closes)"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.remember = !this.remember;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(div().flex_1().child(hint(t!("Esc to cancel"), cx)))
                    .child(
                        button("quit-cancel", t!("Cancel"), false, true, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(QuitEvent::Cancel))),
                    )
                    .child(button("quit-stop", t!("Stop agents and quit"), false, true, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            cx.emit(QuitEvent::Choose {
                                keep: false,
                                remember: this.remember,
                            })
                        }),
                    ))
                    .child(button("quit-keep", t!("Keep running"), true, true, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            cx.emit(QuitEvent::Choose {
                                keep: true,
                                remember: this.remember,
                            })
                        }),
                    )),
            )
    }
}

// ---- New project ---------------------------------------------------------------------------

pub enum NewProjectEvent {
    Create {
        name: String,
        folder: String,
        account: Option<String>,
        start_chat: bool,
        /// A `beekumi://clone` link's question, for the first chat's box (never sent).
        prompt: Option<String>,
    },
    /// The folder picker's pins changed: save them (`settings.pinnedFolders`).
    PinFolders(Vec<String>),
    Cancel,
}

/// New project, set to run on another machine ("Runs on"): the window makes the project,
/// sets its machine, then opens the first chat there if asked.
pub struct CreateRemoteProject {
    pub name: String,
    pub folder: String,
    pub account: Option<String>,
    pub start_chat: bool,
    pub machine: String,
}

/// New project (`NewProjectDialog.tsx`): a folder, a name (the folder's by default), the
/// account its chats use, the machine it runs on, and whether to start a chat right away; or a
/// Git repository to clone, filled in by a `beekumi://clone` link (#252).
pub struct NewProjectDialog {
    /// The chosen folder, set by the picker (`np-folder`); `last_folder` what was last seen.
    folder: Entity<InputState>,
    last_folder: String,
    name: Entity<InputState>,
    /// The last name filled in from the folder: typing your own stops the suggesting.
    suggested: String,
    accounts: Vec<AccountChoice>,
    account: Option<String>,
    machines: Vec<(String, String)>,
    machine: Option<String>,
    start_chat: bool,
    check: Option<FolderCheck>,
    _check: Option<Task<()>>,
    pub error: Option<String>,
    picking: Picking,
    /// "Start from: A Git repository" (2.5.0): its address, branch and the folder the clone
    /// goes in; the clone while it runs (the dialog stays until it is done).
    git: bool,
    repo: Entity<InputState>,
    branch: Entity<InputState>,
    parent: Entity<InputState>,
    parent_picking: Picking,
    cloning: Option<Task<()>>,
    /// A clone link's question: shown, then put in the first chat's box.
    prompt: String,
    /// The projects' names, lowercased: checked before a clone that could take minutes.
    taken: Vec<String>,
    focus: ModalFocus,
    _subscriptions: Vec<Subscription>,
}

impl NewProjectDialog {
    pub fn new(config: &Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let folder = cx.new(|cx| InputState::new(window, cx).placeholder("~/code/my-project"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("e.g. beekumi")));
        let repo = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://github.com/owner/repo.git or owner/repo")
        });
        let branch = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("The repository’s default branch"))
        });
        let start = if config.settings.default_cwd.trim().is_empty() {
            "~".to_string()
        } else {
            config.settings.default_cwd.clone()
        };
        let parent = cx.new(|cx| InputState::new(window, cx).default_value(start));
        let mut subs = vec![
            // The picker sets the folder without a change event: watch its value.
            cx.observe_in(&folder, window, |this, _, window, cx| {
                let now = this.folder_text(cx);
                if now != this.last_folder {
                    this.last_folder = now;
                    this.error = None;
                    this.folder_changed(window, cx);
                }
            }),
            cx.observe(&parent, |_, _, cx| cx.notify()),
            cx.subscribe_in(&repo, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::Change = event {
                    this.error = None;
                    this.repo_changed(window, cx);
                }
            }),
        ];
        for field in [&name, &branch] {
            subs.push(
                cx.subscribe_in(field, window, |this, _, e: &InputEvent, _, cx| {
                    if let InputEvent::Change = e {
                        this.error = None;
                        cx.notify();
                    }
                }),
            );
        }
        window.focus(&name.focus_handle(cx), cx);
        let account = config
            .settings
            .default_account_id
            .clone()
            .filter(|id| config.account(id).is_some())
            .or_else(|| config.accounts.first().map(|a| a.id.clone()));
        NewProjectDialog {
            git: false,
            repo,
            branch,
            parent,
            parent_picking: Picking::new(config),
            cloning: None,
            prompt: String::new(),
            taken: config
                .workspaces
                .iter()
                .map(|w| w.name.to_lowercase())
                .collect(),
            folder,
            last_folder: String::new(),
            name,
            suggested: String::new(),
            accounts: account_choices(config),
            account,
            machines: config
                .machines
                .iter()
                .map(|m| (m.id.clone(), m.name.clone()))
                .collect(),
            machine: None,
            start_chat: !config.accounts.is_empty(),
            check: None,
            _check: None,
            picking: Picking::new(config),
            error: None,
            focus: ModalFocus::child_first(),
            _subscriptions: subs,
        }
    }

    fn folder_text(&self, cx: &App) -> String {
        self.folder.read(cx).value().trim().to_string()
    }

    /// Opens on "A Git repository" (the first screen's "Clone a repository…").
    pub fn use_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git = true;
        self.error = None;
        window.focus(&self.repo.focus_handle(cx), cx);
        cx.notify();
    }

    /// Filled in from a `beekumi://clone` link: the repository, its branch and question.
    /// Nothing is cloned until Clone and create.
    pub fn fill_from_link(
        &mut self,
        link: &beekumi_core::deep_link::CloneLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.git = true;
        self.error = None;
        self.prompt = link.prompt.clone();
        self.repo
            .update(cx, |r, cx| r.set_value(link.repo.clone(), window, cx));
        let branch = link.branch.clone().unwrap_or_default();
        self.branch
            .update(cx, |b, cx| b.set_value(branch, window, cx));
        self.repo_changed(window, cx);
        window.focus(&self.name.focus_handle(cx), cx);
    }

    /// A clone runs: the dialog stays until it is done.
    pub fn cloning(&self) -> bool {
        self.cloning.is_some()
    }

    fn repo_url(&self, cx: &App) -> Option<String> {
        normalize_clone_url(&self.repo.read(cx).value())
    }

    fn repo_bad(&self, cx: &App) -> bool {
        !self.repo.read(cx).value().trim().is_empty() && self.repo_url(cx).is_none()
    }

    fn branch_text(&self, cx: &App) -> String {
        self.branch.read(cx).value().trim().to_string()
    }

    fn branch_bad(&self, cx: &App) -> bool {
        let b = self.branch_text(cx);
        !b.is_empty() && !valid_branch_name(&b)
    }

    /// The name follows the repository's folder name until one is typed.
    fn repo_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base = self
            .repo_url(cx)
            .map(|u| repo_dir_name(&u))
            .unwrap_or_default();
        let typed = self.name.read(cx).value().trim().to_string();
        if !base.is_empty() && (typed.is_empty() || typed == self.suggested) {
            self.suggested = base.clone();
            self.name.update(cx, |n, cx| n.set_value(base, window, cx));
        }
        cx.notify();
    }

    /// The fields a clone must not change while it runs (`disabled={cloning}`).
    fn lock_fields(&self, locked: bool, cx: &mut Context<Self>) {
        for f in [&self.repo, &self.branch, &self.name] {
            f.update(cx, |f, cx| f.set_disabled(locked, cx));
        }
    }

    /// Clones into the chosen folder off the UI thread, then makes the project there.
    fn clone_and_create(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(url) = self.repo_url(cx) else {
            return self.fail(t!("Paste the address of a Git repository.").into(), cx);
        };
        if self.branch_bad(cx) {
            return self.fail(t!("Not a valid branch name.").into(), cx);
        }
        let parent = self.parent.read(cx).value().trim().to_string();
        if parent.is_empty() {
            return self.fail(t!("Choose the folder the clone goes in.").into(), cx);
        }
        let branch = Some(self.branch_text(cx)).filter(|b| !b.is_empty());
        let (account, start_chat) = (
            self.account.clone(),
            self.start_chat && self.account.is_some(),
        );
        let prompt = Some(self.prompt.clone()).filter(|p| !p.is_empty());
        let home = home_dir();
        let dir = resolve_user_path(&parent, &home);
        self.error = None;
        self.lock_fields(true, cx);
        self.cloning = Some(cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    // A big repository takes a while: minutes, not git's usual seconds.
                    let run = GitCli {
                        timeout: Duration::from_secs(900),
                        ..GitCli::default()
                    };
                    clone_repo(&run, &dir, &url, branch.as_deref())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cloning = None;
                this.lock_fields(false, cx);
                match made {
                    Ok(c) => cx.emit(NewProjectEvent::Create {
                        name,
                        folder: contract_home(&c.dir.to_string_lossy(), &home.to_string_lossy()),
                        account,
                        start_chat,
                        prompt,
                    }),
                    Err(e) => this.fail(e, cx),
                }
            });
        }));
        cx.notify();
    }

    /// Esc and Cancel close it, unless a clone runs (closing would only hide it).
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.cloning.is_none() {
            cx.emit(NewProjectEvent::Cancel);
        }
    }

    /// The name follows the folder until one is typed; a local folder is checked.
    fn folder_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.folder_text(cx);
        let base = if folder.is_empty() {
            String::new()
        } else {
            beekumi_core::paths::base_name(&folder)
        };
        let typed = self.name.read(cx).value().trim().to_string();
        if !base.is_empty() && (typed.is_empty() || typed == self.suggested) {
            self.suggested = base.clone();
            self.name.update(cx, |n, cx| n.set_value(base, window, cx));
        }
        self.recheck(cx);
    }

    fn recheck(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder_text(cx);
        if self.machine.is_some() || folder.is_empty() {
            self._check = None;
            self.check = None;
            return cx.notify();
        }
        self._check = Some(check_folder(folder, cx, |this: &mut Self, c, cx| {
            this.check = Some(c);
            cx.notify();
        }));
        cx.notify();
    }

    fn folder_check(&self, cx: &App) -> Option<&FolderCheck> {
        let folder = self.folder_text(cx);
        self.check.as_ref().filter(|c| c.folder == folder)
    }

    fn can_create(&self, cx: &App) -> bool {
        if self.git {
            return self.cloning.is_none()
                && !self.name.read(cx).value().trim().is_empty()
                && self.repo_url(cx).is_some()
                && !self.branch_bad(cx)
                && !self.parent.read(cx).value().trim().is_empty();
        }
        !self.name.read(cx).value().trim().is_empty()
            && !self.folder_text(cx).is_empty()
            && self.folder_check(cx).is_none_or(|c| c.error.is_none())
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.cloning.is_some() {
            return;
        }
        let name = self.name.read(cx).value().trim().to_string();
        let folder = self.folder_text(cx);
        if name.is_empty() {
            return self.fail(t!("Give the project a name.").into(), cx);
        }
        if self.git {
            // Checked before a clone that could take minutes, not after it.
            if self.taken.contains(&name.to_lowercase()) {
                return self.fail(t!("A project named {name} exists.", name = name), cx);
            }
            return self.clone_and_create(name, cx);
        }
        if folder.is_empty() {
            return self.fail(t!("Pick the project’s folder.").into(), cx);
        }
        if let Some(e) = self.folder_check(cx).and_then(|c| c.error.clone()) {
            return self.fail(e, cx);
        }
        let (account, start_chat) = (
            self.account.clone(),
            self.start_chat && self.account.is_some(),
        );
        match self.machine.clone() {
            None => cx.emit(NewProjectEvent::Create {
                name,
                folder,
                account,
                start_chat,
                prompt: None,
            }),
            Some(machine) => cx.emit(CreateRemoteProject {
                name,
                folder,
                account,
                start_chat,
                machine,
            }),
        }
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }
}

/// `.fld`: a label over its control, 8 apart.
fn fld(label: impl IntoElement) -> Div {
    div().flex().flex_col().gap(cpx(8.)).child(label)
}

/// `.inpt` in New project: a soft fill, no border, 34px; dimmed while a clone runs.
fn np_input(input: &Entity<InputState>, bad: bool, locked: bool, cx: &App) -> Div {
    crate::settings::screen::field(input, None, 34., cx)
        .when(bad, |d| d.border_1().border_color(cx.theme().danger))
        .when(locked, |d| d.opacity(0.6))
}

/// `.note`: a quiet line beside its icon (12.5px, `--mu`).
fn note(icon: Option<&str>, cx: &App) -> Div {
    let mu = cx.theme().muted_foreground;
    div()
        .flex()
        .items_start()
        .gap(cpx(10.))
        .text_size(cpx(13.))
        .line_height(relative(1.5))
        .text_color(mu)
        .when_some(icon, |d, i| {
            d.child(div().pt(cpx(2.)).child(ic(i, 15., mu)))
        })
}

impl NewProjectDialog {
    /// Repository, Branch (optional), Clone into and a link's question (git source).
    fn git_fields(&self, cloning: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let bad = self.repo_bad(cx);
        let dir = self
            .repo_url(cx)
            .map_or("repository".to_string(), |u| repo_dir_name(&u));
        let parent = self.parent.read(cx).value().trim().to_string();
        let mut out = vec![fld(label(t!("Repository"), cx))
            .child(np_input(&self.repo, bad, cloning, cx))
            .child(if bad {
                error_line(
                    "npj-repo-error",
                    t!("Use an https:// or SSH address (git@host:owner/repo), or GitHub’s owner/repo.")
                        .into(),
                    cx,
                )
                .into_any_element()
            } else {
                hint(
                    t!("Private repositories use your git credential helper or SSH key."),
                    cx,
                )
                .into_any_element()
            })
            .into_any_element()];
        let branch_bad = self.branch_bad(cx);
        out.push(
            fld(div()
                .flex()
                .items_center()
                .gap(cpx(4.))
                .child(label(t!("Branch"), cx))
                // `.np-opt`.
                .child(
                    div()
                        .text_size(cpx(13.))
                        .text_color(theme.muted_foreground.opacity(0.78))
                        .child(t!("(optional)")),
                ))
            .child(np_input(&self.branch, branch_bad, cloning, cx))
            .when(branch_bad, |d| {
                d.child(error_line(
                    "npj-branch-error",
                    t!("Not a valid branch name.").into(),
                    cx,
                ))
            })
            .into_any_element(),
        );
        let into = np_folder(
            "npj-into",
            t!("Clone into {dir} in {parent}", dir = dir, parent = parent),
            dir,
            t!(
                "in {dir}",
                dir = beekumi_core::folders::middle_truncate(&parent, 48)
            ),
            None,
            false,
            true,
            !cloning,
            cx,
        )
        .when(!cloning, |d| {
            d.on_click(cx.listener(|this, _, window, cx| {
                let parent = this.parent.clone();
                Picking::open(
                    &parent,
                    |d: &mut Self| &mut d.parent_picking,
                    |pins, cx| cx.emit(NewProjectEvent::PinFolders(pins)),
                    this,
                    window,
                    cx,
                )
            }))
        });
        out.push(
            fld(label(t!("Clone into"), cx))
                .child(into)
                .into_any_element(),
        );
        if !self.prompt.is_empty() {
            let mut q: String = self.prompt.chars().take(240).collect();
            if self.prompt.chars().count() > 240 {
                q.push('…');
            }
            out.push(
                note(None, cx)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                t!("The first chat opens with this question in its message box, ready for you to send:"),
                            )
                            // `.np-ask q`: its own block, the text colour, line breaks kept.
                            .child(
                                div()
                                    .mt(cpx(6.))
                                    .text_color(theme.foreground)
                                    .child(format!("“{q}”")),
                            ),
                    )
                    .into_any_element(),
            );
        }
        out
    }
}

impl EventEmitter<NewProjectEvent> for NewProjectDialog {}
impl EventEmitter<CreateRemoteProject> for NewProjectDialog {}
impl EventEmitter<OpenAccounts> for NewProjectDialog {}

impl Render for NewProjectDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(picker) = self
            .picking
            .picker
            .clone()
            .or_else(|| self.parent_picking.picker.clone())
        {
            self.focus.refocus_child();
            return picker.into_any_element();
        }
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let cloning = self.cloning.is_some();
        let git_fields = if self.git {
            self.git_fields(cloning, cx)
        } else {
            Vec::new()
        };
        // `.seg` / `.seg-btn`: one track; a disabled choice is dimmed and takes no clicks.
        let seg = |id: SharedString, text: &str, on: bool, enabled: bool, cx: &App| {
            crate::settings::screen::seg_item(id, text.to_string(), on, cx)
                .when(!enabled, |d| d.opacity(0.45).cursor_default())
        };
        let track = |cx: &App| crate::settings::screen::seg_track(cx).w(relative(1.));
        let can_create = self.can_create(cx);
        let has_account = self.account.is_some();
        let start_on = self.start_chat && has_account;

        let source = fld(label(t!("Start from"), cx)).child(
            track(cx)
                .id("npj-src")
                .role(Role::RadioGroup)
                .aria_label(t!("Start from"))
                .child(
                    seg(
                        "npj-src-folder".into(),
                        t!("A folder on this computer"),
                        !self.git,
                        !cloning,
                        cx,
                    )
                    .flex_1()
                    .when(!cloning, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.git = false;
                            this.error = None;
                            cx.notify();
                        }))
                    }),
                )
                .child(
                    seg(
                        "npj-src-git".into(),
                        t!("A Git repository"),
                        self.git,
                        !cloning,
                        cx,
                    )
                    .flex_1()
                    .when(!cloning, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.use_git(window, cx)))
                    }),
                ),
        );

        let folder = self.folder_text(cx);
        let check = self.folder_check(cx).cloned();
        let folder_field = (!self.git).then(|| {
            let open = cx.listener(|this, _, window, cx| {
                let folder = this.folder.clone();
                Picking::open(
                    &folder,
                    |d: &mut Self| &mut d.picking,
                    |pins, cx| cx.emit(NewProjectEvent::PinFolders(pins)),
                    this,
                    window,
                    cx,
                )
            });
            let button = if folder.is_empty() {
                // "Choose a folder…" until there is one.
                np_folder(
                    "np-folder",
                    t!("Choose a folder").to_string(),
                    t!("Choose a folder…").to_string(),
                    t!("New chats in the project start there").to_string(),
                    None,
                    false,
                    false,
                    true,
                    cx,
                )
                .on_click(open)
            } else {
                folder_button(
                    &folder,
                    check.as_ref().and_then(|c| c.branch.clone()),
                    check.as_ref().is_some_and(|c| c.error.is_some()),
                    open,
                    cx,
                )
            };
            fld(label(t!("Folder"), cx))
                .child(button)
                .when_some(check.as_ref().and_then(|c| c.error.clone()), |d, e| {
                    d.child(error_line("npj-folder-error", e, cx))
                })
        });

        let name_field = fld(label(t!("Name"), cx)).child(np_input(&self.name, false, cloning, cx));

        let accounts: AnyElement = if self.accounts.is_empty() {
            note(None, cx)
                .items_center()
                .child(t!("No accounts yet; the project can still be made."))
                .child(
                    button("npj-add-account", t!("Add account"), false, true, cx).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(OpenAccounts { import: false })),
                    ),
                )
                .into_any_element()
        } else {
            fld(label(t!("Account"), cx))
                .child(
                    // `.np-accts`: no frame, the rows only, scrolling past 168px.
                    div()
                        .id("npj-accts")
                        .role(Role::RadioGroup)
                        .aria_label(t!("Account"))
                        .max_h(cpx(168.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(cpx(2.))
                        .children(self.accounts.iter().map(|a| {
                            let pick = a.id.clone();
                            account_row(a, self.account.as_ref() == Some(&a.id), true, cx).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.account = Some(pick.clone());
                                    cx.notify();
                                }),
                            )
                        })),
                )
                .child(hint(t!("The default account for the project’s chats."), cx))
                .into_any_element()
        };

        let runs_on = (!self.machines.is_empty() && !self.git).then(|| {
            let mut t = track(cx)
                .id("npj-run")
                .role(Role::RadioGroup)
                .aria_label(t!("Runs on"))
                .flex_wrap()
                .child(
                    seg(
                        "npj-local".into(),
                        t!("This computer"),
                        self.machine.is_none(),
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.machine = None;
                        this.recheck(cx);
                    })),
                );
            for (id, name) in &self.machines {
                let pick = id.clone();
                t = t.child(
                    seg(
                        SharedString::from(format!("npj-m-{id}")),
                        name,
                        self.machine.as_ref() == Some(id),
                        true,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.machine = Some(pick.clone());
                        this.recheck(cx);
                    })),
                );
            }
            fld(label(t!("Runs on"), cx)).child(t)
        });

        let start_with = fld(label(t!("Start with"), cx)).child(
            track(cx)
                .id("npj-start-with")
                .role(Role::RadioGroup)
                .aria_label(t!("Start with"))
                .child(
                    seg(
                        "npj-start".into(),
                        t!("The first chat open"),
                        start_on,
                        has_account,
                        cx,
                    )
                    .flex_1()
                    .when(!has_account, |d| {
                        d.tooltip(|window, cx| {
                            crate::tooltip::tip(t!("Needs an account")).build(window, cx)
                        })
                    })
                    .when(has_account, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.start_chat = true;
                            cx.notify();
                        }))
                    }),
                )
                .child(
                    seg(
                        "npj-empty".into(),
                        t!("An empty project"),
                        !start_on,
                        true,
                        cx,
                    )
                    .flex_1()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_chat = false;
                        cx.notify();
                    })),
                ),
        );

        let url = self.repo_url(cx);
        let body = div()
            .id("npj-bd")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(cpx(20.))
            .pt(cpx(6.))
            .pb(cpx(16.))
            .flex()
            .flex_col()
            // `.dlg.np .dlg-bd`: 16 between its parts.
            .gap(cpx(16.))
            .child(source)
            .children(git_fields)
            .children(folder_field)
            .child(name_field)
            .child(accounts)
            .children(runs_on)
            .child(start_with)
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line("npj-error", e, cx))
            })
            .when(cloning, |d| {
                d.child(
                    note(Some("Globe"), cx)
                        .id("npj-cloning")
                        .role(Role::Status)
                        .child(t!(
                            "Cloning {repo_label}… a big repository can take a few minutes.",
                            repo_label = url
                                .as_deref()
                                .map_or(t!("the repository").to_string(), repo_label)
                        )),
                )
            });
        // `.dlg.pinned .dlg-ft`: a hairline over it, 12 over and 14 under.
        let footer = div()
            .flex_none()
            .px(cpx(20.))
            .py(cpx(12.))
            .border_t_1()
            .border_color(hair(&theme))
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_size(cpx(13.))
                    .text_color(theme.muted_foreground)
                    .child(t!("Enter to create · Esc to cancel")),
            )
            .child(
                button("npj-cancel", t!("Cancel"), false, !cloning, cx).when(!cloning, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                }),
            )
            .child(
                button(
                    "npj-create",
                    if cloning {
                        t!("Cloning…")
                    } else if self.git {
                        t!("Clone and create")
                    } else {
                        t!("Create project")
                    },
                    true,
                    can_create,
                    cx,
                )
                .when(can_create, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.create(cx)))
                }),
            );
        // `.dlg.np.pinned`: 560 wide; the header and footer stay, the body scrolls.
        let dialog = frame("new-project-dialog", t!("New project"), 560., window, cx)
            .p_0()
            .gap_0()
            .overflow_hidden()
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => this.cancel(cx),
                    "enter" => this.create(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex_none()
                    .px(cpx(24.))
                    .pt(cpx(24.))
                    .pb(cpx(8.))
                    .child(header(
                        t!("New project"),
                        cx.listener(|this, _, _, cx| this.cancel(cx)),
                        cx,
                    )),
            )
            .child(body)
            .child(footer)
            .into_any_element();
        // A clone running must not be lost to a click beside the dialog.
        if cloning {
            hold_backdrop(dialog, window)
        } else {
            dialog
        }
    }
}

// ---- Edit project --------------------------------------------------------------------------

pub enum ProjectEvent {
    Save {
        id: String,
        name: String,
        folder: String,
        account: Option<String>,
    },
    Delete {
        id: String,
    },
    Cancel,
}

/// A project's name, folder and default account, and deleting it (the sidebar's project menu).
pub struct ProjectDialog {
    id: String,
    name: Entity<InputState>,
    folder: Entity<InputState>,
    accounts: Vec<(String, String)>,
    account: Option<String>,
    /// The other projects' names, lowercased: a name must be its own.
    taken: Vec<String>,
    /// It runs on another machine: its folder is not checked here.
    remote: bool,
    can_delete: bool,
    confirm_delete: bool,
    panes: usize,
    error: Option<String>,
    check: Option<FolderCheck>,
    _check: Option<Task<()>>,
    picking: Picking,
    focus: ModalFocus,
    _subscriptions: Vec<Subscription>,
}

impl ProjectDialog {
    pub fn new(
        config: &Config,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Self> {
        let ws = config.workspaces.iter().find(|w| w.id == id)?;
        let name = cx.new(|cx| InputState::new(window, cx).default_value(ws.name.clone()));
        let folder = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("No folder"))
                .default_value(ws.folder.clone())
        });
        let subs = vec![
            cx.subscribe_in(&name, window, |this, _, e: &InputEvent, _, cx| {
                if let InputEvent::Change = e {
                    this.error = None;
                    cx.notify();
                }
            }),
            cx.subscribe_in(&folder, window, |this, _, e: &InputEvent, _, cx| {
                if let InputEvent::Change = e {
                    this.error = None;
                    this.recheck(cx);
                }
            }),
        ];
        window.focus(&name.focus_handle(cx), cx);
        let mut dialog = ProjectDialog {
            id: id.into(),
            name,
            folder,
            accounts: config
                .accounts
                .iter()
                .map(|a| (a.id.clone(), a.name.clone()))
                .collect(),
            account: ws.account_id.clone(),
            taken: config
                .workspaces
                .iter()
                .filter(|w| w.id != id)
                .map(|w| w.name.to_lowercase())
                .collect(),
            remote: ws.machine_id.is_some(),
            can_delete: config.workspaces.len() > 1,
            confirm_delete: false,
            panes: ws.panes.len(),
            error: None,
            check: None,
            _check: None,
            picking: Picking::new(config),
            focus: ModalFocus::child_first(),
            _subscriptions: subs,
        };
        dialog.recheck(cx);
        Some(dialog)
    }

    fn folder_text(&self, cx: &App) -> String {
        self.folder.read(cx).value().trim().to_string()
    }

    fn recheck(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder_text(cx);
        if self.remote || folder.is_empty() {
            self._check = None;
            self.check = None;
            return cx.notify();
        }
        self._check = Some(check_folder(folder, cx, |this: &mut Self, c, cx| {
            this.check = Some(c);
            cx.notify();
        }));
        cx.notify();
    }

    fn folder_check(&self, cx: &App) -> Option<&FolderCheck> {
        let folder = self.folder_text(cx);
        self.check.as_ref().filter(|c| c.folder == folder)
    }

    /// Why the typed values can't be saved, if they can't.
    fn problem(&self, cx: &App) -> Option<String> {
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            return Some(t!("Give the project a name.").into());
        }
        if self.taken.contains(&name.to_lowercase()) {
            return Some(t!("A project named {name} exists.", name = name));
        }
        self.folder_check(cx).and_then(|c| c.error.clone())
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.problem(cx) {
            self.error = Some(e);
            return cx.notify();
        }
        cx.emit(ProjectEvent::Save {
            id: self.id.clone(),
            name: self.name.read(cx).value().to_string(),
            folder: self.folder.read(cx).value().to_string(),
            account: self.account.clone(),
        });
    }
}

impl EventEmitter<ProjectEvent> for ProjectDialog {}
impl EventEmitter<PinFolders> for ProjectDialog {}

impl Render for ProjectDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(picker) = self.picking.picker.clone() {
            self.focus.refocus_child();
            return picker.into_any_element();
        }
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let chip = |id: SharedString, label: String, on: bool| {
            crate::settings::screen::seg_button(id, label, on, cx)
        };
        let mut accounts = vec![chip(
            "pj-acct-none".into(),
            t!("App default").into(),
            self.account.is_none(),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.account = None;
            cx.notify();
        }))
        .into_any_element()];
        for (id, name) in &self.accounts {
            let pick = id.clone();
            accounts.push(
                chip(
                    SharedString::from(format!("pj-acct-{id}")),
                    name.clone(),
                    self.account.as_ref() == Some(id),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.account = Some(pick.clone());
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        let delete_note = tn!(
            self.panes,
            "Delete this project? Its {n} pane stops.",
            "Delete this project? Its {n} panes stop."
        );
        let check = self.folder_check(cx).cloned();
        let problem = self.problem(cx);
        let can_save = problem.is_none();
        // A typed name problem shows as you type; the folder's once checked.
        let shown = self.error.clone().or(problem);
        frame("project-dialog", t!("Project"), 500., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => cx.emit(ProjectEvent::Cancel),
                    "enter" => this.save(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(header(
                "Project",
                cx.listener(|_, _, _, cx| cx.emit(ProjectEvent::Cancel)),
                cx,
            ))
            .child(label(t!("Name"), cx))
            .child(crate::page::field(&self.name, false, false, cx))
            .child(label(t!("Folder (where its new chats start)"), cx))
            .child(folder_row(
                &self.folder,
                check.and_then(|c| c.branch),
                cx.listener(|this, _, window, cx| {
                    let folder = this.folder.clone();
                    Picking::open(
                        &folder,
                        |d: &mut Self| &mut d.picking,
                        |pins, cx| cx.emit(PinFolders(pins)),
                        this,
                        window,
                        cx,
                    )
                }),
                cx,
            ))
            .when(self.remote, |d| {
                d.child(hint(
                    t!("This project runs on another machine: the folder is there."),
                    cx,
                ))
            })
            .child(label(t!("Account for its chats"), cx))
            .child(div().flex().flex_wrap().gap_2().children(accounts))
            .when_some(shown, |d, e| d.child(error_line("pj-error", e, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(self.can_delete && !self.confirm_delete, |d| {
                        d.child(
                            button("pj-delete", t!("Delete…"), false, true, cx)
                                .text_color(theme.danger)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_delete = true;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(self.confirm_delete, |d| {
                        let id = self.id.clone();
                        d.child(
                            div()
                                .text_size(rems(0.8125))
                                .text_color(theme.danger)
                                .child(delete_note),
                        )
                        .child(
                            button("pj-really", t!("Delete"), false, true, cx)
                                .text_color(theme.danger)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(ProjectEvent::Delete { id: id.clone() });
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        button("pj-cancel", t!("Cancel"), false, true, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectEvent::Cancel))),
                    )
                    .child(
                        button("pj-save", t!("Save"), true, can_save, cx).when(can_save, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                        }),
                    ),
            )
            .into_any_element()
    }
}

// ---- A question with a few answers -------------------------------------------------------

pub enum ChoiceEvent {
    Pick(String),
    Cancel,
}

/// A short question with its answers: "Continue as…", and switching at the limit.
pub struct ChoiceDialog {
    title: String,
    message: String,
    /// (id, label, detail)
    choices: Vec<(String, String, String)>,
    cancel: String,
    /// The answer arrows move to and Enter picks.
    selected: usize,
    focus: ModalFocus,
}

impl ChoiceDialog {
    pub fn new(
        title: impl Into<String>,
        message: impl Into<String>,
        choices: Vec<(String, String, String)>,
        cancel: impl Into<String>,
    ) -> Self {
        ChoiceDialog {
            title: title.into(),
            message: message.into(),
            choices,
            cancel: cancel.into(),
            selected: 0,
            focus: ModalFocus::new(),
        }
    }
}

impl EventEmitter<ChoiceEvent> for ChoiceDialog {}

impl Render for ChoiceDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let count = self.choices.len();
        let choices = self
            .choices
            .iter()
            .enumerate()
            .map(|(n, (id, label, detail))| {
                let pick = id.clone();
                let on = n == self.selected;
                div()
                    .id(SharedString::from(format!("choice-{id}")))
                    .a11y_button(format!("{label} {detail}"))
                    .px(cpx(10.))
                    .py(cpx(7.))
                    .rounded(crate::tokens::r2())
                    .when(on, |d| d.bg(fill2(&theme)))
                    .when(!on, |d| {
                        d.child(crate::motion::glow(None, fill(&theme), crate::tokens::r2()))
                    })
                    .cursor_pointer()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child(div().font_weight(FontWeight::MEDIUM).child(label.clone()))
                    .child(
                        div()
                            .flex_1()
                            .text_size(rems(0.8125))
                            .text_color(theme.muted_foreground)
                            .child(detail.clone()),
                    )
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(ChoiceEvent::Pick(pick.clone()))),
                    )
            });
        frame("choice-dialog", self.title.clone(), 460., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => cx.emit(ChoiceEvent::Cancel),
                    "down" | "tab" if count > 0 => {
                        this.selected = (this.selected + 1) % count;
                        cx.notify();
                    }
                    "up" if count > 0 => {
                        this.selected = (this.selected + count - 1) % count;
                        cx.notify();
                    }
                    "enter" => match this.choices.get(this.selected) {
                        Some((id, _, _)) => cx.emit(ChoiceEvent::Pick(id.clone())),
                        None => cx.emit(ChoiceEvent::Cancel),
                    },
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(header(
                self.title.clone(),
                cx.listener(|_, _, _, cx| cx.emit(ChoiceEvent::Cancel)),
                cx,
            ))
            .when(!self.message.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(rems(0.8125))
                        .text_color(theme.muted_foreground)
                        .child(self.message.clone()),
                )
            })
            .children(choices)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(hint(t!("Enter to choose · Esc to cancel"), cx)),
                    )
                    .child(
                        button("choice-cancel", self.cancel.clone(), false, true, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ChoiceEvent::Cancel))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{action_items, chat_items, pane_status_label, Does, PaletteChat, PaletteCommand};

    fn chat(pinned: bool, settled: bool, snoozed: bool) -> PaletteChat {
        PaletteChat {
            id: "p1".into(),
            title: "fix login".into(),
            project: "web".into(),
            pinned,
            chat: false,
            snoozed,
            settled,
            snooze: vec![
                ("In 1 hour".into(), 1_000, "15:00".into()),
                ("Tomorrow".into(), 2_000, "Tomorrow 09:00".into()),
            ],
        }
    }

    #[test]
    fn each_project_action_is_a_run_row() {
        let mut ws = beekumi_core::config::default_config().active().clone();
        assert!(action_items(&ws).is_empty());
        ws.actions.push(beekumi_core::config::ProjectAction {
            id: "x1".into(),
            name: "Dev server".into(),
            command: "npm run dev".into(),
            icon: String::new(),
        });
        let rows = action_items(&ws);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Run action: Dev server");
        assert_eq!(rows[0].detail, "npm run dev");
        assert!(
            rows[0].action
                == Does::Command(PaletteCommand::RunAction {
                    workspace: ws.id.clone(),
                    action: "x1".into(),
                })
        );
    }

    #[test]
    fn chat_commands_as_in_the_react_palette() {
        let (rows, presets) = chat_items(chat(false, false, false));
        let labels: Vec<_> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Pin chat: fix login",
                "Settle chat: fix login",
                "Snooze chat…"
            ]
        );
        assert_eq!(rows[0].detail, "web");
        assert_eq!(rows[1].detail, "done for now; back on its next turn");
        assert_eq!(rows[2].detail, "fix login: hide it until later");
        assert!(rows[2].action == Does::SnoozeMenu);
        assert_eq!(presets[0].label, "Snooze until in 1 hour");
        assert_eq!(presets[1].detail, "Tomorrow 09:00");
        assert!(presets[1].action == Does::Command(PaletteCommand::Snooze("p1".into(), 2_000)));
    }

    #[test]
    fn a_chat_can_be_forked_first() {
        let (rows, _) = chat_items(PaletteChat {
            chat: true,
            ..chat(false, false, false)
        });
        assert_eq!(rows[0].label, "Fork chat: fix login");
        assert_eq!(
            rows[0].detail,
            "A new chat that carries this conversation on"
        );
        assert!(rows[0].action == Does::Command(PaletteCommand::Fork("p1".into())));
        assert!(rows[1].action == Does::Command(PaletteCommand::Learn("p1".into())));
        assert_eq!(rows.len(), 5);
    }

    #[test]
    fn a_pinned_settled_or_snoozed_chat_offers_the_way_back() {
        let (rows, _) = chat_items(chat(true, true, false));
        assert_eq!(rows[0].label, "Unpin chat: fix login");
        assert_eq!(rows[1].label, "Back to the list: fix login");
        assert_eq!(rows[1].detail, "settled");
        assert!(rows[1].action == Does::Command(PaletteCommand::Wake("p1".into())));
        let (rows, _) = chat_items(chat(false, false, true));
        assert_eq!(rows[1].detail, "snoozed");
    }

    #[test]
    fn status_words() {
        assert_eq!(pane_status_label("idle"), "idle");
        assert_eq!(pane_status_label("approval"), "needs approval");
        assert_eq!(pane_status_label("background"), "in background");
        assert_eq!(pane_status_label("login"), "login needed");
    }

    #[test]
    fn fuzzy() {
        assert!(super::fuzzy_match("Beekumi · org-info", "kumi org"));
        assert!(!super::fuzzy_match("Beekumi · org-info", "bko"));
        assert!(super::fuzzy_match("Close pane", "close p"));
        // Words, not scattered letters: "site" isn't in "Beekumi Website" as a word part.
        assert!(super::fuzzy_match(
            "Preview: open for Site test",
            "open for site"
        ));
        assert!(!super::fuzzy_match(
            "Preview: open for Beekumi Website",
            "for site test"
        ));
        assert!(!super::fuzzy_match("shell", "zsh"));
        assert!(super::fuzzy_match("anything", ""));
    }

    #[test]
    fn suggests_a_task_branch_from_the_date_and_time() {
        use chrono::TimeZone;
        let at = chrono::Utc.with_ymd_and_hms(2026, 11, 5, 9, 42, 0).unwrap();
        assert_eq!(super::suggest_branch(at), "task-1105-0942");
        assert!(beekumi_git::valid_branch_name(&super::suggest_branch(
            chrono::Local::now()
        )));
    }

    #[test]
    fn the_close_dialog_names_what_stops_with_the_window() {
        let line = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            super::tied_line(&names)
        };
        assert_eq!(
            line(&["the side chat of “A”"]),
            "The side chat of “A” runs in this window, not in the background, and stops when \
             Beekumi quits."
        );
        assert!(line(&["“A”", "“B”"]).starts_with("“A” and “B” run in"));
        assert!(line(&["1", "2", "3", "4", "5"]).starts_with("1, 2, 3 and 2 more run in"));
    }
}

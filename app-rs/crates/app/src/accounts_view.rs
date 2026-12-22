//! Accounts (`AccountsView.tsx`, a Settings page in 2.16): one table of every account grouped
//! by folder (drag a row onto a folder heading to move it), with a provider column, a ⋯ menu
//! per row and a details panel for the selected one. Adding goes through the Add account
//! dialog (`add.rs`). The view says what the user asked for; the window changes the config,
//! reports errors back and hands the saved config in again (`sync`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::switch::Switch;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use crate::settings::screen::{
    self as ui, button, dialog_body, dialog_foot, dialog_head, dialog_layer, fa, field, hair, ic,
    icon_button, initial, menu_layer, mu, provider_logo, z, Btn, MenuItem,
};
use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::config::{Account, Config};
use wraithgrid_core::types::ACCOUNT_COLORS;

mod add;
mod folders;
pub use folders::FolderOp;

/// An account's and a folder's longest name (`maxLength={64}`, UTF-16 units as the field
/// counts them).
const NAME_MAX: usize = 64;

/// Whether a name typed so far fits `NAME_MAX`.
fn within_name_max(text: &str) -> bool {
    text.encode_utf16().count() <= NAME_MAX
}

/// How long Copy shows its tick (`CopyButton`).
const COPIED_MS: u64 = 1200;

pub enum AccountsEvent {
    Add {
        name: String,
        cli: AgentCli,
        color: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Remove {
        id: String,
        /// "Also delete its config dir".
        delete_dir: bool,
    },
    /// An existing config dir as an account of `cli`, where it is.
    Import {
        dir: String,
        cli: AgentCli,
    },
    Color {
        id: String,
        color: String,
    },
    Login {
        id: String,
    },
    /// Add account's "Set its path…": Settings' path for a CLI.
    CliPath {
        cli: AgentCli,
        path: String,
    },
    /// Add account's own sign-in finished: the account reads as signed in (`markSignedIn`).
    SignedIn {
        id: String,
    },
    /// New pane, with this account picked.
    OpenPane {
        id: String,
    },
    /// Account folders (`accountFolders`) and which folder an account is in.
    Folder(FolderOp),
    Close,
}

/// What an account's chats last said about its login (`accountInfo`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoginInfo {
    pub email: Option<String>,
    pub plan: Option<String>,
}

/// "email · plan", or None when neither is known.
fn login_line(info: Option<&LoginInfo>) -> Option<String> {
    let info = info?;
    let parts: Vec<&str> = [info.email.as_deref(), info.plan.as_deref()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The changes to the config an event asks for that need nothing but the config: Ok(true)
/// when it changed. Remove, Login, OpenPane and Close are the window's.
pub fn apply(
    next: &mut Config,
    event: &AccountsEvent,
    home: &std::path::Path,
) -> Result<bool, String> {
    use wraithgrid_core::accounts as acc;
    match event {
        AccountsEvent::Add { name, cli, color } => {
            acc::add_account(next, name, color, *cli, home).map(|_| true)
        }
        AccountsEvent::Rename { id, name } => {
            if next.account(id).is_some_and(|a| a.name == name.trim()) {
                return Ok(false);
            }
            acc::rename_account(next, id, name).map(|_| true)
        }
        AccountsEvent::Import { dir, cli } => {
            let id = acc::import_account(next, dir)?;
            if let Some(a) = next.accounts.iter_mut().find(|a| a.id == id) {
                a.cli = *cli;
            }
            Ok(true)
        }
        AccountsEvent::CliPath { cli, path } => {
            if *cli == AgentCli::Claude {
                next.claude_path = path.clone();
            } else {
                next.settings.cli_paths.retain(|(c, _)| c != cli);
                next.settings.cli_paths.push((*cli, path.clone()));
            }
            Ok(true)
        }
        AccountsEvent::SignedIn { id } => match next.accounts.iter_mut().find(|a| &a.id == id) {
            Some(a) if !a.signed_in => {
                a.signed_in = true;
                Ok(true)
            }
            _ => Ok(false),
        },
        AccountsEvent::Color { id, color } => {
            let valid = ACCOUNT_COLORS
                .iter()
                .any(|(_, v)| v.eq_ignore_ascii_case(color));
            match next.accounts.iter_mut().find(|a| &a.id == id) {
                Some(a) if valid && !a.color.eq_ignore_ascii_case(color) => {
                    a.color = color.clone();
                    Ok(true)
                }
                _ => Ok(false),
            }
        }
        AccountsEvent::Folder(op) => {
            match op {
                FolderOp::Create(name) => {
                    acc::create_folder(next, name);
                }
                FolderOp::Rename(id, name) => acc::rename_folder(next, id, name),
                FolderOp::Toggle(id) => acc::toggle_folder(next, id),
                FolderOp::Delete(id) => acc::delete_folder(next, id),
                FolderOp::Move(id, to) => acc::move_account_to_folder(next, id, to.as_deref()),
            }
            Ok(true)
        }
        AccountsEvent::Remove { .. }
        | AccountsEvent::Login { .. }
        | AccountsEvent::OpenPane { .. }
        | AccountsEvent::Close => Ok(false),
    }
}

/// The accounts a search and a provider filter leave (`shown`).
fn shown<'a>(
    accounts: &'a [Account],
    query: &str,
    provider: Option<AgentCli>,
    info: &HashMap<String, LoginInfo>,
) -> Vec<&'a Account> {
    let q = query.trim().to_lowercase();
    accounts
        .iter()
        .filter(|a| provider.is_none_or(|p| a.cli == p))
        .filter(|a| {
            q.is_empty()
                || a.name.to_lowercase().contains(&q)
                || a.cli.spec().label.to_lowercase().contains(&q)
                || info
                    .get(&a.id)
                    .and_then(|i| i.email.as_deref())
                    .is_some_and(|e| e.to_lowercase().contains(&q))
        })
        .collect()
}

/// How many panes, in every project, belong to an account.
fn panes_of(config: &Config, id: &str) -> usize {
    config
        .workspaces
        .iter()
        .flat_map(|w| w.panes.iter())
        .filter(|p| p.account_id.as_deref() == Some(id))
        .count()
}

/// What "Overall" sharing gives an account of each provider (main's SHARE_SPECS).
fn shared_note(cli: AgentCli) -> Option<&'static str> {
    match cli {
        AgentCli::Claude => {
            Some("Shares CLAUDE.md, skills and plugins with your other Claude Code accounts.")
        }
        AgentCli::Codex => {
            Some("Shares AGENTS.md, skills and prompts with your other Codex accounts.")
        }
        AgentCli::Gemini => {
            Some("Shares GEMINI.md, commands and skills with your other Gemini accounts.")
        }
        AgentCli::Copilot => {
            Some("Shares instructions, agents and skills with your other Copilot accounts.")
        }
        AgentCli::Qwen => {
            Some("Shares QWEN.md, commands, skills and agents with your other Qwen Code accounts.")
        }
        _ => None,
    }
}

/// "Remove account …?" (`RemoveAccountDialog`).
struct Removing {
    id: String,
    delete_dir: bool,
    error: Option<String>,
}

pub struct AccountsView {
    focus: FocusHandle,
    config: Config,
    /// A config handed in without a window (`sync`); applied at the next draw.
    pending: Option<Config>,
    info: HashMap<String, LoginInfo>,
    search: Option<Entity<InputState>>,
    provider: Option<AgentCli>,
    selected: Option<String>,
    /// The row just added: marked, with "Open a pane", for a few seconds.
    fresh: Option<(String, Task<()>)>,
    /// The ⋯ (or right-click) menu of a row.
    menu: Option<(String, Point<Pixels>)>,
    /// The details panel's name field, for the selected account.
    name: Option<(String, Entity<InputState>, Subscription)>,
    name_error: Option<String>,
    removing: Option<Removing>,
    add: Option<add::AddDialog>,
    /// What the window could not do, shown where it was asked.
    pub error: Option<String>,
    folders: folders::Folders,
    add_from_env: bool,
    /// The details' Copy shows a tick until this ends.
    copied: Option<Task<()>>,
    /// The details' Folder select's list is open.
    folder_open: bool,
    /// The row being dragged (its place stays empty) and the rows' width as last drawn.
    drag_id: Rc<RefCell<Option<String>>>,
    row_w: Rc<Cell<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl AccountsView {
    pub fn new(config: &Config, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        AccountsView {
            focus: cx.focus_handle(),
            config: config.clone(),
            pending: None,
            info: HashMap::new(),
            search: None,
            provider: None,
            selected: None,
            fresh: None,
            menu: None,
            name: None,
            name_error: None,
            removing: None,
            add: None,
            error: None,
            folders: folders::Folders::default(),
            add_from_env: false,
            copied: None,
            folder_open: false,
            drag_id: Rc::new(RefCell::new(None)),
            row_w: Rc::new(Cell::new(px(0.))),
            _subscriptions: vec![],
        }
    }

    /// What each account's chats said about its login.
    pub fn set_info(&mut self, info: HashMap<String, LoginInfo>, cx: &mut Context<Self>) {
        self.info = info;
        cx.notify();
    }

    /// The saved config after a change, shown in place.
    pub fn set_config(&mut self, config: &Config, window: &mut Window, cx: &mut Context<Self>) {
        let before: Vec<String> = self.config.accounts.iter().map(|a| a.id.clone()).collect();
        self.config = config.clone();
        self.pending = None;
        let added: Vec<String> = config
            .accounts
            .iter()
            .filter(|a| !before.contains(&a.id))
            .map(|a| a.id.clone())
            .collect();
        if let Some(id) = added.first() {
            self.on_added(id.clone(), window, cx);
        }
        self.add_synced(cx);
        if self
            .selected
            .as_ref()
            .is_some_and(|id| config.account(id).is_none())
        {
            self.selected = None;
        }
        if let Some((id, input, _)) = &self.name {
            match config.account(id) {
                None => self.name = None,
                Some(a)
                    if !input.focus_handle(cx).is_focused(window)
                        && input.read(cx).value() != a.name =>
                {
                    let name = a.name.clone();
                    input.update(cx, |i, cx| i.set_value(name, window, cx));
                }
                _ => {}
            }
        }
        if self
            .removing
            .as_ref()
            .is_some_and(|r| config.account(&r.id).is_none())
        {
            self.removing = None;
        }
        self.error = None;
        self.folders.forget_gone(config);
        cx.notify();
    }

    /// The config as the window saved it, when no window is at hand (Settings passes every
    /// change on): applied at the next draw.
    pub fn sync(&mut self, config: &Config, cx: &mut Context<Self>) {
        if *config != self.config {
            self.pending = Some(config.clone());
            cx.notify();
        }
    }

    /// Opened from "No accounts yet" (New pane, New project) or Mods: the Add account dialog,
    /// on its sign-in choice with the existing login picked for `import`.
    pub fn start(&mut self, import: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_add(import, window, cx);
    }

    fn ensure_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(s) = &self.search {
            return s.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search accounts"));
        self._subscriptions
            .push(cx.subscribe(&input, |_, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    cx.notify();
                }
            }));
        self.search = Some(input.clone());
        input
    }

    fn query(&self, cx: &App) -> String {
        self.search
            .as_ref()
            .map(|s| s.read(cx).value().to_string())
            .unwrap_or_default()
    }

    /// Selects a row (or unselects it), with the details panel's name field for it.
    fn select(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = id.clone();
        self.name_error = None;
        self.folder_open = false;
        self.copied = None;
        self.name =
            id.and_then(|id| {
                let a = self.config.account(&id)?;
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Name")
                        .default_value(a.name.clone())
                        .validate(|t, _| within_name_max(t))
                });
                let aid = id.clone();
                let sub =
                    cx.subscribe_in(&input, window, move |this, input, e: &InputEvent, _, cx| {
                        match e {
                            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                                let name = input.read(cx).value().trim().to_string();
                                this.save_name(&aid, name, cx);
                            }
                            InputEvent::Change if this.name_error.take().is_some() => {
                                cx.notify();
                            }
                            _ => {}
                        }
                    });
                Some((id, input, sub))
            });
        cx.notify();
    }

    fn save_name(&mut self, id: &str, name: String, cx: &mut Context<Self>) {
        let Some(a) = self.config.account(id) else {
            return;
        };
        if name.is_empty() || name == a.name {
            return;
        }
        let clash = self
            .config
            .accounts
            .iter()
            .any(|b| b.id != id && b.name.to_lowercase() == name.to_lowercase());
        if clash {
            self.name_error = Some("An account with that name already exists.".into());
            return cx.notify();
        }
        cx.emit(AccountsEvent::Rename {
            id: id.to_string(),
            name,
        });
    }

    /// "Rename" in a row's menu: its details, with the name selected.
    fn rename(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.select(Some(id), window, cx);
        if let Some((_, input, _)) = &self.name {
            let input = input.clone();
            window.focus(&input.focus_handle(cx), cx);
            window.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx);
        }
    }

    fn reveal(&self, dir: &str, cx: &mut Context<Self>) {
        let home = wraithgrid_core::paths::home_dir();
        cx.reveal_path(&wraithgrid_core::paths::resolve_user_path(dir, &home));
    }

    fn mark_fresh(&mut self, id: String, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(6))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.fresh = None;
                cx.notify();
            });
        });
        self.fresh = Some((id, task));
    }

    /// A row's ⋯ menu (`rowMenu`).
    fn row_menu(&self, a: &Account) -> Vec<(MenuItem, RowAct)> {
        let mut items = vec![
            (MenuItem::new("Open a pane", "Terminal"), RowAct::OpenPane),
            (
                MenuItem::new(
                    if a.signed_in {
                        "Sign in again"
                    } else {
                        "Sign in"
                    },
                    "Login",
                ),
                RowAct::Login,
            ),
            (MenuItem::new("Rename", "Rename"), RowAct::Rename),
            (
                MenuItem::new("Show config folder", "Folder"),
                RowAct::Reveal,
            ),
        ];
        let mut moves: Vec<(MenuItem, RowAct)> = self
            .config
            .account_folders
            .iter()
            .filter(|f| Some(&f.id) != a.folder_id.as_ref())
            .map(|f| {
                (
                    MenuItem::new(f.name.clone(), "Folder"),
                    RowAct::Move(Some(f.id.clone())),
                )
            })
            .collect();
        if a.folder_id.is_some() {
            moves.push((MenuItem::new("No folder", "Folder"), RowAct::Move(None)));
        }
        if let Some((first, _)) = moves.first_mut() {
            first.heading = Some("Move to");
            first.divider = true;
        }
        items.extend(moves);
        let mut rm = MenuItem::new("Remove…", "Trash");
        rm.danger = true;
        rm.divider = true;
        items.push((rm, RowAct::Remove));
        items
    }

    fn row_act(&mut self, id: String, act: RowAct, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        match act {
            RowAct::OpenPane => cx.emit(AccountsEvent::OpenPane { id }),
            RowAct::Login => cx.emit(AccountsEvent::Login { id }),
            RowAct::Rename => self.rename(id, window, cx),
            RowAct::Reveal => {
                if let Some(a) = self.config.account(&id) {
                    let dir = a.config_dir.clone();
                    self.reveal(&dir, cx);
                }
            }
            RowAct::Move(to) => cx.emit(AccountsEvent::Folder(FolderOp::Move(id, to))),
            RowAct::Remove => self.ask_remove(id, cx),
        }
        cx.notify();
    }

    fn ask_remove(&mut self, id: String, cx: &mut Context<Self>) {
        self.removing = Some(Removing {
            id,
            delete_dir: false,
            error: None,
        });
        self.error = None;
        cx.notify();
    }
}

#[derive(Clone)]
enum RowAct {
    OpenPane,
    Login,
    Rename,
    Reveal,
    Move(Option<String>),
    Remove,
}

impl EventEmitter<AccountsEvent> for AccountsView {}

impl Focusable for AccountsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The table's columns (`.acc-tr`'s grid): Account 1.5fr (170 at least), Provider 1fr (110),
/// Status 1fr (120), Open panes 84px, then the actions.
fn columns(cells: [AnyElement; 4], acts: Option<AnyElement>) -> Vec<AnyElement> {
    let [name, prov, status, num] = cells;
    let col = |grow: f32, min: f32, el: AnyElement| {
        div()
            .flex_grow(grow)
            .flex_shrink(1.)
            .flex_basis(px(0.))
            .min_w(z(min))
            .flex()
            .items_center()
            .overflow_hidden()
            .child(el)
            .into_any_element()
    };
    let mut out = vec![
        col(1.5, 170., name),
        col(1., 110., prov),
        col(1., 120., status),
        div().w(z(84.)).flex_none().child(num).into_any_element(),
    ];
    if let Some(acts) = acts {
        out.push(
            div()
                .flex_none()
                .flex()
                .justify_end()
                .items_center()
                .gap(z(6.))
                .child(acts)
                .into_any_element(),
        );
    }
    out
}

impl AccountsView {
    fn provider_cell(cli: AgentCli, name: &str, cx: &App) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(z(7.))
            .text_color(mu(cx))
            .whitespace_nowrap()
            .child(
                div()
                    .flex_none()
                    .size(z(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(provider_logo(cli.as_str(), name, 12., cx)),
            )
            .child(cli.spec().label)
            .into_any_element()
    }

    fn status_cell(&self, a: &Account, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if a.signed_in {
            return div()
                .flex()
                .items_center()
                .gap(z(6.))
                .text_color(mu(cx))
                .whitespace_nowrap()
                .child(div().size(z(6.)).rounded_full().bg(theme.success))
                .child("Signed in")
                .into_any_element();
        }
        let id = a.id.clone();
        div()
            .flex()
            .items_center()
            .gap(z(6.))
            .text_color(theme.warning)
            .whitespace_nowrap()
            .child(ic("Warn", 13., theme.warning))
            .child("Not signed in")
            .when(!compact, |d| {
                d.child(
                    div().ml(z(4.)).child(
                        button(
                            SharedString::from(format!("acc-signin-{}", a.id)),
                            "Sign in",
                            None,
                            Btn::Plain,
                            true,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(AccountsEvent::Login { id: id.clone() })
                        })),
                    ),
                )
            })
            .into_any_element()
    }

    fn account_row(&self, a: &Account, rule: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.selected.as_ref() == Some(&a.id);
        let fresh = self.fresh.as_ref().is_some_and(|(id, _)| *id == a.id);
        let line = login_line(self.info.get(&a.id));
        let (hover, sel) = (ui::fill(cx), ui::fill2(cx));
        let name = div()
            .flex()
            .items_center()
            .gap(z(10.))
            .min_w(px(0.))
            .child(initial(&a.name, 26., cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(0.))
                    .line_height(relative(1.35))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(a.name.clone()),
                    )
                    .when_some(line, |d, l| {
                        d.child(
                            div()
                                .text_size(z(12.))
                                .text_color(fa(cx))
                                .truncate()
                                .child(l),
                        )
                    }),
            )
            .into_any_element();
        let num = div()
            .font_family(crate::terminal::mono(cx))
            .text_size(z(12.))
            .text_color(mu(cx))
            .child(panes_of(&self.config, &a.id).to_string())
            .into_any_element();
        let (more_id, pane_id, sel_id, menu_id) =
            (a.id.clone(), a.id.clone(), a.id.clone(), a.id.clone());
        let acts = div()
            .flex()
            .items_center()
            .gap(z(6.))
            .when(fresh, |d| {
                d.child(
                    button(
                        SharedString::from(format!("acc-fresh-{}", a.id)),
                        "Open a pane",
                        Some("Terminal"),
                        Btn::Plain,
                        true,
                        true,
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(AccountsEvent::OpenPane {
                            id: pane_id.clone(),
                        })
                    })),
                )
            })
            .child(
                icon_button(
                    SharedString::from(format!("acc-more-{}", a.id)),
                    "More",
                    format!("Actions for {}", a.name),
                    28.,
                    cx,
                )
                .tooltip(|window, cx| crate::tooltip::tip("Actions").build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let at = e.position - point(px(172.), px(-18.));
                        this.menu = Some((more_id.clone(), at));
                        cx.notify();
                    }),
                ),
            )
            .into_any_element();
        let drag = folders::AccountDrag {
            id: a.id.clone(),
            name: a.name.clone(),
            line: login_line(self.info.get(&a.id)),
            cli: a.cli,
            signed_in: a.signed_in,
            panes: panes_of(&self.config, &a.id),
            width: self.row_w.get(),
        };
        // While it is carried the row itself moves (the drag view); its place stays empty.
        let carried =
            cx.has_active_drag() && self.drag_id.borrow().as_deref() == Some(a.id.as_str());
        let slot = self.drag_id.clone();
        let ring = theme.ring;
        div()
            .id(SharedString::from(format!("acc-row-{}", a.id)))
            .role(Role::Row)
            .aria_label(a.name.clone())
            .aria_selected(selected)
            // A Tab stop; Enter selects it (`tabIndex={0}`, `.acc-tr:focus-visible`).
            .tab_index(0)
            .focus_visible(move |s| {
                s.shadow(vec![BoxShadow {
                    color: ring,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(1.),
                    inset: true,
                }])
            })
            .when(carried, |d| d.opacity(0.))
            .min_h(z(52.))
            .px(z(8.))
            .py(z(8.))
            .flex()
            .items_center()
            .gap(z(12.))
            .border_t_1()
            .border_color(if rule { hair(cx) } else { transparent_black() })
            .text_size(z(13.))
            .when(selected || fresh, |d| d.bg(sel))
            .when(!selected && !fresh, |d| d.hover(move |d| d.bg(hover)))
            .children(columns(
                [
                    name,
                    Self::provider_cell(a.cli, &a.name, cx),
                    self.status_cell(a, false, cx),
                    num,
                ],
                Some(acts),
            ))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                let next = (e.is_keyboard() || this.selected.as_ref() != Some(&sel_id))
                    .then(|| sel_id.clone());
                this.select(next, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.menu = Some((menu_id.clone(), e.position));
                    cx.notify();
                }),
            )
            .on_drag(drag, move |d, _, _, cx| {
                *slot.borrow_mut() = Some(d.id.clone());
                cx.new(|_| d.clone())
            })
            .text_color(theme.foreground)
            .into_any_element()
    }

    fn table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.query(cx);
        let accounts = self.config.accounts.clone();
        let providers: Vec<AgentCli> = AgentCli::ALL
            .iter()
            .copied()
            .filter(|c| accounts.iter().any(|a| a.cli == *c))
            .collect();
        let provider = self.provider.filter(|p| providers.contains(p));
        let shown: Vec<Account> = shown(&accounts, &query, provider, &self.info)
            .into_iter()
            .cloned()
            .collect();
        let filtering = !query.trim().is_empty() || provider.is_some();
        let folders = self.config.account_folders.clone();
        let head = div()
            .px(z(8.))
            .pb(z(7.))
            .flex()
            .items_center()
            .gap(z(12.))
            .text_size(z(12.))
            .text_color(fa(cx))
            .children(columns(
                [
                    div().child("Account").into_any_element(),
                    div().child("Provider").into_any_element(),
                    div().child("Status").into_any_element(),
                    div().child("Open panes").into_any_element(),
                ],
                None,
            ));
        let mut groups: Vec<AnyElement> = vec![];
        let mut first_group = true;
        for f in &folders {
            let list: Vec<&Account> = shown
                .iter()
                .filter(|a| a.folder_id.as_ref() == Some(&f.id))
                .collect();
            if filtering && list.is_empty() {
                continue;
            }
            let rows: Vec<AnyElement> = list
                .iter()
                .enumerate()
                .map(|(i, a)| self.account_row(a, i > 0, cx))
                .collect();
            groups.push(self.group(Some(f.clone()), rows, true, first_group, cx));
            first_group = false;
        }
        let loose: Vec<&Account> = shown
            .iter()
            .filter(|a| {
                a.folder_id
                    .as_ref()
                    .is_none_or(|f| !folders.iter().any(|x| &x.id == f))
            })
            .collect();
        if folders.is_empty() || !loose.is_empty() || !filtering {
            let head = !folders.is_empty();
            let rows: Vec<AnyElement> = loose
                .iter()
                .enumerate()
                .map(|(i, a)| self.account_row(a, i > 0 || !head, cx))
                .collect();
            groups.push(self.group(None, rows, head, first_group, cx));
        }
        let row_w = self.row_w.clone();
        div()
            .id("acc-tbl")
            .role(Role::Table)
            .aria_label("Accounts")
            .relative()
            .flex()
            .flex_col()
            .child(
                canvas(move |b, _, _| row_w.set(b.size.width), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(head)
            .children(groups)
            .when(filtering && shown.is_empty(), |d| {
                d.child(
                    div()
                        .px(z(8.))
                        .pt(z(10.))
                        .pb(z(14.))
                        .text_size(z(12.))
                        .text_color(fa(cx))
                        .child("No accounts match."),
                )
            })
            .into_any_element()
    }

    /// The bar over the table: search, the provider filter, New folder.
    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.ensure_search(window, cx);
        let accounts = &self.config.accounts;
        let providers: Vec<AgentCli> = AgentCli::ALL
            .iter()
            .copied()
            .filter(|c| accounts.iter().any(|a| a.cli == *c))
            .collect();
        let active = self.provider.filter(|p| providers.contains(p));
        let seg = (providers.len() > 1).then(|| {
            let mut choices: Vec<Option<AgentCli>> = vec![None];
            choices.extend(providers.iter().map(|p| Some(*p)));
            ui::seg_track(cx).children(choices.into_iter().map(|c| {
                let n = match c {
                    Some(c) => accounts.iter().filter(|a| a.cli == c).count(),
                    None => accounts.len(),
                };
                let label = c.map_or("All", |c| c.spec().label);
                ui::seg_item(
                    SharedString::from(format!("acc-prov-{}", c.map_or("all", |c| c.as_str()))),
                    label,
                    active == c,
                    cx,
                )
                .child(div().text_color(fa(cx)).child(n.to_string()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.provider = c;
                    cx.notify();
                }))
            }))
        });
        let n = self.config.account_folders.len();
        let can = n < wraithgrid_core::accounts::FOLDERS_MAX;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(z(8.))
            .child(
                div()
                    .w(z(260.))
                    .child(field(&search, Some("Search"), 38., cx)),
            )
            .children(seg)
            .child(div().flex_1())
            .child(
                button(
                    "acc-newf",
                    "New folder",
                    Some("Folder"),
                    Btn::Ghost,
                    false,
                    can,
                    cx,
                )
                .text_color(cx.theme().foreground)
                .when(can, |d| {
                    d.on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AccountsEvent::Folder(FolderOp::Create(format!(
                            "Folder {}",
                            n + 1
                        ))))
                    }))
                }),
            )
            .into_any_element()
    }

    /// The selected account's details (`Details`).
    fn details(&self, a: &Account, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let info = self.info.get(&a.id).cloned().unwrap_or_default();
        let faint = fa(cx);
        let kv = |k: &'static str, v: AnyElement| {
            div()
                .flex()
                .gap(z(12.))
                .text_size(z(12.5))
                .child(div().w(z(92.)).flex_none().text_color(faint).child(k))
                .child(div().flex_1().min_w(px(0.)).child(v))
        };
        let line = hair(cx);
        let sep = || div().h(px(1.)).bg(line);
        let status = self.status_cell(a, true, cx);
        let (pane_id, login_id, rm_id) = (a.id.clone(), a.id.clone(), a.id.clone());
        let colors = ACCOUNT_COLORS
            .iter()
            .map(|(name, value)| {
                let on = a.color.eq_ignore_ascii_case(value);
                let (id, value) = (a.id.clone(), value.to_string());
                let c = crate::shell::parse_hex(&value).unwrap_or(theme.primary);
                // `.cpick .c`: a 24px square, radius 6, ringed in `--tx` when picked, a dark tick.
                div()
                    .id(SharedString::from(format!("acc-color-{name}")))
                    .role(Role::RadioButton)
                    .aria_label(*name)
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .size(z(24.))
                    .rounded(z(6.))
                    .bg(c)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .border_2()
                    .border_color(if on {
                        theme.foreground
                    } else {
                        transparent_black()
                    })
                    .when(on, |d| d.child(ic("Check", 14., rgb(0x0a0a12).into())))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AccountsEvent::Color {
                            id: id.clone(),
                            color: value.clone(),
                        })
                    }))
            })
            .collect::<Vec<_>>();
        let folders = &self.config.account_folders;
        // `select.inpt`: "No folder" first, then the folders.
        let folder_pick = (!folders.is_empty()).then(|| {
            let mut ids: Vec<Option<String>> = vec![None];
            ids.extend(folders.iter().map(|f| Some(f.id.clone())));
            let mut names = vec!["No folder".to_string()];
            names.extend(folders.iter().map(|f| f.name.clone()));
            let current = ids.iter().position(|f| *f == a.folder_id);
            let id = a.id.clone();
            div()
                .flex()
                .flex_col()
                .gap(z(6.))
                .child(ui::label("Folder", cx))
                .child(crate::select::select(
                    "acc-det-folder",
                    "Folder",
                    names,
                    current,
                    self.folder_open,
                    |this: &mut Self, open, _| this.folder_open = open,
                    move |_, i, cx| {
                        cx.emit(AccountsEvent::Folder(FolderOp::Move(
                            id.clone(),
                            ids.get(i).cloned().flatten(),
                        )))
                    },
                    window,
                    cx,
                ))
        });
        let dir = a.config_dir.clone();
        let (copy_dir, reveal_dir) = (dir.clone(), dir.clone());
        let shared = (self.config.settings.shared_mode
            == wraithgrid_core::types::SharedMode::Overall)
            .then(|| shared_note(a.cli))
            .flatten();
        div()
            .id("acc-det")
            .role(Role::Complementary)
            .aria_label(format!("Account {}", a.name))
            .w(z(320.))
            .flex_none()
            .p(z(18.))
            .flex()
            .flex_col()
            .gap(z(12.))
            .border_l_1()
            .border_color(hair(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .child(initial(&a.name, 30., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(z(2.))
                            .child(
                                div()
                                    .text_size(z(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(a.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(z(12.))
                                    .child(Self::provider_cell(a.cli, &a.name, cx)),
                            ),
                    )
                    .child(
                        icon_button("acc-det-close", "Close", "Close details", 28., cx).on_click(
                            cx.listener(|this, _, window, cx| this.select(None, window, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(7.))
                    .when_some(info.email.clone(), |d, e| {
                        d.child(kv("Signed in as", div().child(e).into_any_element()))
                    })
                    .when_some(info.plan.clone(), |d, p| {
                        d.child(kv("Plan", div().child(p).into_any_element()))
                    })
                    .child(kv("Status", status))
                    .child(kv(
                        "Open panes",
                        div()
                            .child(panes_of(&self.config, &a.id).to_string())
                            .into_any_element(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(z(8.))
                    .child(
                        button(
                            "acc-det-pane",
                            "Open a pane",
                            Some("Terminal"),
                            Btn::Plain,
                            true,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(AccountsEvent::OpenPane {
                                id: pane_id.clone(),
                            })
                        })),
                    )
                    .child(
                        button(
                            "acc-det-login",
                            if a.signed_in {
                                "Sign in again"
                            } else {
                                "Sign in"
                            },
                            Some("Login"),
                            if a.signed_in { Btn::Plain } else { Btn::Solid },
                            true,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(AccountsEvent::Login {
                                id: login_id.clone(),
                            })
                        })),
                    ),
            )
            .child(sep())
            .when_some(self.name.as_ref().map(|(_, i, _)| i.clone()), |d, input| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(ui::label("Name", cx))
                        // Esc puts the name back (`:501`), and leaves the page open.
                        .child(
                            div()
                                .capture_key_down(cx.listener({
                                    let input = input.clone();
                                    let name = a.name.clone();
                                    move |this, e: &KeyDownEvent, window, cx| {
                                        if e.keystroke.key != "escape" {
                                            return;
                                        }
                                        cx.stop_propagation();
                                        this.name_error = None;
                                        let name = name.clone();
                                        input.update(cx, |i, cx| i.set_value(name, window, cx));
                                        cx.notify();
                                    }
                                }))
                                .child(field(&input, None, 34., cx)),
                        )
                        .when_some(self.name_error.clone(), |d, e| {
                            d.child(ui::err_line("acc-det-name-err", e, cx))
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(6.))
                    .child(ui::label("Color", cx))
                    .child(
                        div()
                            .min_h(z(34.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(z(8.))
                            .children(colors),
                    ),
            )
            .children(folder_pick)
            .child(sep())
            .child(ui::label("Config folder", cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_family(crate::terminal::mono(cx))
                            .text_size(z(12.))
                            .text_color(mu(cx))
                            .child(dir),
                    )
                    .child({
                        // `CopyButton`: a tick in `--ok` for a moment once copied.
                        let copied = self.copied.is_some();
                        let f2 = ui::fill2(cx);
                        div()
                            .id("acc-det-copy")
                            .a11y_button("Copy path")
                            .flex_none()
                            .size(z(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(z(8.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(f2))
                            .child(if copied {
                                ic("Check", 13., theme.success)
                            } else {
                                ic("Copy", 13., mu(cx))
                            })
                            .tooltip(|window, cx| {
                                crate::tooltip::tip("Copy path").build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_dir.clone()));
                                this.copied = Some(cx.spawn(async move |this, cx| {
                                    cx.background_executor()
                                        .timer(std::time::Duration::from_millis(COPIED_MS))
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        this.copied = None;
                                        cx.notify();
                                    });
                                }));
                                cx.notify();
                            }))
                    })
                    .child(
                        icon_button("acc-det-reveal", "Folder", "Show in file manager", 24., cx)
                            .tooltip(|window, cx| {
                                crate::tooltip::tip("Show in file manager").build(window, cx)
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.reveal(&reveal_dir, cx)),
                            ),
                    ),
            )
            .when(a.imported, |d| {
                d.child(ui::hint("An existing folder, used where it is.", cx).text_size(z(12.)))
            })
            .when_some(shared, |d, s| d.child(ui::hint(s, cx).text_size(z(12.))))
            .child(sep())
            .child(
                div().flex().child(
                    button(
                        "acc-det-rm",
                        "Remove account…",
                        Some("Trash"),
                        Btn::Plain,
                        true,
                        true,
                        cx,
                    )
                    .text_color(theme.danger)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.ask_remove(rm_id.clone(), cx)),
                    ),
                ),
            )
            .into_any_element()
    }

    /// "Remove account …?" over the page.
    fn remove_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.removing.as_ref()?;
        let a = self.config.account(&r.id)?;
        let theme = cx.theme().clone();
        let uses = panes_of(&self.config, &a.id);
        let panes = match uses {
            0 => "No panes use this account.".to_string(),
            1 => "1 pane uses this account and will close.".to_string(),
            n => format!("{n} panes use this account and will close."),
        };
        let id = a.id.clone();
        let delete_dir = r.delete_dir;
        let body = dialog_body()
            .gap(z(14.))
            .child(
                div()
                    .text_size(z(13.))
                    .text_color(mu(cx))
                    .child(format!("{panes} The account is removed from Wraithgrid.")),
            )
            .child(
                div()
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
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Also delete its config dir"),
                            )
                            .child(
                                div()
                                    .font_family(crate::terminal::mono(cx))
                                    .text_size(z(12.))
                                    .text_color(fa(cx))
                                    .child(a.config_dir.clone()),
                            )
                            .child(ui::hint(
                                "Deletes the login, settings and history. This cannot be undone.",
                                cx,
                            )
                            .text_size(z(12.))),
                    )
                    .child(
                        Switch::new("acc-rm-dir")
                            .color(crate::theme::accent(cx))
                            .checked(delete_dir)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                if let Some(r) = &mut this.removing {
                                    r.delete_dir = *v;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when_some(r.error.clone().or(self.error.clone()), |d, e| {
                d.child(ui::err_line("acc-rm-err", e, cx))
            });
        let foot = dialog_foot()
            .child(
                button("acc-rm-cancel", "Cancel", None, Btn::Ghost, false, true, cx).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.removing = None;
                        cx.notify();
                    }),
                ),
            )
            .child(
                button(
                    "acc-rm-ok",
                    if delete_dir {
                        "Remove and delete dir"
                    } else {
                        "Remove account"
                    },
                    None,
                    Btn::Danger,
                    false,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(AccountsEvent::Remove {
                        id: id.clone(),
                        delete_dir,
                    })
                })),
            );
        let _ = theme;
        Some(dialog_layer(
            "acc-rm",
            format!("Remove account “{}”?", a.name),
            440.,
            vec![
                dialog_head(None, format!("Remove account “{}”?", a.name)).into_any_element(),
                body.into_any_element(),
                foot.into_any_element(),
            ],
            cx.listener(|this, _, _, cx| {
                this.removing = None;
                cx.notify();
            }),
            window,
            cx,
        ))
    }

    fn row_menu_layer(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, at) = self.menu.clone()?;
        let a = self.config.account(&id)?.clone();
        let (items, acts): (Vec<MenuItem>, Vec<RowAct>) = self.row_menu(&a).into_iter().unzip();
        Some(menu_layer(
            "acc-menu",
            format!("Account {}", a.name),
            at,
            200.,
            items,
            move |this: &mut Self, i, window, cx| {
                if let Some(act) = acts.get(i).cloned() {
                    this.row_act(id.clone(), act, window, cx)
                }
            },
            |this: &mut Self, _| this.menu = None,
            window,
            cx,
        ))
    }
}

impl Render for AccountsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(config) = self.pending.take() {
            self.set_config(&config, window, cx);
        }
        // Debug builds: `WRAITHGRID_ACCOUNTS_ADD=1` opens Add account once, for screenshots.
        if cfg!(debug_assertions)
            && !self.add_from_env
            && std::env::var("WRAITHGRID_ACCOUNTS_ADD").is_ok_and(|v| v == "1")
        {
            self.add_from_env = true;
            self.open_add(false, window, cx);
        }
        let empty = self.config.accounts.is_empty() && self.config.account_folders.is_empty();
        let add_button = |id: &'static str, cx: &mut Context<Self>| {
            button(id, "Add account", Some("Plus"), Btn::Solid, false, true, cx)
                .on_click(cx.listener(|this, _, window, cx| this.open_add(false, window, cx)))
        };
        let head = ui::head(
            "Accounts",
            "Logins Wraithgrid can run chats under. Add as many as you like, from any provider.",
            vec![add_button("acc-add", cx).into_any_element()],
            cx,
        );
        let mut main = div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap(z(18.))
            .child(head);
        if empty {
            main = main.child(
                // `.emptyc`: centred, 56 24, 12 apart; a 17px title, the line 13px `--mu`.
                div()
                    .py(z(56.))
                    .px(z(24.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(z(12.))
                    .text_center()
                    .child(
                        div()
                            .text_size(z(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("No accounts yet"),
                    )
                    .child(
                        div()
                            .max_w(z(420.))
                            .text_size(z(13.))
                            .line_height(relative(1.5))
                            .text_color(mu(cx))
                            .child(
                                "Add your Claude Code, Codex, Gemini or other CLI login to start a chat. If you already use one in the terminal, you can reuse that login.",
                            ),
                    )
                    .child(add_button("acc-add-empty", cx)),
            );
        } else {
            let bar = self.bar(window, cx);
            let table = self.table(cx);
            let foot = if self.config.account_folders.is_empty() {
                "Use New folder to group accounts, e.g. Personal and Work."
            } else {
                "Drag a row onto a folder heading to move it."
            };
            main = main
                .child(bar)
                .child(table)
                .when_some(
                    self.error
                        .clone()
                        .filter(|_| self.add.is_none() && self.removing.is_none()),
                    |d, e| d.child(ui::err_line("acc-err", e, cx)),
                )
                .child(ui::hint(foot, cx).mt(z(-6.)));
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|id| self.config.account(id))
            .cloned();
        let details = current.map(|a| self.details(&a, window, cx));
        let with_det = details.is_some();
        let menu = self.row_menu_layer(window, cx);
        let folder_menu = self.folder_menu_layer(window, cx);
        let remove = self.remove_dialog(window, cx);
        let add = self.add_dialog(window, cx);
        ui::page(
            "accounts",
            if with_det { 1120. } else { 760. },
            // The details stay in view while the table scrolls (`.acc-det { position:
            // sticky; top: 0 }`).
            div()
                .flex()
                .gap(z(28.))
                .child(main.self_start())
                .children(details.map(|d| {
                    crate::sticky::sticky(z(0.), d)
                        .flex_none()
                        .flex()
                        .flex_col()
                })),
        )
        .track_focus(&self.focus)
        .text_color(cx.theme().foreground)
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
            if e.keystroke.key != "escape" {
                return;
            }
            cx.stop_propagation();
            if this.menu.take().is_some() || this.folders.close_menu() {
                return cx.notify();
            }
            if std::mem::take(&mut this.folder_open) {
                return cx.notify();
            }
            if this.removing.take().is_some() {
                return cx.notify();
            }
            if this.add.as_mut().is_some_and(|d| d.close_folder_pick()) {
                return cx.notify();
            }
            if this.add.is_some() {
                this.close_add(cx);
                return cx.notify();
            }
            cx.emit(AccountsEvent::Close);
        }))
        .children(menu)
        .children(folder_menu)
        .children(remove)
        .children(add)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use wraithgrid_core::config::default_config;

    fn account(id: &str, name: &str, cli: AgentCli) -> Account {
        Account {
            id: id.into(),
            name: name.into(),
            cli,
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
    fn search_matches_name_provider_and_email() {
        let list = vec![
            account("a", "work", AgentCli::Claude),
            account("b", "home", AgentCli::Codex),
        ];
        let mut info = HashMap::new();
        info.insert(
            "b".to_string(),
            LoginInfo {
                email: Some("Me@Example.com".into()),
                plan: None,
            },
        );
        let ids = |q: &str, p: Option<AgentCli>| -> Vec<String> {
            shown(&list, q, p, &info)
                .iter()
                .map(|a| a.id.clone())
                .collect()
        };
        assert_eq!(ids("", None), vec!["a", "b"]);
        assert_eq!(ids("WORK", None), vec!["a"]);
        assert_eq!(ids("codex", None), vec!["b"]);
        assert_eq!(ids("example", None), vec!["b"]);
        assert_eq!(ids("", Some(AgentCli::Claude)), vec!["a"]);
        assert!(ids("nothing", None).is_empty());
    }

    #[test]
    fn names_stop_at_64_utf16_units() {
        assert!(within_name_max(""));
        assert!(within_name_max(&"a".repeat(64)));
        assert!(!within_name_max(&"a".repeat(65)));
        // An emoji is two units, as the 2.16 field counts it.
        assert!(within_name_max(&"😀".repeat(32)));
        assert!(!within_name_max(&format!("{}a", "😀".repeat(32))));
    }

    #[test]
    fn login_line_joins_what_is_known() {
        assert_eq!(login_line(None), None);
        let both = LoginInfo {
            email: Some("me@example.com".into()),
            plan: Some("Claude Max".into()),
        };
        assert_eq!(
            login_line(Some(&both)).as_deref(),
            Some("me@example.com · Claude Max")
        );
        assert_eq!(login_line(Some(&LoginInfo::default())), None);
    }

    #[test]
    fn apply_changes_color_and_import_cli() {
        let mut c = default_config();
        c.accounts.push(account("a", "work", AgentCli::Claude));
        let home = std::path::Path::new("/nonexistent-home");
        let set = |c: &mut Config, color: &str| {
            apply(
                c,
                &AccountsEvent::Color {
                    id: "a".into(),
                    color: color.into(),
                },
                home,
            )
        };
        assert_eq!(set(&mut c, "#2dd4bf"), Ok(true));
        assert_eq!(c.accounts[0].color, "#2dd4bf");
        // Not one of the account colors: left as it is.
        assert_eq!(set(&mut c, "#000000"), Ok(false));
        let imported = apply(
            &mut c,
            &AccountsEvent::Import {
                dir: "~/.codex".into(),
                cli: AgentCli::Codex,
            },
            home,
        );
        assert_eq!(imported, Ok(true));
        assert_eq!(c.accounts[1].cli, AgentCli::Codex);
        assert!(c.accounts[1].imported);
        // A rename to the same name changes nothing.
        let same = apply(
            &mut c,
            &AccountsEvent::Rename {
                id: "a".into(),
                name: "work".into(),
            },
            home,
        );
        assert_eq!(same, Ok(false));
    }
}

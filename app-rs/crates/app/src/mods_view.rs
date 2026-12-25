//! Mods (`ModsView.tsx`): the claude accounts' mods (claude plugins) as one list, switched,
//! updated, uninstalled and handed to every account at once; finding one in the marketplaces
//! or on claudemod.com; the marketplaces themselves; and mod folders every claude pane loads.
//! The work is the `wraithgrid-mods` crate's `ModManager`, run off the UI thread through each
//! account's own `claude plugin` commands.

use std::collections::HashMap;
use std::sync::Arc;
use wraithgrid_i18n::{t, tn};

use crate::a11y::A11y as _;
use crate::switch::Switch;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::settings::screen::{self as ui, field, hair, z, Btn};
use crate::settings::SettingsPatch;
use wraithgrid_core::config::Config;
use wraithgrid_core::paths::{contract_home, home_dir};
use wraithgrid_mods::catalog::{
    clone_mod, download_dir, format_installs, installed_everywhere, merge_mods, pull_mod,
    search_mods, MergedMod,
};
use wraithgrid_mods::mods::{downloaded_mod_name, marketplace_of, mod_name_of, ClaudeCli};
use wraithgrid_mods::{
    AccountMods, CatalogMod, CommunityCatalog, FailedAccount, MarketplaceList, ModChange, ModDeps,
    ModManager,
};

/// How many catalog rows show before "Show more".
const CATALOG_PAGE: usize = 20;
/// `MOD_DIRS_MAX`.
const MOD_DIRS_MAX: usize = 16;
/// `MOD_PANE_MIN_COLS`: claude seats a mod's own side pane from this many columns.
const MOD_PANE_MIN_COLS: usize = 110;

/// "Room for mod panes" (`DisplayRows`): how the running claude panes' widths (in columns)
/// compare with what a mod's side pane needs, and what to do about it.
fn room_line(cols: &[usize], zoom_hint: &str) -> String {
    let narrow = cols.iter().filter(|c| **c < MOD_PANE_MIN_COLS).count();
    let state = if cols.is_empty() {
        t!("No claude pane is running.").to_string()
    } else if narrow == 0 {
        t!("Every running claude pane is wide enough.").to_string()
    } else {
        t!("{narrow} of {cols} running claude panes are narrower than {MOD_PANE_MIN_COLS} columns.", narrow = narrow, cols = cols.len(), MOD_PANE_MIN_COLS = MOD_PANE_MIN_COLS)
    };
    t!(
        "{state} Zoom a pane ({zoom_hint}) or make the terminal text smaller to give a mod room.",
        state = state,
        zoom_hint = zoom_hint
    )
}

pub enum ModsViewEvent {
    Close,
}

/// What the page asks the window for, beyond closing (a separate event, so the window's
/// `ModsViewEvent` handler stays as it is).
pub enum ModsRequest {
    /// Mod folders changed (`settings.modDirs`): apply and save.
    Config(SettingsPatch),
    /// "Restart claude panes": the window restarts them and answers with `set_restarted`.
    RestartClaudePanes,
    /// No claude account yet: open Accounts with its add form.
    AddAccount,
    /// Settings → Plugins.
    Plugins,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Marketplaces,
    Claudemod,
}

pub struct ModsView {
    focus: FocusHandle,
    config: Config,
    manager: Arc<ModManager>,
    installed: Option<Vec<AccountMods>>,
    loading: bool,
    source: Source,
    market: Option<Result<Vec<CatalogMod>, String>>,
    community: Option<Result<Vec<CatalogMod>, String>>,
    /// Made at the first draw (an input needs the window).
    query: Option<Entity<InputState>>,
    limit: usize,
    marketplaces: Option<Result<MarketplaceList, String>>,
    market_source: Option<Entity<InputState>>,
    confirm_market: Option<String>,
    confirm_uninstall: Option<String>,
    /// The row (mod key, marketplace or catalog id) working now; one at a time.
    busy: Option<String>,
    /// What the last action on a row came to.
    errors: HashMap<String, String>,
    /// Something changed that running panes only load at start.
    changed: bool,
    restarted: Option<usize>,
    /// Per downloaded mod: None while its update runs, else what it said.
    pulled: HashMap<String, Option<String>>,
    /// The running claude terminals' widths in columns, and the zoom shortcut, from the window.
    pane_cols: Vec<usize>,
    zoom_hint: String,
    /// What the search and marketplace fields were last set to (disabled or not).
    fields_off: Option<(bool, bool)>,
    _subscriptions: Vec<Subscription>,
}

/// Runs `f` with the mods crate's view of the app: accounts, claude, each account's env.
fn with_deps<R>(config: &Config, f: impl FnOnce(&ModDeps<'_>) -> R) -> R {
    let env = crate::runtime::spawn_env();
    let claude = crate::mods_glue::claude_binary(config, &env).map(ClaudeCli::new);
    let accounts = crate::mods_glue::accounts(config);
    let env_for = |a: &wraithgrid_mods::Account| crate::mods_glue::env_for(config, &env, a);
    let log = |m: &str| eprintln!("[wraithgrid] mods: {m}");
    let deps = ModDeps {
        accounts: &accounts,
        claude: claude.as_ref().map(|c| c as _),
        env_for: &env_for,
        log: &log,
    };
    f(&deps)
}

/// What an action for every account came to, as one line; None when all took it.
fn failed_line(res: Result<Vec<FailedAccount>, String>) -> Option<String> {
    match res {
        Err(e) => Some(e),
        Ok(failed) => failed.first().map(|f| {
            let more = failed.len() - 1;
            if more > 0 {
                t!(
                    "{account}: {error} (and {more} more)",
                    account = f.account,
                    error = f.error,
                    more = more
                )
            } else {
                format!("{}: {}", f.account, f.error)
            }
        }),
    }
}

fn row_key(m: &MergedMod) -> String {
    format!(
        "{}|{}|{}",
        m.info.id,
        m.info.scope,
        m.info.project_path.as_deref().unwrap_or("")
    )
}

impl ModsView {
    pub fn new(config: Config, cx: &mut Context<Self>) -> Self {
        let manager = Arc::new(ModManager::new(
            home_dir(),
            CommunityCatalog::new(wraithgrid_mods::mod_community::ureq_fetch),
        ));
        let mut view = ModsView {
            focus: cx.focus_handle(),
            config,
            manager,
            installed: None,
            loading: false,
            source: Source::Marketplaces,
            market: None,
            community: None,
            query: None,
            limit: CATALOG_PAGE,
            marketplaces: None,
            market_source: None,
            confirm_market: None,
            confirm_uninstall: None,
            busy: None,
            errors: HashMap::new(),
            changed: false,
            restarted: None,
            pulled: HashMap::new(),
            pane_cols: vec![],
            zoom_hint: String::new(),
            fields_off: None,
            _subscriptions: vec![],
        };
        view.refresh(cx);
        view.load_catalog(cx);
        view
    }

    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.is_some() {
            return;
        }
        let query = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("Search mods by name or what they do"))
        });
        let market_source =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("owner/repo or https://…")));
        self._subscriptions = vec![
            cx.subscribe(&query, |this, _, e: &InputEvent, cx| {
                if let InputEvent::Change = e {
                    this.limit = CATALOG_PAGE;
                    cx.notify();
                }
            }),
            cx.subscribe(&market_source, |this, _, e: &InputEvent, cx| match e {
                InputEvent::PressEnter { .. } => this.add_marketplace(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        self.query = Some(query);
        self.market_source = Some(market_source);
    }

    fn text(input: &Option<Entity<InputState>>, cx: &App) -> String {
        input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    /// The config after the window applied a change.
    pub fn set_config(&mut self, config: Config, cx: &mut Context<Self>) {
        self.config = config;
        cx.notify();
    }

    /// The running claude panes' widths (columns) and the zoom shortcut, for "Room for mod
    /// panes".
    pub fn set_panes(&mut self, cols: Vec<usize>, zoom_hint: String, cx: &mut Context<Self>) {
        if self.pane_cols != cols || self.zoom_hint != zoom_hint {
            self.pane_cols = cols;
            self.zoom_hint = zoom_hint;
            cx.notify();
        }
    }

    /// The search field waits for the catalog; the marketplace field for the row at work
    /// (`disabled={!catalog}`, `disabled={busy}`).
    fn sync_fields(&mut self, cx: &mut Context<Self>) {
        let catalog = match self.source {
            Source::Marketplaces => &self.market,
            Source::Claudemod => &self.community,
        };
        let want = (
            !matches!(catalog, Some(Ok(_))),
            self.busy.as_deref() == Some("market-add"),
        );
        if self.fields_off == Some(want) {
            return;
        }
        self.fields_off = Some(want);
        if let Some(q) = &self.query {
            q.update(cx, |i, cx| i.set_disabled(want.0, cx));
        }
        if let Some(m) = &self.market_source {
            m.update(cx, |i, cx| i.set_disabled(want.1, cx));
        }
    }

    /// A click anywhere but on the asking button takes back "Click to remove" (`onBlur`).
    fn drop_confirms(&mut self, cx: &mut Context<Self>) {
        if self.confirm_market.take().is_some() | self.confirm_uninstall.take().is_some() {
            cx.notify();
        }
    }

    /// How many panes "Restart claude panes" restarted.
    pub fn set_restarted(&mut self, n: usize, cx: &mut Context<Self>) {
        self.restarted = Some(n);
        cx.notify();
    }

    fn claude_accounts(&self) -> Vec<(String, String)> {
        self.config
            .accounts
            .iter()
            .filter(|a| a.cli == wraithgrid_core::agent_cli::AgentCli::Claude)
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect()
    }

    fn name_of(&self, id: &str) -> String {
        self.config
            .account(id)
            .map_or_else(|| id.to_string(), |a| a.name.clone())
    }

    /// The installed mods and the marketplaces, asked again.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let (config, manager) = (self.config.clone(), self.manager.clone());
        cx.spawn(async move |this, cx| {
            let (installed, markets) = cx
                .background_spawn(async move {
                    with_deps(&config, |d| (manager.list(d), manager.marketplaces(d)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.installed = Some(installed);
                this.marketplaces = Some(markets);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The marketplaces' catalog; claudemod.com only once it is asked for (another site).
    fn load_catalog(&mut self, cx: &mut Context<Self>) {
        let (config, manager, source) = (self.config.clone(), self.manager.clone(), self.source);
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_spawn(async move {
                    match source {
                        Source::Marketplaces => with_deps(&config, |d| manager.catalog(d)),
                        Source::Claudemod => manager.community(),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match source {
                    Source::Marketplaces => this.market = Some(list),
                    Source::Claudemod => this.community = Some(list),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One change for every account in the background, then the lists again; its outcome is
    /// shown on the row `key`.
    fn run(
        &mut self,
        key: String,
        job: impl FnOnce(&ModManager, &ModDeps<'_>) -> Option<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(key.clone());
        self.errors.remove(&key);
        let (config, manager) = (self.config.clone(), self.manager.clone());
        cx.spawn(async move |this, cx| {
            let error = cx
                .background_spawn(async move { with_deps(&config, |d| job(&manager, d)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match error {
                    Some(e) => {
                        this.errors.insert(key, e);
                    }
                    None => {
                        this.changed = true;
                        this.restarted = None;
                    }
                }
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// One switch for every account that has the mod; an account's refusal is shown by name.
    fn toggle(&mut self, row: MergedMod, cx: &mut Context<Self>) {
        let enabled = !row.info.enabled;
        let names: Vec<(String, String)> = row
            .accounts
            .iter()
            .map(|id| (id.clone(), self.name_of(id)))
            .collect();
        let many = self.claude_accounts().len() > 1;
        self.run(
            row_key(&row),
            move |m, d| {
                let mut failed = None;
                for (id, name) in &names {
                    if row.on.contains(id) == enabled {
                        continue;
                    }
                    let i = &row.info;
                    if let Err(e) =
                        m.set_enabled(d, id, &i.id, &i.scope, i.project_path.as_deref(), enabled)
                    {
                        failed.get_or_insert(if many { format!("{name}: {e}") } else { e });
                    }
                }
                failed
            },
            cx,
        );
    }

    fn install(&mut self, m: CatalogMod, cx: &mut Context<Self>) {
        // A bare plugin is downloaded and loaded as a mod folder, in every claude pane.
        if m.clone.is_some() {
            let key = m.id.clone();
            if self.busy.is_some() {
                return;
            }
            self.busy = Some(key.clone());
            self.errors.remove(&key);
            cx.spawn(async move |this, cx| {
                let got = cx
                    .background_spawn(async move {
                        let env = crate::runtime::spawn_env().into_iter().collect();
                        clone_mod(&home_dir(), &m, &env)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.busy = None;
                    match got {
                        Ok(dir) => this.add_dir(dir, cx),
                        Err(e) => {
                            this.errors.insert(key, e);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return cx.notify();
        }
        let id = m.id.clone();
        self.run(id.clone(), move |mm, d| failed_line(mm.install(d, &id)), cx);
    }

    fn add_marketplace(&mut self, cx: &mut Context<Self>) {
        let source = Self::text(&self.market_source, cx);
        if source.is_empty() {
            return;
        }
        self.run(
            "market-add".into(),
            move |m, d| failed_line(m.add_marketplace(d, &source)),
            cx,
        );
    }

    fn set_dirs(&mut self, dirs: Vec<String>, cx: &mut Context<Self>) {
        self.config.settings.mod_dirs = dirs.clone();
        self.changed = true;
        self.restarted = None;
        cx.emit(ModsRequest::Config(Arc::new(move |c| {
            c.settings.mod_dirs = dirs.clone()
        })));
        cx.notify();
    }

    fn add_dir(&mut self, dir: String, cx: &mut Context<Self>) {
        let mut dirs = self.config.settings.mod_dirs.clone();
        if !dirs.contains(&dir) && dirs.len() < MOD_DIRS_MAX {
            dirs.push(dir);
            self.set_dirs(dirs, cx);
        }
    }

    fn pick_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            let home = home_dir().to_string_lossy().into_owned();
            let dir = contract_home(&dir.to_string_lossy(), &home);
            let _ = this.update(cx, |this, cx| this.add_dir(dir, cx));
        })
        .detach();
    }

    fn pull(&mut self, name: String, cx: &mut Context<Self>) {
        self.pulled.insert(name.clone(), None);
        cx.spawn(async move |this, cx| {
            let n = name.clone();
            let r = cx
                .background_spawn(async move {
                    let env = crate::runtime::spawn_env().into_iter().collect();
                    pull_mod(&home_dir(), &n, &env)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let said = match r {
                    Ok(true) => {
                        this.changed = true;
                        t!("Updated").to_string()
                    }
                    Ok(false) => t!("Up to date").to_string(),
                    Err(e) => e,
                };
                this.pulled.insert(name, Some(said));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl EventEmitter<ModsViewEvent> for ModsView {}
impl EventEmitter<ModsRequest> for ModsView {}

impl Focusable for ModsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A row's button (`.srow .btn`): a soft fill, 30px, regular weight.
fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    ui::button(id, label, None, Btn::Plain, false, enabled, cx)
        .h(z(30.))
        .font_weight(FontWeight::NORMAL)
}

/// A row (`.srow`): a hairline, its name and line, then what it holds.
fn section(title: impl Into<SharedString>, explain: String, cx: &App) -> Div {
    ui::srow(title, (!explain.is_empty()).then(|| explain.into()), cx)
}

/// A group's heading (`.sgrp`).
fn group(title: &'static str, _cx: &App) -> Div {
    ui::group(title)
}

/// A quiet line (`.hint`) and an error line (`.hint.err`).
fn hint_line(t: impl Into<SharedString>, cx: &App) -> Div {
    ui::hint(t, cx)
}
fn err_text(t: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(z(13.))
        .line_height(relative(1.5))
        .text_color(cx.theme().danger)
        .child(t.into())
}

/// `.mod-row`: 9px over and under, its parts 12 apart, a hairline above every row but a
/// list's first (`.mod-row:first-child`, which has no top padding either).
fn mod_row(first: bool, cx: &App) -> Div {
    div()
        .pb(z(9.))
        .when(!first, |d| d.pt(z(9.)).border_t_1().border_color(hair(cx)))
        .flex()
        .items_center()
        .gap(z(12.))
}

/// `ModName`: a mod's name, which opens its repository when it has one (`.mod-link.name`:
/// the name's own colour and a quiet ↗, underlined when pointed at, the address as its
/// tooltip).
fn mod_name(id: String, name: &str, url: Option<String>, cx: &App) -> AnyElement {
    let Some(url) = url else {
        return div()
            .min_w(px(0.))
            .child(name.to_string())
            .into_any_element();
    };
    let tip = url.clone();
    div()
        .id(SharedString::from(id))
        .role(Role::Link)
        .aria_label(t!("Open the repository of {name}", name = name))
        .min_w(px(0.))
        .flex()
        .cursor_pointer()
        .hover(|s| s.underline())
        .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
        .child(name.to_string())
        .child(
            div()
                .font_weight(FontWeight::NORMAL)
                .text_color(ui::mu(cx))
                .child("\u{a0}↗"),
        )
        .on_click(move |_, _, cx| cx.open_url(&url))
        .into_any_element()
}

/// `.cli-tag`: a mod's version, 11px `--fa` in the UI font.
fn version_tag(version: String, cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(z(12.))
        .font_weight(FontWeight::NORMAL)
        .text_color(ui::fa(cx))
        .child(version)
}

/// `.badge`: 12.5px `--mu`, no box.
fn badge(text: &'static str, cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(z(13.))
        .text_color(ui::mu(cx))
        .child(text)
}

impl ModsView {
    fn installed_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let accounts = self.claude_accounts();
        let hint = |t: String| hint_line(t, cx);
        let mut body: Vec<AnyElement> = Vec::new();
        let results = self.installed.clone();
        for r in results.iter().flatten() {
            if let Err(e) = &r.mods {
                body.push(
                    err_text(format!("{}: {e}", self.name_of(&r.account_id)), cx)
                        .into_any_element(),
                );
            }
        }
        match &results {
            None => body.push(hint(t!("Asking claude…").into()).into_any_element()),
            Some(results) => {
                let rows = merge_mods(results);
                let any_ok = results.iter().any(|r| r.mods.is_ok());
                if rows.is_empty() && (any_ok || results.is_empty()) {
                    body.push(
                        hint(t!("No mods installed. Find one under Browse below.").into())
                            .into_any_element(),
                    );
                }
                for (i, row) in rows.into_iter().enumerate() {
                    body.push(self.mod_row(row, accounts.len(), i == 0, cx));
                }
            }
        }
        let _ = &theme;
        section(
            if accounts.len() > 1 {
                t!("All {accounts} claude accounts", accounts = accounts.len())
            } else {
                accounts.first().map_or(t!("This account").to_string(), |(_, n)| n.clone())
            },
            if accounts.len() > 1 {
                t!("One list for every account: a switch turns a mod on or off in each account that has it.").to_string()
            } else {
                t!("The mods this account has, as its own claude lists them.").to_string()
            },
            cx,
        )
        .children(body)
        .into_any_element()
    }

    fn mod_row(
        &self,
        row: MergedMod,
        total: usize,
        first: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = row_key(&row);
        let busy = self.busy.as_deref() == Some(key.as_str());
        let idle = self.busy.is_none();
        let name = mod_name_of(&row.info.id).to_string();
        let home = home_dir().to_string_lossy().into_owned();
        let where_ = if total < 2 {
            None
        } else if row.missing.is_empty() {
            Some(t!("all {accounts} accounts", accounts = row.accounts.len()))
        } else {
            Some(t!(
                "only {names}",
                names = row
                    .accounts
                    .iter()
                    .map(|a| self.name_of(a))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        };
        let partly = (!row.on.is_empty() && row.on.len() < row.accounts.len()).then(|| {
            t!(
                "on for {value}",
                value = row
                    .on
                    .iter()
                    .map(|a| self.name_of(a))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
        let detail = [
            Some(marketplace_of(&row.info.id).to_string()),
            Some(row.info.scope.clone()),
            row.info
                .project_path
                .as_ref()
                .map(|p| contract_home(p, &home)),
            where_,
            partly,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        // Only a mod installed for the whole account can be handed to the other accounts.
        let spread = row.info.scope == "user" && !row.missing.is_empty();
        let confirming = self.confirm_uninstall.as_deref() == Some(key.as_str());
        let accounts_with = row.accounts.len();
        let url = row.info.url.clone();
        let (k_spread, k_update, k_remove, k_toggle) =
            (key.clone(), key.clone(), key.clone(), key.clone());
        let (id_spread, id_update, id_remove) = (
            row.info.id.clone(),
            row.info.id.clone(),
            row.info.id.clone(),
        );
        let toggle_row = row.clone();
        mod_row(first, cx)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(z(2.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(z(8.))
                            .text_size(z(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(mod_name(format!("mod-name-{key}"), &name, url, cx))
                            .child(version_tag(row.info.version.clone(), cx)),
                    )
                    .child(
                        div()
                            .text_size(z(12.))
                            .text_color(theme.muted_foreground)
                            .child(detail),
                    )
                    .children(row.info.notes.iter().map(|n| {
                        div()
                            .text_size(z(12.))
                            .text_color(theme.muted_foreground)
                            .child(n.clone())
                    }))
                    .when_some(self.errors.get(&key).cloned(), |d, e| {
                        d.child(div().text_size(z(12.)).text_color(theme.danger).child(e))
                    }),
            )
            .when(spread, |d| {
                d.child(
                    button(
                        format!("spread-{key}"),
                        if busy {
                            t!("Adding…")
                        } else {
                            t!("Add to all accounts")
                        },
                        idle,
                        cx,
                    )
                    .when(idle, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            let id = id_spread.clone();
                            this.run(
                                k_spread.clone(),
                                move |m, d| failed_line(m.install(d, &id)),
                                cx,
                            )
                        }))
                    }),
                )
            })
            .child(
                // `.btn.gh.sm`.
                ui::button(
                    format!("update-{key}"),
                    t!("Update"),
                    None,
                    Btn::Ghost,
                    true,
                    idle,
                    cx,
                )
                .tooltip(|window, cx| {
                    crate::tooltip::tip(t!("Update to the newest version")).build(window, cx)
                })
                .when(idle, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        let id = id_update.clone();
                        this.run(
                            k_update.clone(),
                            move |m, d| failed_line(m.change(d, &id, ModChange::Update)),
                            cx,
                        )
                    }))
                }),
            )
            .child(
                // `.btn.sm.gh`, `.btn.sm.dng` while it asks.
                ui::button(
                    format!("uninstall-{key}"),
                    if confirming {
                        if accounts_with > 1 {
                            t!(
                                "Remove from {accounts_with} accounts",
                                accounts_with = accounts_with
                            )
                        } else {
                            t!("Click to remove").to_string()
                        }
                    } else {
                        t!("Uninstall").to_string()
                    },
                    None,
                    if confirming { Btn::Danger } else { Btn::Ghost },
                    true,
                    idle,
                    cx,
                )
                // Its own press doesn't count as a click elsewhere.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(idle, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        if this.confirm_uninstall.as_deref() != Some(k_remove.as_str()) {
                            this.confirm_market = None;
                            this.confirm_uninstall = Some(k_remove.clone());
                            return cx.notify();
                        }
                        this.confirm_uninstall = None;
                        let id = id_remove.clone();
                        this.run(
                            k_remove.clone(),
                            move |m, d| failed_line(m.change(d, &id, ModChange::Uninstall)),
                            cx,
                        )
                    }))
                }),
            )
            .child(
                // `disabled={busy}`: dimmed and still while any row works.
                div().when(!idle, |d| d.opacity(0.45)).child(
                    Switch::new(SharedString::from(format!("enabled-{k_toggle}")))
                        .color(crate::theme::accent(cx))
                        .checked(row.info.enabled)
                        .accessibility_label(t!("{name} enabled", name = name))
                        .when(idle, |s| {
                            s.on_click(cx.listener(move |this, _: &bool, _, cx| {
                                this.toggle(toggle_row.clone(), cx)
                            }))
                        }),
                ),
            )
            .into_any_element()
    }

    fn browse_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let accounts = self.claude_accounts().len();
        let source = self.source;
        let res = match source {
            Source::Marketplaces => &self.market,
            Source::Claudemod => &self.community,
        };
        let query = Self::text(&self.query, cx);
        let chip =
            |id: &'static str, label: &'static str, on: bool, s: Source, cx: &mut Context<Self>| {
                ui::seg_button(id, label, on, cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.source = s;
                    this.limit = CATALOG_PAGE;
                    let missing = match s {
                        Source::Marketplaces => this.market.is_none(),
                        Source::Claudemod => this.community.is_none(),
                    };
                    if missing {
                        this.load_catalog(cx);
                    }
                    cx.notify();
                }))
            };
        let hint = |t: String| hint_line(t, cx);
        let mut body: Vec<AnyElement> = Vec::new();
        match res {
            None => body.push(
                hint(match source {
                    Source::Claudemod => t!("Asking claudemod.com…").into(),
                    Source::Marketplaces => t!("Asking claude for the catalog…").into(),
                })
                .into_any_element(),
            ),
            Some(Err(e)) => body.push(
                div()
                    .text_size(z(13.))
                    .text_color(theme.danger)
                    .child(e.clone())
                    .into_any_element(),
            ),
            Some(Ok(list)) => {
                let found = search_mods(list, &query);
                if found.is_empty() {
                    body.push(
                        hint(if query.is_empty() {
                            t!("No mod to install here.").into()
                        } else {
                            t!("No mod matches “{query}”.", query = query)
                        })
                        .into_any_element(),
                    );
                } else {
                    body.push(
                        hint(if !query.is_empty() {
                            tn!(found.len(), "{n} mod found", "{n} mods found")
                        } else if source == Source::Claudemod {
                            t!("{found} mods from claudemod.com, a community list: their marketplace is added on install", found = found.len())
                        } else {
                            t!("{found} mods, most installed first", found = found.len())
                        })
                        .into_any_element(),
                    );
                    let more = found.len() > self.limit;
                    for (i, m) in found.into_iter().take(self.limit).enumerate() {
                        body.push(self.catalog_row(m, i == 0, cx));
                    }
                    if more {
                        body.push(
                            ui::button(
                                "catalog-more",
                                t!("Show more"),
                                None,
                                Btn::Ghost,
                                false,
                                true,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.limit += CATALOG_PAGE;
                                cx.notify();
                            }))
                            .into_any_element(),
                        );
                    }
                }
            }
        }
        let a = chip(
            "source-markets",
            t!("Marketplaces"),
            source == Source::Marketplaces,
            Source::Marketplaces,
            cx,
        );
        let b = chip(
            "source-claudemod",
            "claudemod.com",
            source == Source::Claudemod,
            Source::Claudemod,
            cx,
        );
        section(
            t!("Find a mod"),
            t!("Everything the marketplaces offer, or the mods listed on claudemod.com. {new}A mod runs as you, with your files and logins: install the ones you trust.", new = if accounts > 1 {
                    format!("{} ", t!("Install puts a mod in all {accounts} accounts.", accounts = accounts))
                } else {
                    String::new()
                }),
            cx,
        )
        .child(div().flex().gap(z(4.)).child(a).child(b))
        .children(self.query.as_ref().map(|q| field(q, None, 38., cx)))
        .children(body)
        .into_any_element()
    }

    fn catalog_row(&self, m: CatalogMod, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let busy = self.busy.as_deref() == Some(m.id.as_str());
        let idle = self.busy.is_none();
        let state = if m.clone.is_some() {
            if self
                .config
                .settings
                .mod_dirs
                .contains(&download_dir(&m.name))
            {
                2
            } else {
                0
            }
        } else {
            let (have, of) = installed_everywhere(self.installed.as_deref().unwrap_or(&[]), &m.id);
            if have == 0 {
                0
            } else if have == of {
                2
            } else {
                1
            }
        };
        let detail = [
            Some(m.marketplace.clone()),
            m.installs
                .map(|n| t!("{n} installs", n = format_installs(n))),
            m.stars.map(|n| t!("{n} stars", n = format_installs(n))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let label = match (m.clone.is_some(), busy, state) {
            (true, true, _) => t!("Downloading…"),
            (true, false, _) => t!("Download"),
            (false, true, _) => t!("Installing…"),
            (false, false, 1) => t!("Add to all accounts"),
            _ => t!("Install"),
        };
        let url = m.url.clone();
        let pick = m.clone();
        mod_row(first, cx)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(z(2.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(z(8.))
                            .text_size(z(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(mod_name(format!("cat-name-{}", m.id), &m.name, url, cx))
                            .when_some(m.version.clone(), |d, v| d.child(version_tag(v, cx))),
                    )
                    // `.mod-desc`: 12.5px `--mu`, two lines at most.
                    .when(!m.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(z(13.))
                                .line_height(relative(1.45))
                                .text_color(ui::mu(cx))
                                .line_clamp(2)
                                .child(m.description.clone()),
                        )
                    })
                    .child(
                        div()
                            .text_size(z(12.))
                            .text_color(theme.muted_foreground)
                            .child(detail),
                    )
                    .when_some(self.errors.get(&m.id).cloned(), |d, e| {
                        d.child(div().text_size(z(12.)).text_color(theme.danger).child(e))
                    }),
            )
            .map(|d| {
                if state == 2 {
                    d.child(badge(
                        if m.clone.is_some() {
                            t!("In mod folders")
                        } else {
                            t!("Installed")
                        },
                        cx,
                    ))
                } else {
                    d.child(
                        button(format!("install-{}", m.id), label, idle, cx)
                            .aria_label(t!("Install {name}", name = m.name))
                            .when(idle, |d| {
                                d.on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.install(pick.clone(), cx)
                                    }),
                                )
                            }),
                    )
                }
            })
            .into_any_element()
    }

    fn marketplaces_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let idle = self.busy.is_none();
        let hint = |t: String| {
            div()
                .text_size(z(13.))
                .text_color(theme.muted_foreground)
                .child(t)
        };
        let mut body: Vec<AnyElement> = Vec::new();
        match &self.marketplaces {
            None => body.push(hint(t!("Asking claude…").into()).into_any_element()),
            Some(Err(e)) => body.push(
                div()
                    .text_size(z(13.))
                    .text_color(theme.danger)
                    .child(e.clone())
                    .into_any_element(),
            ),
            Some(Ok(list)) if list.marketplaces.is_empty() => {
                body.push(hint(t!("No marketplace yet.").into()).into_any_element())
            }
            Some(Ok(list)) => {
                for (i, m) in list.marketplaces.iter().enumerate() {
                    let confirming = self.confirm_market.as_deref() == Some(m.name.as_str());
                    let (name, url) = (m.name.clone(), m.url.clone());
                    body.push(
                        mod_row(i == 0, cx)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .text_size(z(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(mod_name(
                                        format!("market-{}", m.name),
                                        &m.name,
                                        url,
                                        cx,
                                    )),
                            )
                            .when(list.total > 1, |d| {
                                d.child(
                                    div()
                                        .text_size(z(12.))
                                        .text_color(theme.muted_foreground)
                                        .child(if m.accounts == list.total {
                                            t!("all {total} accounts", total = list.total)
                                        } else {
                                            t!(
                                                "{accounts} of {total} accounts",
                                                accounts = m.accounts,
                                                total = list.total
                                            )
                                        }),
                                )
                            })
                            .child(
                                // `.btn.sm.gh`, `.btn.sm.dng` while it asks.
                                ui::button(
                                    format!("market-remove-{}", m.name),
                                    if confirming {
                                        t!("Click to remove")
                                    } else {
                                        t!("Remove")
                                    },
                                    None,
                                    if confirming { Btn::Danger } else { Btn::Ghost },
                                    true,
                                    idle,
                                    cx,
                                )
                                .aria_label(if confirming {
                                    t!("Confirm remove {name}", name = m.name)
                                } else {
                                    t!("Remove marketplace {name}", name = m.name)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .when(idle, |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        if this.confirm_market.as_deref() != Some(name.as_str()) {
                                            this.confirm_uninstall = None;
                                            this.confirm_market = Some(name.clone());
                                            return cx.notify();
                                        }
                                        this.confirm_market = None;
                                        let n = name.clone();
                                        this.run(
                                            "market-add".into(),
                                            move |m, d| failed_line(m.remove_marketplace(d, &n)),
                                            cx,
                                        )
                                    }))
                                }),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        let can_add = idle && !Self::text(&self.market_source, cx).is_empty();
        section(
            t!("Marketplaces"),
            t!("Where Browse finds mods. Adding or removing one does it for every claude account.")
                .into(),
            cx,
        )
        .children(body)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .children(self.market_source.as_ref().map(|q| field(q, None, 38., cx))),
                )
                .child(
                    button(
                        "market-add",
                        if self.busy.as_deref() == Some("market-add") {
                            t!("Working…")
                        } else {
                            t!("Add marketplace")
                        },
                        can_add,
                        cx,
                    )
                    .h(z(38.))
                    .when(can_add, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.add_marketplace(cx)))
                    }),
                ),
        )
        .when_some(self.errors.get("market-add").cloned(), |d, e| {
            d.child(div().text_size(z(12.)).text_color(theme.danger).child(e))
        })
        .into_any_element()
    }

    fn folders_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dirs = self.config.settings.mod_dirs.clone();
        let full = dirs.len() >= MOD_DIRS_MAX;
        let rows = dirs.iter().enumerate().map(|(i, d)| {
            let name = downloaded_mod_name(d).map(str::to_string);
            let said = name.as_ref().and_then(|n| self.pulled.get(n).cloned());
            let (gone, pull_name, tip) = (d.clone(), name.clone(), d.clone());
            mod_row(i == 0, cx)
                .child(
                    // `.mod-dir`: the path in mono, cut short; whole in its tooltip.
                    div()
                        .id(SharedString::from(format!("dir-{d}")))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(z(13.))
                        .font_family(crate::terminal::mono(cx))
                        .tooltip(move |window, cx| {
                            crate::tooltip::tip(tip.clone()).build(window, cx)
                        })
                        .child(d.clone()),
                )
                .when_some(said.clone().flatten(), |r, s| {
                    r.child(
                        div()
                            .text_size(z(12.))
                            .text_color(theme.muted_foreground)
                            .child(s),
                    )
                })
                .when_some(pull_name, |r, n| {
                    let running = matches!(said, Some(None));
                    r.child(
                        button(
                            format!("pull-{n}"),
                            if running {
                                t!("Updating…")
                            } else {
                                t!("Update")
                            },
                            !running,
                            cx,
                        )
                        .aria_label(t!("Update {n}", n = n))
                        .tooltip(|window, cx| {
                            crate::tooltip::tip(t!("Get the newest version from its repository"))
                                .build(window, cx)
                        })
                        .when(!running, |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| this.pull(n.clone(), cx)))
                        }),
                    )
                })
                .child(
                    ui::icon_button(
                        format!("dir-remove-{d}"),
                        "Close",
                        t!("Remove {d}", d = d),
                        28.,
                        cx,
                    )
                    .tooltip(|window, cx| crate::tooltip::tip(t!("Remove")).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next: Vec<String> = this
                            .config
                            .settings
                            .mod_dirs
                            .iter()
                            .filter(|x| **x != gone)
                            .cloned()
                            .collect();
                        this.set_dirs(next, cx);
                    })),
                )
        });
        section(
            t!("Mod folders"),
            t!("For a mod you are building or keep in a folder of your own. Every claude pane, in every account, loads it without installing it.").into(),
            cx,
        )
        .children(rows)
        .child(
            div().flex().child(
                ui::button("dir-add", t!("Add folder…"), Some("Folder"), Btn::Plain, false, !full, cx)
                    .h(z(30.))
                    .font_weight(FontWeight::NORMAL)
                    .when(!full, |d| {
                    d.on_click(cx.listener(|this, _, window, cx| this.pick_dir(window, cx)))
                }),
            ),
        )
        .child(
            div()
                .text_size(z(12.))
                .text_color(theme.muted_foreground)
                .child(t!("Pick the mod's own folder, the one that holds .claude-plugin/plugin.json. Passed to claude as CLAUDE_CODE_PLUGIN_DIRS; claude reloads the mod when its files change.")),
        )
        .into_any_element()
    }
}

impl Render for ModsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        self.sync_fields(cx);
        let theme = cx.theme().clone();
        let gpu = self.config.settings.gpu_terminal;
        let has_claude = !self.claude_accounts().is_empty();
        let notify = self.config.settings.notify_panes;
        let loading = self.loading;
        let refresh = ui::button(
            "mods-refresh",
            if loading {
                t!("Refreshing…")
            } else {
                t!("Refresh")
            },
            Some("Restart"),
            Btn::Plain,
            false,
            !loading,
            cx,
        )
        .when(!loading, |d| {
            d.on_click(cx.listener(|this, _, _, cx| {
                this.refresh(cx);
                match this.source {
                    Source::Marketplaces => this.market = None,
                    Source::Claudemod => this.community = None,
                }
                this.load_catalog(cx);
            }))
        });
        let head = ui::head(
            t!("Claude mods"),
            t!("Mods change claude's own screen: side panes, a band above the prompt, status lines, toasts, commands. Install one once and every claude account has it."),
            vec![refresh.into_any_element()],
            cx,
        )
        .pb(z(6.));
        let plugins = div()
            .id("mods-plugins")
            .a11y_button(t!("Plugins for Wraithgrid’s own window are under Plugins"))
            .mb(z(18.))
            .text_size(z(13.))
            .text_color(ui::mu(cx))
            .cursor_pointer()
            .hover(|s| s.text_color(theme.foreground))
            .child(t!("Plugins for Wraithgrid’s own window are under Plugins"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ModsRequest::Plugins)));
        let column = div()
            .flex()
            .flex_col()
            .child(head)
            .child(div().flex().child(plugins))
            .when(self.changed, |d| {
                d.child(
                    div()
                        .id("mods-changed")
                        .role(Role::Status)
                        // `.note`: plain 12.5px `--mu`, no box; its 26px ghost button at the
                        // right.
                        .mt(z(12.))
                        .flex()
                        .items_start()
                        .gap(z(10.))
                        .text_size(z(13.))
                        .line_height(relative(1.5))
                        .text_color(ui::mu(cx))
                        .child(div().flex_1().child(t!("Running claude panes load mods when they start.{n}", n = self.restarted.map_or(String::new(), |n| format!(" {}", t!("Restarted {n}.", n = n))))))
                        .child(
                            ui::button("mods-restart", t!("Restart claude panes"), None, Btn::Ghost, true, true, cx)
                                .ml_auto()
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(ModsRequest::RestartClaudePanes)
                                })),
                        ),
                )
            })
            .child(group(t!("Installed"), cx))
            .map(|d| {
                if has_claude {
                    d.child(self.installed_section(cx))
                } else {
                    d.child(
                        section(t!("No claude account yet"), String::new(), cx).child(
                            div().flex().child(
                                button("mods-add-account", t!("Add account"), true, cx).on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(ModsRequest::AddAccount)),
                                ),
                            ),
                        ),
                    )
                }
            })
            .when(has_claude, |d| {
                d.child(group(t!("Browse"), cx))
                    .child(self.browse_section(cx))
                    .child(self.marketplaces_section(cx))
            })
            .child(group(t!("In development"), cx))
            .child(self.folders_section(cx))
            .child(group(t!("In the panes"), cx))
            .child(
                section(
                    t!("Room for mod panes"),
                    t!("A side pane a mod opens by itself is seated from {MOD_PANE_MIN_COLS} columns; below that claude holds it back.", MOD_PANE_MIN_COLS = MOD_PANE_MIN_COLS),
                    cx,
                )
                .child(
                    hint_line(room_line(&self.pane_cols, &self.zoom_hint), cx)
                        .id("mods-room")
                        .role(Role::Status),
                ),
            )
            .child(
                section(
                    t!("Animation"),
                    t!("Mods can redraw many times a second. Drawing panes with the GPU keeps that smooth, also with several panes animating at once.").into(),
                    cx,
                )
                .child(
                    Switch::new("mods-gpu")
                        .color(crate::theme::accent(cx))
                        .checked(gpu)
                        .label(t!("Draw panes with the GPU"))
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            let on = *on;
                            this.config.settings.gpu_terminal = on;
                            cx.emit(ModsRequest::Config(Arc::new(move |c| {
                                c.settings.gpu_terminal = on
                            })));
                            cx.notify();
                        })),
                )
                .child(hint_line(
                    t!("Applies at once. A pane that cannot get a GPU context keeps the standard renderer."),
                    cx,
                )),
            )
            .child(
                section(
                    t!("Copy and notifications"),
                    t!("What a mod asks the terminal for, Wraithgrid carries out.").into(),
                    cx,
                )
                .child(hint_line(
                    t!("Text a mod copies lands on your clipboard. A mod's notification becomes a desktop notification for a pane you aren't looking at{notify}; claude only sends those once preferredNotifChannel in its settings is ghostty, iterm2 or kitty. Pictures a mod draws show as their text description.", notify = if notify { String::new() } else { format!(" {}", t!("(pane notifications are off in Settings)")) }),
                    cx,
                )),
            );
        ui::page("mods", 760., column)
            .track_focus(&self.focus)
            .text_color(theme.foreground)
            // A press anywhere else takes back an asking Remove (`onBlur`).
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.drop_confirms(cx)),
            )
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.emit(ModsViewEvent::Close);
                }
                // Tab moves on from an asking Remove, as its blur did.
                if e.keystroke.key == "tab" {
                    this.drop_confirms(cx);
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::room_line;
    // `gpui_kit::*` brings gpui's `test` attribute; these are plain tests.
    use core::prelude::v1::test;

    #[test]
    fn room_counts_the_panes_too_narrow_for_a_mod_pane() {
        let tail =
            " Zoom a pane (Ctrl+Shift+Z) or make the terminal text smaller to give a mod room.";
        assert_eq!(
            room_line(&[], "Ctrl+Shift+Z"),
            format!("No claude pane is running.{tail}")
        );
        assert_eq!(
            room_line(&[110, 200], "Ctrl+Shift+Z"),
            format!("Every running claude pane is wide enough.{tail}")
        );
        assert_eq!(
            room_line(&[109, 80, 140], "Ctrl+Shift+Z"),
            format!("2 of 3 running claude panes are narrower than 110 columns.{tail}")
        );
    }
}

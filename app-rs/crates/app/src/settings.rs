//! Settings (`SettingsView.tsx`, #174): pages in groups with a search box over all of them,
//! each page sections of rows with the same wording, editing the same fields of config.json.
//! Every change goes to the window as a field-level patch (`SettingsPatch`) it applies to the
//! live config, so a change made elsewhere meanwhile (zoom, pins, the sidebar's width) is never
//! put back. The view keeps a copy to draw from; the window refreshes it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::switch::Switch;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

use crate::a11y::A11y as _;
use crate::cloud::Cloud;
use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::args::{format_args, parse_args};
use wraithgrid_core::config::{Config, Settings};
use wraithgrid_core::paths::{contract_home, home_dir, themes_root};
use wraithgrid_core::platform::{BinaryCheck, ShellOption};
use wraithgrid_core::types::*;
use wraithgrid_i18n::{t, tr};
use wraithgrid_mods::shared_config::SharedReportEntry;
use wraithgrid_themes::{AppTheme, ThemeProblem};

use crate::about_view::{AboutEvent, AboutView};
use crate::accounts_view::AccountsView;
use crate::machines_row::{MachinesEvent, MachinesRow};
use crate::mcp_view::McpView;
use crate::mods_view::ModsView;
use crate::theme_editor::ThemeEditor;
use crate::themes_gallery::ThemesGallery;

mod account;
mod agents;
mod draft;
pub(crate) mod icons;
mod keys;
mod language;
pub(crate) mod logic;
mod look;
pub(crate) mod pages;
mod rows;
pub(crate) mod screen;
mod web;

use icons::{icon, PageIcon};
use pages::{Item, Page, PageId, Row};

/// One change to the config, applied by the window to the live config (and by the view to its
/// copy). Only the fields it names are touched.
pub type SettingsPatch = Arc<dyn Fn(&mut Config) + Send + Sync>;

/// Somewhere a row leads outside Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsLink {
    /// Pages that are screens of their own, made by the window and drawn here (`show_*`).
    Accounts,
    Mods,
    Usage,
    /// The Wraithgrid account (Profile page, About).
    EditProfile,
    Feedback,
    SignOut,
}

pub enum SettingsEvent {
    /// Apply this to the config and save it.
    Changed(SettingsPatch),
    /// Machines added or removed one (H5).
    Machines(MachinesEvent),
    /// "Restart claude panes" after the shared instructions changed: the window restarts the
    /// agent panes that are running and tells the view how many (`set_restarted`).
    RestartClaudePanes,
    /// Open another screen or dialog.
    Open(SettingsLink),
    /// Web access: pair, remove, on/off (`shell/web.rs`).
    Web(crate::web_access::WebAction),
    Close,
}

/// Text fields, each bound to one setting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    DefaultCwd,
    ChatModel,
    ClaudePath,
    ShellPath,
    ShellArgs,
    CliPath(AgentCli),
    /// `prefs` text options.
    BranchPrefix,
    WorktreeFolder,
    DraftModel,
    DraftStyle,
    Snooze,
    CliArgs(AgentCli),
    QuietFrom,
    QuietTo,
}

/// A page that is a screen of its own (`page.View`), drawn in the panel beside the nav. The
/// window makes Accounts and Mods (their events change its state); MCP servers is made here.
pub(crate) enum Screen {
    Accounts(Entity<AccountsView>),
    Mods(Entity<ModsView>),
    Mcp(Entity<McpView>),
}

impl Screen {
    fn page(&self) -> PageId {
        match self {
            Screen::Accounts(_) => PageId::Accounts,
            Screen::Mods(_) => PageId::Mods,
            Screen::Mcp(_) => PageId::Mcp,
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            Screen::Accounts(v) => v.clone().into_any_element(),
            Screen::Mods(v) => v.clone().into_any_element(),
            Screen::Mcp(v) => v.clone().into_any_element(),
        }
    }
}

/// A context menu in the Theme row: its actions (⋯), or one card's.
#[derive(Clone, PartialEq)]
enum ThemeMenu {
    Actions,
    Card(String),
}

/// A dropdown's size: a settings row's (`.set-c .ui-select`: 132–240px × 30px, 13.5px), or
/// the full width of its column at a height and text size (`.km-row`, the page picker).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum PickSize {
    Row,
    Fill { h: f32, text: f32 },
}

/// What a dropdown does with the option chosen.
type OnPick = dyn Fn(&mut SettingsView, usize, &mut Window, &mut Context<SettingsView>);

/// Below this width (CSS px) a page picker stands in for the page list (`refresh.css` 974).
const NARROW: f32 = 760.;

/// The models each account's CLI reported once one of its chats started (2.16's
/// `accountInfo[id].models`), by account id, as (value, label): the Model row lists the default
/// account's. Kept by the chat views (`chat_view/accounts.rs`).
#[derive(Default)]
pub struct AccountModels(pub std::collections::HashMap<String, Vec<(String, String)>>);

impl Global for AccountModels {}

/// How long typing pauses before a text field is saved (the Electron app's 400 ms).
const SAVE_DEBOUNCE: Duration = Duration::from_millis(400);

/// CSS px that follow the app zoom.
fn z(v: f32) -> Rems {
    rems(v / 16.0)
}

/// The fill of controls (`--fill`, `--fill2`) and the hairline between rows (`--hair`).
fn fill(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.06)
}
fn fill2(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.1)
}
fn hair(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.08)
}
fn faint(cx: &App) -> Hsla {
    cx.theme().muted_foreground.opacity(0.78)
}

pub struct SettingsView {
    focus: FocusHandle,
    /// The page list, so arrows, Home and End move between pages.
    nav_focus: FocusHandle,
    page: PageId,
    search: Entity<InputState>,
    /// The config as last applied; drawn from, and refreshed by the window (`sync`).
    config: Config,
    /// The Wraithgrid account: the Profile page, and the cloud-only pages while signed in.
    cloud: Option<Arc<Cloud>>,
    inputs: Vec<(Field, Entity<InputState>)>,
    /// Text fields typed into and not saved yet: saved 400 ms after typing stops, on blur and
    /// on leaving the page.
    pending: Vec<(Field, SettingsPatch, Task<()>)>,
    /// A typed value the config can't take, shown under its field.
    errors: Vec<(Field, String)>,
    _subscriptions: Vec<Subscription>,
    machines: Entity<MachinesRow>,
    integrations: Entity<crate::integrations_row::IntegrationsRow>,
    bots: Entity<crate::bots_row::BotsRow>,
    /// Customize… and Browse community… under Theme; the editor's subscription puts the
    /// chosen theme back if Settings closes while it is open.
    theme_editor: Option<(Entity<ThemeEditor>, Subscription)>,
    themes_gallery: Option<Entity<ThemesGallery>>,
    /// Built-in and the user's themes, and the files that could not be loaded.
    themes: Vec<AppTheme>,
    theme_problems: Vec<ThemeProblem>,
    theme_error: Option<String>,
    theme_menu: Option<(ThemeMenu, Point<Pixels>)>,
    confirm_delete: bool,
    /// The claude binary as found (None: still checking).
    claude: Option<BinaryCheck>,
    _claude_task: Option<Task<()>>,
    /// Shells found on this machine (None: still looking), and Custom… picked.
    shells: Option<Vec<ShellOption>>,
    shell_custom: bool,
    /// Shared instructions: switching, its error and what changed per account.
    shared_busy: bool,
    shared_error: Option<String>,
    shared_report: Option<Vec<SharedReportEntry>>,
    restarted: Option<usize>,
    installed_fonts: Vec<SharedString>,
    /// Keyboard: the command whose next chord is being recorded (no key is an app shortcut
    /// meanwhile), a rule it broke, and the list's own search.
    recording: Option<ShortcutId>,
    shortcut_error: Option<(ShortcutId, String)>,
    key_search: Entity<InputState>,
    about: Option<Entity<AboutView>>,
    /// The open dropdown, by its id; its lit option, its list's scroll, and each dropdown's
    /// width as last drawn (its list is as wide).
    open_pick: Option<SharedString>,
    pick_active: usize,
    pick_scroll: ScrollHandle,
    pick_widths: Rc<RefCell<HashMap<SharedString, Pixels>>>,
    /// The view's width as last laid out (CSS px): the narrow layout, the side padding and
    /// the grids' columns.
    width: Rc<Cell<f32>>,
    /// Read aloud's voices (None: not listed yet).
    voices: Option<Vec<crate::speech::Voice>>,
    voices_task: Option<Task<()>>,
    volume: Entity<SliderState>,
    contrast: Entity<SliderState>,
    /// Data and storage: what Export/Import last said, Reset asking, details copied.
    export_note: Option<String>,
    import_note: Option<String>,
    reset_asking: bool,
    /// Web access: the browser whose Remove was clicked once, the pairing dialog open, and its
    /// link copied.
    web_confirm: Option<String>,
    web_pairing: bool,
    web_copied: bool,
    copied: bool,
    /// Profile: the password form and sign out.
    profile: account::ProfileState,
    /// The screen of the page shown, when it is one (Accounts, MCP servers, Mods).
    screen: Option<Screen>,
}

impl SettingsView {
    pub fn new(config: &Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let s = config.settings.clone();
        let text = |k: &str| wraithgrid_core::prefs::text(&s.prefs, k).to_string();
        let mut fields: Vec<(Field, String, &str)> = vec![
            (Field::DefaultCwd, s.default_cwd.clone(), "~"),
            (
                Field::ChatModel,
                s.chat_model.clone().unwrap_or_default(),
                "Another model, e.g. claude-opus-4-1",
            ),
            (
                Field::ClaudePath,
                config.claude_path.clone(),
                "Override path (leave empty to use auto-detect)",
            ),
            (
                Field::ShellPath,
                s.shell_path.clone(),
                if cfg!(windows) {
                    "C:\\msys64\\usr\\bin\\zsh.exe or nu"
                } else {
                    "/usr/bin/nu or elvish"
                },
            ),
            (
                Field::ShellArgs,
                format_args(&s.shell_args),
                "Arguments (optional), e.g. --login -i",
            ),
            (Field::BranchPrefix, text("branchPrefix"), "none"),
            (
                Field::WorktreeFolder,
                text("worktreeFolder"),
                "~/.wraithgrid/worktrees",
            ),
            (Field::DraftModel, text("draftModel"), "a small one"),
            (
                Field::DraftStyle,
                text("draftStyle"),
                "Conventional Commits, in English",
            ),
            (Field::Snooze, text("snoozePresets"), ""),
            (Field::QuietFrom, text("quietFrom"), "22:00"),
            (Field::QuietTo, text("quietTo"), "07:00"),
        ];
        for cli in AgentCli::ALL.iter().filter(|c| **c != AgentCli::Claude) {
            let current = s
                .cli_paths
                .iter()
                .find(|(c, _)| c == cli)
                .map(|(_, p)| p.clone())
                .unwrap_or_default();
            fields.push((Field::CliPath(*cli), current, "on PATH"));
        }
        for cli in AgentCli::ALL {
            if let Some(key) = wraithgrid_chat::extra_args::pref_key(cli.as_str()) {
                fields.push((Field::CliArgs(*cli), text(key), "none"));
            }
        }
        let mut inputs = Vec::new();
        let mut subs = Vec::new();
        for (field, value, placeholder) in fields {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            });
            subs.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.field_changed(field, cx),
                    InputEvent::Blur | InputEvent::PressEnter { .. } => this.flush_field(field, cx),
                    InputEvent::Focus => {}
                },
            ));
            inputs.push((field, input));
        }
        let machines = cx.new(|cx| MachinesRow::new(config.machines.clone(), window, cx));
        subs.push(cx.subscribe(&machines, |_, _, e: &MachinesEvent, cx| {
            cx.emit(SettingsEvent::Machines(match e {
                MachinesEvent::Add(m) => MachinesEvent::Add(m.clone()),
                MachinesEvent::Remove(id) => MachinesEvent::Remove(id.clone()),
            }))
        }));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        subs.push(cx.subscribe(&search, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        }));
        let key_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search commands and keys"));
        subs.push(cx.subscribe(&key_search, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        }));
        let number = |k: &str| wraithgrid_core::prefs::number(&s.prefs, k) as f32;
        let volume = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(5.)
                .default_value(number("notifyVolume"))
        });
        // Saved once let go (#193), as the range input's pointerup.
        subs.push(cx.subscribe(&volume, |this, _, e: &SliderEvent, cx| {
            if let SliderEvent::Release(v) = e {
                let v = v.start().round() as i64;
                this.set_pref("notifyVolume", Value::from(v), cx);
                let sound = this.pref("notifySound");
                crate::sounds::play(
                    sound.as_str().unwrap_or("warm"),
                    crate::sounds::SoundEvent::Done,
                    v,
                );
            } else {
                cx.notify();
            }
        }));
        let contrast = cx.new(|_| {
            SliderState::new()
                .min(50.)
                .max(200.)
                .step(10.)
                .default_value(number("contrast"))
        });
        subs.push(cx.subscribe(&contrast, |this, _, e: &SliderEvent, cx| {
            let (SliderEvent::Change(v) | SliderEvent::Release(v)) = e;
            let v = v.start().round() as i64;
            if wraithgrid_core::prefs::number(&this.config.settings.prefs, "contrast") != v {
                this.set_pref("contrast", Value::from(v), cx);
            }
        }));
        // The Model row lists what a chat's CLI reports meanwhile.
        subs.push(cx.observe_global::<AccountModels>(|_, cx| cx.notify()));
        let (themes, theme_problems) = wraithgrid_themes::all_themes(&themes_root(&home_dir()));
        let installed_fonts = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .map(SharedString::from)
            .collect();
        let profile = account::ProfileState::new(window, cx);
        let mut view = SettingsView {
            focus: cx.focus_handle(),
            nav_focus: cx.focus_handle(),
            page: PageId::General,
            search,
            machines,
            integrations: cx.new(|cx| crate::integrations_row::IntegrationsRow::new(window, cx)),
            bots: cx.new(|cx| crate::bots_row::BotsRow::new(window, cx)),
            config: config.clone(),
            cloud: None,
            inputs,
            pending: Vec::new(),
            errors: Vec::new(),
            _subscriptions: subs,
            theme_editor: None,
            themes_gallery: None,
            themes,
            theme_problems,
            theme_error: None,
            theme_menu: None,
            confirm_delete: false,
            claude: None,
            _claude_task: None,
            shells: None,
            shell_custom: false,
            shared_busy: false,
            shared_error: None,
            shared_report: None,
            restarted: None,
            installed_fonts,
            recording: None,
            shortcut_error: None,
            key_search,
            about: None,
            open_pick: None,
            pick_active: 0,
            pick_scroll: ScrollHandle::new(),
            pick_widths: Rc::default(),
            width: Rc::new(Cell::new(1100.)),
            voices: None,
            voices_task: None,
            volume,
            contrast,
            export_note: None,
            import_note: None,
            reset_asking: false,
            web_confirm: None,
            web_pairing: false,
            web_copied: false,
            copied: false,
            profile,
            screen: None,
        };
        view.detect_claude(cx);
        view.find_shells(cx);
        // Debug builds: `WRAITHGRID_SETTINGS_PAGE=<id>` opens a page, `…_SEARCH` searches.
        if cfg!(debug_assertions) {
            if let Some(p) = std::env::var("WRAITHGRID_SETTINGS_PAGE")
                .ok()
                .and_then(|p| PageId::parse(&p))
            {
                view.page = p;
                // A screen of its own is made once the window listens.
                if pages::page(p).view {
                    cx.defer_in(window, move |this, _, cx| this.open_page(p, cx));
                }
            }
            if let Ok(q) = std::env::var("WRAITHGRID_SETTINGS_SEARCH") {
                view.search.update(cx, |i, cx| i.set_value(q, window, cx));
            }
        }
        view
    }

    /// The Wraithgrid account, for the Profile page and the pages only it has.
    pub fn set_cloud(&mut self, cloud: Arc<Cloud>, cx: &mut Context<Self>) {
        self.cloud = Some(cloud);
        cx.notify();
    }

    fn signed_in(&self) -> bool {
        self.cloud.as_ref().is_some_and(|c| c.signed_in())
    }

    /// Accounts, made by the window, shown as the Accounts page.
    pub fn show_accounts(&mut self, view: Entity<AccountsView>, cx: &mut Context<Self>) {
        self.show_screen(Screen::Accounts(view), cx);
    }

    /// Mods, made by the window, shown as the Mods page.
    pub fn show_mods(&mut self, view: Entity<ModsView>, cx: &mut Context<Self>) {
        self.show_screen(Screen::Mods(view), cx);
    }

    fn show_screen(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.flush(cx);
        self.page = screen.page();
        self.open_pick = None;
        self.recording = None;
        self.screen = Some(screen);
        cx.notify();
    }

    /// The Accounts page's view while it shows.
    pub fn accounts(&self) -> Option<Entity<AccountsView>> {
        match &self.screen {
            Some(Screen::Accounts(v)) => Some(v.clone()),
            _ => None,
        }
    }

    /// What the top bar calls this screen (`TopBar.tsx`): a page of its own by its name.
    pub fn title(&self) -> &'static str {
        match &self.screen {
            Some(Screen::Accounts(_)) => t!("Accounts"),
            Some(Screen::Mods(_)) => t!("Mods"),
            Some(Screen::Mcp(_)) => t!("MCP servers"),
            None => t!("Settings"),
        }
    }

    /// The config after the window applied a change (or anything else changed it).
    pub fn sync(&mut self, config: &Config, cx: &mut Context<Self>) {
        match &self.screen {
            Some(Screen::Accounts(v)) => v.update(cx, |v, cx| v.sync(config, cx)),
            Some(Screen::Mods(v)) => v.update(cx, |v, cx| v.set_config(config.clone(), cx)),
            Some(Screen::Mcp(v)) => v.update(cx, |v, cx| v.set_config(config.clone(), cx)),
            None => {}
        }
        // A field still waiting to be saved keeps its typed value.
        let mut next = config.clone();
        for (_, patch, _) in &self.pending {
            patch(&mut next);
        }
        self.config = next;
        cx.notify();
    }

    /// Saves every field still waiting (before the page goes away).
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        let fields: Vec<Field> = self.pending.iter().map(|(f, _, _)| *f).collect();
        for f in fields {
            self.flush_field(f, cx);
        }
    }

    /// The fields still waiting to be saved, for the window to apply before it drops the page
    /// (an event sent from a page being dropped may never arrive).
    pub fn take_pending(&mut self) -> Vec<SettingsPatch> {
        self.pending.drain(..).map(|(_, patch, _)| patch).collect()
    }

    /// How many panes "Restart claude panes" restarted.
    pub fn set_restarted(&mut self, n: usize, cx: &mut Context<Self>) {
        self.restarted = Some(n);
        cx.notify();
    }

    /// Updates and about: the updates card and What's new; its "check on launch" switch is a
    /// setting like any other.
    pub fn set_about(&mut self, about: Entity<AboutView>, cx: &mut Context<Self>) {
        let sub = cx.subscribe(&about, |this, _, event: &AboutEvent, cx| match event {
            AboutEvent::CheckOnLaunch(on) => {
                let on = *on;
                this.update(cx, move |s| s.check_updates_on_launch = on);
            }
        });
        self._subscriptions.push(sub);
        self._subscriptions
            .push(cx.observe(&about, |_, _, cx| cx.notify()));
        self.about = Some(about);
    }

    /// Opens a page by its id ("keyboard") or its old tab label ("About").
    pub fn show_tab(&mut self, label: &str, cx: &mut Context<Self>) {
        let id = PageId::parse(&label.to_lowercase()).or(match label {
            "Advanced" => Some(PageId::Machines),
            "Agents & CLIs" => Some(PageId::Clis),
            _ => None,
        });
        if let Some(id) = id {
            self.open_page(id, cx);
        }
    }

    /// While a chord is being recorded the window must not act on app shortcuts.
    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    /// `WRAITHGRID_OPEN=theme-editor|themes`: Appearance with the editor or gallery open.
    pub fn open_theme_tool(&mut self, editor: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.page = PageId::Appearance;
        if editor {
            self.toggle_theme_editor(window, cx);
        } else {
            self.toggle_themes_gallery(window, cx);
        }
    }

    /// The machines after the window applied a change.
    pub fn set_machines(
        &mut self,
        machines: Vec<wraithgrid_core::config::Machine>,
        cx: &mut Context<Self>,
    ) {
        self.config.machines = machines.clone();
        self.machines
            .update(cx, |m, cx| m.set_machines(machines, cx));
    }

    // ---- Pages -----------------------------------------------------------------------------

    fn pages(&self) -> Vec<&'static Page> {
        pages::pages(self.signed_in())
    }

    /// The palette's "MCP servers" (`setView('mcp')`).
    pub fn show_mcp(&mut self, cx: &mut Context<Self>) {
        self.open_page(PageId::Mcp, cx);
    }

    /// A page of its own: Accounts and Mods are made by the window (`show_*`), MCP servers
    /// here; any other page is drawn from its rows.
    fn open_page(&mut self, id: PageId, cx: &mut Context<Self>) {
        let link = match id {
            PageId::Accounts => Some(SettingsLink::Accounts),
            PageId::Mods => Some(SettingsLink::Mods),
            _ => None,
        };
        if let Some(link) = link {
            if self.screen.as_ref().is_some_and(|s| s.page() == id) {
                return;
            }
            self.flush(cx);
            cx.emit(SettingsEvent::Open(link));
            return;
        }
        if id == PageId::Mcp {
            if !matches!(self.screen, Some(Screen::Mcp(_))) {
                let config = self.config.clone();
                let view = cx.new(|cx| McpView::new(config, cx));
                self.show_screen(Screen::Mcp(view), cx);
            }
            return;
        }
        self.screen = None;
        if self.page != id {
            // Profile lists the signed-in devices afresh each time it opens.
            self.profile.devices.requested = false;
        }
        self.page = id;
        self.open_pick = None;
        self.recording = None;
        cx.notify();
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_string()
    }

    fn nav_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pages = self.pages();
        let Some(next) = pages::step_page(&pages, self.page, e.keystroke.key.as_str()) else {
            return;
        };
        cx.stop_propagation();
        self.search.update(cx, |i, cx| i.set_value("", window, cx));
        self.open_page(next, cx);
    }

    // ---- Saving ----------------------------------------------------------------------------

    /// Applies a change to the copy and sends it to the window.
    fn patch(
        &mut self,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Config) + Send + Sync + 'static,
    ) {
        change(&mut self.config);
        cx.emit(SettingsEvent::Changed(Arc::new(change)));
        cx.notify();
    }

    fn update(
        &mut self,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Settings) + Send + Sync + 'static,
    ) {
        self.patch(cx, move |c| change(&mut c.settings));
    }

    /// Sets one `prefs` option (`setPref`).
    fn set_pref(&mut self, key: &'static str, value: Value, cx: &mut Context<Self>) {
        self.update(cx, move |s| {
            s.prefs.insert(key.to_string(), value.clone());
        });
    }

    fn pref(&self, key: &str) -> Value {
        self.config
            .settings
            .prefs
            .get(key)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn input(&self, field: Field) -> Entity<InputState> {
        self.inputs
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, i)| i.clone())
            .expect("input for field")
    }

    fn error(&self, field: Field) -> Option<String> {
        self.errors
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, e)| e.clone())
    }

    /// A field changed: checked now (a bad value shows why and waits), saved once typing stops.
    fn field_changed(&mut self, field: Field, cx: &mut Context<Self>) {
        let value = self.input(field).read(cx).value().to_string();
        self.errors.retain(|(f, _)| *f != field);
        self.pending.retain(|(f, _, _)| *f != field);
        match field_patch(field, &value) {
            Err(e) => self.errors.push((field, e)),
            Ok(patch) => {
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SAVE_DEBOUNCE).await;
                    let _ = this.update(cx, |this, cx| this.flush_field(field, cx));
                });
                self.pending.push((field, patch, task));
            }
        }
        cx.notify();
    }

    fn flush_field(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some(i) = self.pending.iter().position(|(f, _, _)| *f == field) else {
            return;
        };
        let (_, patch, task) = self.pending.remove(i);
        // It may be the one running this.
        task.detach();
        patch(&mut self.config);
        cx.emit(SettingsEvent::Changed(patch));
        if field == Field::ClaudePath {
            self.detect_claude(cx);
        }
        cx.notify();
    }

    /// Sets a field's text (Browse…, a chip) and saves it at once.
    fn set_field(
        &mut self,
        field: Field,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input(field)
            .update(cx, |i, cx| i.set_value(value, window, cx));
        self.field_changed(field, cx);
        self.flush_field(field, cx);
    }

    /// Puts every field back to the config's values (after Import or Reset).
    fn reload_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending.clear();
        self.errors.clear();
        let s = self.config.settings.clone();
        let text = |k: &str| wraithgrid_core::prefs::text(&s.prefs, k).to_string();
        for (field, input) in self.inputs.clone() {
            let value = match field {
                Field::DefaultCwd => s.default_cwd.clone(),
                Field::ChatModel => s.chat_model.clone().unwrap_or_default(),
                Field::ClaudePath => self.config.claude_path.clone(),
                Field::ShellPath => s.shell_path.clone(),
                Field::ShellArgs => format_args(&s.shell_args),
                Field::CliPath(cli) => s
                    .cli_paths
                    .iter()
                    .find(|(c, _)| *c == cli)
                    .map(|(_, p)| p.clone())
                    .unwrap_or_default(),
                Field::BranchPrefix => text("branchPrefix"),
                Field::WorktreeFolder => text("worktreeFolder"),
                Field::DraftModel => text("draftModel"),
                Field::DraftStyle => text("draftStyle"),
                Field::Snooze => text("snoozePresets"),
                Field::CliArgs(cli) => wraithgrid_chat::extra_args::pref_key(cli.as_str())
                    .map(text)
                    .unwrap_or_default(),
                Field::QuietFrom => text("quietFrom"),
                Field::QuietTo => text("quietTo"),
            };
            input.update(cx, |i, cx| i.set_value(value, window, cx));
        }
        let number = |k: &str| wraithgrid_core::prefs::number(&s.prefs, k) as f32;
        self.volume
            .update(cx, |v, cx| v.set_value(number("notifyVolume"), window, cx));
        self.contrast
            .update(cx, |v, cx| v.set_value(number("contrast"), window, cx));
    }

    /// A native file (or folder) dialog; the picked path, home as `~`, goes to `field`.
    fn browse(&mut self, field: Field, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let home = home_dir().to_string_lossy().into_owned();
            let path = contract_home(&path.to_string_lossy(), &home);
            let _ = this.update_in(cx, |this, window, cx| {
                this.set_field(field, path, window, cx)
            });
        })
        .detach();
    }

    /// A text field with its error under it; `browse`: a Browse… button (Some(true) picks a
    /// folder, Some(false) a file).
    fn field_row(&self, field: Field, browse: Option<bool>, cx: &mut Context<Self>) -> Div {
        let error = self.error(field);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(field_input(&self.input(field), field)))
                    .when_some(browse, |d, folder| {
                        d.child(
                            small_button(
                                SharedString::from(format!("browse-{}", field_key(field))),
                                t!("Browse…"),
                                true,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.browse(field, folder, window, cx),
                            )),
                        )
                    }),
            )
            .when_some(error, |d, e| d.child(error_text(e, cx)))
    }

    // ---- Rows ------------------------------------------------------------------------------

    /// A dropdown (`Select`) as a settings row has it: 132–240px wide, 30px tall.
    #[allow(clippy::too_many_arguments)]
    fn select(
        &self,
        id: impl Into<SharedString>,
        aria: impl Into<SharedString>,
        options: Vec<String>,
        current: Option<usize>,
        enabled: bool,
        on_pick: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.select_sized(
            id,
            aria,
            options,
            current,
            enabled,
            PickSize::Row,
            on_pick,
            window,
            cx,
        )
    }

    /// A dropdown (`Select.tsx`): the current choice, and the list once clicked or once a key
    /// opens it. It is a Tab stop; ↑/↓, Home/End, Enter/Space, Esc and type-ahead work as in
    /// 2.16 (`logic::pick_key`). The list is as wide as the button, under it (`.ui-select-list`).
    #[allow(clippy::too_many_arguments)]
    fn select_sized(
        &self,
        id: impl Into<SharedString>,
        aria: impl Into<SharedString>,
        options: Vec<String>,
        current: Option<usize>,
        enabled: bool,
        size: PickSize,
        on_pick: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id: SharedString = id.into();
        let aria: SharedString = aria.into();
        let open = enabled && self.open_pick.as_ref() == Some(&id);
        let active = self.pick_active;
        let label = current
            .and_then(|i| options.get(i).cloned())
            .unwrap_or_default();
        let (fill, fill2, theme) = (fill(cx), fill2(cx), cx.theme().clone());
        let on_pick: Rc<OnPick> = Rc::new(on_pick);
        let widths = self.pick_widths.clone();
        let (button_id, key_id) = (id.clone(), id.clone());
        let (key_labels, key_pick) = (options.clone(), on_pick.clone());
        let (h, text) = match size {
            PickSize::Row => (30., 13.5),
            PickSize::Fill { h, text } => (h, text),
        };
        // `.inpt:focus` in parts.css: a 1px ring of the text at 50%, inside the fill.
        let ring = theme.foreground.opacity(0.5);
        let button = div()
            .id(id.clone())
            .role(Role::ComboBox)
            .aria_label(aria.clone())
            .aria_expanded(open)
            .map(|d| match size {
                PickSize::Row => d.min_w(z(132.)).max_w(z(240.)),
                PickSize::Fill { .. } => d.w_full(),
            })
            .h(z(h))
            .px(z(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap(z(12.))
            .rounded(z(8.))
            .bg(if open { fill2 } else { fill })
            .text_size(z(text))
            .when(enabled, |d| {
                d.tab_index(0)
                    .focus_visible(move |s| {
                        s.shadow(vec![BoxShadow {
                            color: ring,
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(1.),
                            inset: true,
                        }])
                    })
                    .cursor_pointer()
                    .hover(move |d| d.bg(fill2))
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        // Enter and Space are the keys' own (`pick_key`).
                        if matches!(e, ClickEvent::Keyboard(_)) {
                            return;
                        }
                        if this.open_pick.as_ref() == Some(&button_id) {
                            this.open_pick = None;
                        } else {
                            this.open_pick = Some(button_id.clone());
                            this.pick_active = current.unwrap_or(0);
                            this.pick_scroll.scroll_to_item(this.pick_active);
                        }
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                        let open = this.open_pick.as_ref() == Some(&key_id);
                        let k = &e.keystroke;
                        let plain = !(k.modifiers.control
                            || k.modifiers.alt
                            || k.modifiers.platform
                            || k.modifiers.function);
                        let step = logic::pick_key(
                            k.key.as_str(),
                            k.key_char.as_deref(),
                            plain,
                            open,
                            this.pick_active,
                            current,
                            &key_labels,
                        );
                        let Some(step) = step else {
                            return;
                        };
                        // Tab closes the list and still moves on.
                        if k.key != "tab" {
                            cx.stop_propagation();
                            window.prevent_default();
                        }
                        match step {
                            logic::PickStep::Show(i) => {
                                this.open_pick = Some(key_id.clone());
                                this.pick_active = i;
                                this.pick_scroll.scroll_to_item(i);
                            }
                            logic::PickStep::Choose(i) => {
                                this.open_pick = None;
                                key_pick(this, i, window, cx);
                            }
                            logic::PickStep::Close => this.open_pick = None,
                        }
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .min_w(px(0.))
                    .flex_shrink(1.)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label),
            )
            .child(div().flex_none().child(icon(
                PageIcon::Chevron,
                12.,
                theme.foreground,
                theme.background,
            )))
            // The button's width as drawn, so its list matches it.
            .child({
                let id = id.clone();
                canvas(
                    move |b, _, _| {
                        widths.borrow_mut().insert(id, b.size.width);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            });
        let menu = open.then(|| {
            let size = window.viewport_size();
            let count = options.len();
            let items = options.into_iter().enumerate().map(|(i, label)| {
                let on = current == Some(i);
                let on_pick = on_pick.clone();
                // `.ui-select-option`: 36px, 6px 10px, 13px, radius 7; the lit one and the
                // chosen one `--fill2`.
                div()
                    .id(SharedString::from(format!("{id}-opt-{i}")))
                    .role(Role::ListBoxOption)
                    .aria_label(label.clone())
                    .aria_selected(on)
                    .flex_none()
                    .min_h(z(36.))
                    .py(z(6.))
                    .px(z(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(z(12.))
                    .rounded(z(7.))
                    .cursor_pointer()
                    .text_size(z(13.))
                    .when(on || i == active, |d| d.bg(fill2))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.pick_active != i {
                            this.pick_active = i;
                            cx.notify();
                        }
                    }))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                    .when(on, |d| {
                        d.child(div().flex_none().child(icon(
                            PageIcon::Check,
                            13.,
                            theme.foreground,
                            theme.popover,
                        )))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_pick = None;
                        on_pick(this, i, window, cx);
                        cx.notify();
                    }))
            });
            let width = self.pick_widths.borrow().get(&id).copied();
            // `min(240, n × 36 + 12)`.
            let max_h = (count as f32 * 36. + 12.).min(240.);
            // `.ui-select-list` (parts.css): no border, radius 12, the popover's hairline and
            // shadow, 6px inside.
            let list = div()
                .id("pick-list")
                .role(Role::ListBox)
                .aria_label(aria)
                .occlude()
                // At least the button's width; a longer option widens it rather than being cut.
                .map(|d| match width {
                    Some(w) => d.min_w(w),
                    None => d.min_w(z(132.)),
                })
                .max_w(z(360.))
                .max_h(z(max_h))
                .overflow_y_scroll()
                .track_scroll(&self.pick_scroll)
                .p(z(6.))
                .mt(z(6.))
                .flex()
                .flex_col()
                .rounded(z(12.))
                .bg(theme.popover)
                .shadow(crate::page::pop_shadow(cx))
                .children(items);
            div()
                .absolute()
                .right_0()
                .bottom_0()
                .child(
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id("pick-scrim")
                                .w(size.width)
                                .h(size.height)
                                .occlude()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.open_pick = None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                ),
                        ),
                    )
                    .with_priority(2),
                )
                .child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .snap_to_window_with_margin(px(8.))
                            // `refresh-pop` 130ms.
                            .child(crate::motion::rise_in(list, "pick-list-in", 130, 4.)),
                    )
                    .with_priority(3),
                )
        });
        div()
            .relative()
            .flex_none()
            .when(size != PickSize::Row, |d| d.w_full())
            .when(!enabled, |d| d.opacity(0.45))
            .child(button)
            .children(menu)
            .into_any_element()
    }

    /// One `prefs` row: a switch, a pick or a stepper, drawn the same way for every option.
    fn pref_row(&mut self, item: &Item, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let off = item.needs_notify && !self.config.settings.notify_panes;
        let title = tr(item.title);
        let desc = item.desc.map(|d| SharedString::from(tr(d)));
        match item.row {
            Row::Switch(key) => {
                let on = self.pref(key).as_bool().unwrap_or(false);
                set_row(
                    title,
                    desc,
                    off,
                    false,
                    Switch::new(SharedString::from(format!("pref-{key}")))
                        .color(crate::theme::accent(cx))
                        .checked(on)
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            this.set_pref(key, Value::Bool(*v), cx)
                        })),
                    cx,
                )
            }
            Row::Pick(key, labels) => {
                let values = logic::pref_values(key).unwrap_or_default();
                let current = self.pref(key);
                let options = (0..values.len())
                    .map(|i| logic::pick_label(labels, &values, i))
                    .collect();
                let at = values.iter().position(|v| *v == current);
                let pick = self.select(
                    format!("pick-{key}"),
                    title,
                    options,
                    at,
                    !off,
                    move |this, i, _, cx| {
                        if let Some(v) = values.get(i) {
                            this.set_pref(key, v.clone(), cx);
                        }
                    },
                    window,
                    cx,
                );
                set_row(title, desc, off, false, pick, cx)
            }
            Row::Step(key, by, show) => {
                let (min, max) = logic::pref_range(key).unwrap_or((0, 0));
                let value = self.pref(key).as_i64().unwrap_or(min);
                let control = stepper_el(
                    key,
                    title,
                    show.text(value),
                    value <= min,
                    value >= max,
                    move |this, d, cx| {
                        let next = (value + d * by).clamp(min, max);
                        this.set_pref(key, Value::from(next), cx)
                    },
                    cx,
                );
                set_row(title, desc, off, false, control, cx)
            }
            Row::Hand(h) => self.hand_row(h, window, cx),
        }
    }

    fn section_items(
        &mut self,
        title: Option<&'static str>,
        items: &[Item],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hair = hair(cx);
        items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let first = i == 0 && title.is_none();
                div()
                    .when(!first, |d| d.border_t_1().border_color(hair))
                    .child(self.pref_row(item, window, cx))
                    .into_any_element()
            })
            .collect()
    }

    /// A page's sections, or the search's hits grouped by page.
    fn body(&mut self, window: &Window, cx: &mut Context<Self>) -> (SharedString, Vec<AnyElement>) {
        let theme = cx.theme().clone();
        let query = self.query(cx);
        let sec_title = |t: &'static str| {
            div()
                .text_size(z(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .mb(z(6.))
                .child(tr(t))
        };
        if !query.is_empty() {
            let hits = pages::search(&query, &self.pages());
            if hits.is_empty() {
                return (
                    t!("Search").into(),
                    vec![div()
                        .my(z(40.))
                        .text_color(faint(cx))
                        .child(t!("No setting matches. Try “font”, “limit” or “shell”."))
                        .into_any_element()],
                );
            }
            let out = hits
                .into_iter()
                .map(|(page, items)| {
                    let id = page.id;
                    div()
                        .id(SharedString::from(format!("hits-{}", id.as_str())))
                        .role(Role::Group)
                        .aria_label(tr(page.label))
                        // `.set-sec`: 28 down.
                        .mt(z(28.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(sec_title(page.label))
                                .child(
                                    ghost_button(
                                        SharedString::from(format!("hits-open-{}", id.as_str())),
                                        t!("Open"),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.search
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            this.open_page(id, cx);
                                        },
                                    )),
                                ),
                        )
                        .children(self.section_items(Some(""), &items, window, cx))
                        .into_any_element()
                })
                .collect();
            return (t!("Search").into(), out);
        }
        let page = pages::page(self.page);
        // `.set-lead`: 4 under the title, 13.5px `--fa`, 1.5.
        let mut out = vec![div()
            .mt(z(4.))
            .line_height(crate::lang::line_height(1.5))
            .text_size(z(13.5))
            .text_color(faint(cx))
            .child(tr(page.desc))
            .into_any_element()];
        for s in page.sections {
            out.push(
                div()
                    .mt(z(28.))
                    .flex()
                    .flex_col()
                    .when_some(s.title, |d, t| d.child(sec_title(t)))
                    .children(self.section_items(s.title, s.items, window, cx))
                    .into_any_element(),
            );
        }
        let _ = theme;
        (tr(page.label).into(), out)
    }

    /// Narrow (`@container main (max-width: 760px)`): the search and a page picker in a row
    /// above the page instead of the list beside it.
    fn narrow(&self) -> bool {
        self.width.get() < NARROW
    }

    /// The page column's width (CSS px): the panel beside (or under) the nav less its padding,
    /// 720 at most (`.set > *`); for grids that fill it (`grid_cols`).
    fn content_width(&self) -> f32 {
        let w = self.width.get();
        let panel = if self.narrow() { w } else { w - 220. };
        let pad = (w * 0.034).clamp(20., 44.);
        (panel - 2. * pad).clamp(0., 720.)
    }

    /// `.set-pick`: a dropdown of the pages, 46% of the row.
    fn page_picker(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let pages = self.pages();
        let ids: Vec<PageId> = pages.iter().map(|p| p.id).collect();
        let pick = self.select_sized(
            "settings-pick",
            t!("Settings section"),
            pages.iter().map(|p| tr(p.label).to_string()).collect(),
            ids.iter().position(|id| *id == self.page),
            true,
            // `.inpt`: 34px × density.
            PickSize::Fill {
                h: 34. * crate::theme::density(cx),
                text: 13.5,
            },
            move |this, i, window, cx| {
                if let Some(id) = ids.get(i).copied() {
                    this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    this.open_page(id, cx);
                }
            },
            window,
            cx,
        );
        div()
            .flex_none()
            .w(relative(0.46))
            .child(pick)
            .into_any_element()
    }

    fn nav(&mut self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let searching = !self.query(cx).is_empty();
        let narrow = self.narrow();
        let pages = self.pages();
        let mut list: Vec<AnyElement> = vec![];
        let mut group = "";
        for p in pages {
            if !p.group.is_empty() && p.group != group {
                list.push(
                    div()
                        .mt(z(14.))
                        .mb(z(3.))
                        .mx(z(10.))
                        .text_size(z(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(faint(cx))
                        .child(tr(p.group))
                        .into_any_element(),
                );
            }
            group = p.group;
            let on = !searching && p.id == self.page;
            let id = p.id;
            let (hover, sel) = (
                theme.foreground.opacity(0.055),
                theme.foreground.opacity(0.09),
            );
            let (dens, tx) = (crate::theme::density(cx), theme.foreground);
            list.push(
                div()
                    .id(SharedString::from(format!("settings-tab-{}", id.as_str())))
                    .role(Role::Tab)
                    .aria_label(tr(p.label))
                    .aria_selected(on)
                    // `.set-tab`: 30px × density, radius 6 (`refresh.css`), `--mu` words
                    // that turn `--tx` under the pointer, 500 when chosen (`polish.css`).
                    .h(z(30. * dens))
                    .px(z(10.))
                    .flex()
                    .items_center()
                    .gap(z(9.))
                    .rounded(z(6.))
                    .cursor_pointer()
                    .text_size(z(13.))
                    .text_color(if on {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .when(on, |d| d.bg(sel).font_weight(FontWeight::MEDIUM))
                    .hover(move |d| d.bg(if on { sel } else { hover }).text_color(tx))
                    .child(icon(
                        p.icon,
                        14.,
                        if on {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        },
                        theme.sidebar,
                    ))
                    .child(tr(p.label))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.search.update(cx, |i, cx| i.set_value("", window, cx));
                        window.focus(&this.nav_focus, cx);
                        this.open_page(id, cx);
                    }))
                    .into_any_element(),
            );
        }
        let picker = narrow.then(|| self.page_picker(window, cx));
        div()
            .id("settings-nav")
            .flex_none()
            .border_color(hair(cx))
            .flex()
            .map(|d| {
                if narrow {
                    // `.set-nav` narrow: one row, 10px 14px, a hairline under it.
                    d.w_full()
                        .flex_row()
                        .items_center()
                        .gap(z(8.))
                        .py(z(10.))
                        .px(z(14.))
                        .border_b_1()
                } else {
                    d.w(z(220.))
                        .h_full()
                        .overflow_y_scroll()
                        .pt(z(16.))
                        .px(z(10.))
                        .pb(z(20.))
                        .flex_col()
                        .border_r_1()
                }
            })
            .child(
                div()
                    .id("settings-find")
                    .map(|d| {
                        if narrow {
                            d.flex_1()
                        } else {
                            d.mx(z(2.)).mb(z(8.))
                        }
                    })
                    .h(z(32.))
                    .pl(z(10.))
                    .flex()
                    .items_center()
                    .gap(z(2.))
                    .rounded(z(6.))
                    .bg(fill(cx))
                    .text_size(z(13.))
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                        if e.keystroke.key == "escape" && !this.query(cx).is_empty() {
                            cx.stop_propagation();
                            this.search.update(cx, |i, cx| i.set_value("", window, cx));
                        }
                    }))
                    .child(icon(PageIcon::Search, 14., faint(cx), theme.background))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.search)
                                .appearance(false)
                                .cleanable(true)
                                .small()
                                .aria_label(t!("Search settings")),
                        ),
                    ),
            )
            .children(picker)
            .when(!narrow, |d| {
                d.child(
                    div()
                        .id("settings-tabs")
                        .track_focus(&self.nav_focus)
                        .role(Role::TabList)
                        .aria_label(t!("Settings sections"))
                        .flex()
                        .flex_col()
                        .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                            this.nav_key(e, window, cx)
                        }))
                        .children(list),
                )
            })
    }
}

const BAD_MODEL: &str = "A model name is letters, digits and . _ - [ ] only, up to 100 characters.";

/// What a typed value saves, or why it can't be saved.
fn field_patch(field: Field, value: &str) -> Result<SettingsPatch, String> {
    let pref = |key: &'static str, v: String| -> Result<SettingsPatch, String> {
        let max = logic::pref_max_text(key);
        if v.encode_utf16().count() > max {
            return Err(t!("Too long: {max} characters at most.", max = max));
        }
        Ok(Arc::new(move |c: &mut Config| {
            c.settings
                .prefs
                .insert(key.into(), Value::String(v.clone()));
        }))
    };
    match field {
        // As typed (`setPref`): only what the option can't hold is left out.
        Field::BranchPrefix => {
            return pref(
                "branchPrefix",
                value.chars().filter(|c| !c.is_whitespace()).collect(),
            )
        }
        Field::WorktreeFolder => return pref("worktreeFolder", value.to_string()),
        Field::DraftModel => {
            let v = value.trim();
            if !v.is_empty() && !wraithgrid_core::config::is_chat_model(v) {
                return Err(BAD_MODEL.into());
            }
            return pref("draftModel", v.to_string());
        }
        Field::DraftStyle => return pref("draftStyle", value.replace(['\r', '\n'], " ")),
        Field::Snooze => return pref("snoozePresets", value.to_string()),
        Field::CliArgs(cli) => {
            let key =
                wraithgrid_chat::extra_args::pref_key(cli.as_str()).unwrap_or("cliArgsClaude");
            return pref(key, value.replace(['\r', '\n'], " "));
        }
        Field::QuietFrom | Field::QuietTo => {
            let key = if field == Field::QuietFrom {
                "quietFrom"
            } else {
                "quietTo"
            };
            return match logic::clock_time(value) {
                Some(t) => pref(key, t),
                None => Err("Use a time like 22:00.".into()),
            };
        }
        _ => {}
    }
    let v = value.trim().to_string();
    if v.chars().count() > 4096 {
        return Err(t!("Too long: {max} characters at most.", max = 4096));
    }
    Ok(match field {
        Field::DefaultCwd if v.is_empty() => {
            return Err(t!("Type a folder, or pick one with Browse….").into())
        }
        Field::DefaultCwd => Arc::new(move |c| c.settings.default_cwd = v.clone()),
        Field::ChatModel if v.is_empty() => Arc::new(|c| c.settings.chat_model = None),
        Field::ChatModel if wraithgrid_core::config::is_chat_model(&v) => {
            Arc::new(move |c| c.settings.chat_model = Some(v.clone()))
        }
        Field::ChatModel => return Err(BAD_MODEL.into()),
        Field::ClaudePath => Arc::new(move |c| c.claude_path = v.clone()),
        Field::ShellPath => Arc::new(move |c| c.settings.shell_path = v.clone()),
        Field::ShellArgs => {
            let args = parse_args(value);
            Arc::new(move |c| c.settings.shell_args = args.clone())
        }
        Field::CliPath(cli) => Arc::new(move |c| {
            c.settings.cli_paths.retain(|(x, _)| *x != cli);
            if !v.is_empty() {
                c.settings.cli_paths.push((cli, v.clone()));
            }
        }),
        Field::BranchPrefix
        | Field::WorktreeFolder
        | Field::DraftModel
        | Field::DraftStyle
        | Field::Snooze
        | Field::CliArgs(_)
        | Field::QuietFrom
        | Field::QuietTo => unreachable!("handled above"),
    })
}

/// What a screen reader calls a text field (the 2.16 inputs' `aria-label`s).
fn field_label(field: Field) -> String {
    match field {
        Field::DefaultCwd => t!("Default working directory").into(),
        Field::ChatModel => "Model".into(),
        Field::ClaudePath => "claude binary path".into(),
        Field::ShellPath => "Shell path".into(),
        Field::ShellArgs => "Shell arguments".into(),
        Field::CliPath(c) => format!("{} binary path", c.spec().label),
        Field::BranchPrefix => "Branch prefix".into(),
        Field::WorktreeFolder => "Worktree folder".into(),
        Field::DraftModel => "Draft model".into(),
        Field::DraftStyle => "Style note".into(),
        Field::Snooze => "Snooze menu".into(),
        Field::CliArgs(c) => format!("{} extra arguments", c.spec().label),
        Field::QuietFrom => "Quiet hours from".into(),
        Field::QuietTo => "Quiet hours to".into(),
    }
}

/// A setting's text field, named for screen readers.
fn field_input(input: &Entity<InputState>, field: Field) -> Input {
    Input::new(input).aria_label(field_label(field))
}

fn field_key(field: Field) -> String {
    match field {
        Field::DefaultCwd => "cwd".into(),
        Field::ChatModel => "model".into(),
        Field::ClaudePath => "claude".into(),
        Field::ShellPath => "shell".into(),
        Field::ShellArgs => "shellargs".into(),
        Field::CliPath(c) => format!("cli-{}", c.as_str()),
        Field::BranchPrefix => "branchprefix".into(),
        Field::WorktreeFolder => "worktreefolder".into(),
        Field::DraftModel => "draftmodel".into(),
        Field::DraftStyle => "draftstyle".into(),
        Field::Snooze => "snooze".into(),
        Field::CliArgs(c) => format!("args-{}", c.as_str()),
        Field::QuietFrom => "quietfrom".into(),
        Field::QuietTo => "quietto".into(),
    }
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        // Signed out meanwhile: the account's own pages are gone.
        if pages::page(self.page).cloud && !self.signed_in() {
            self.page = PageId::General;
        }
        let search = self.search.clone();
        crate::lang::placeholder(&search, t!("Search settings"), window, cx);
        let nav = self.nav(window, cx);
        let narrow = self.narrow();
        let searching = !self.query(cx).is_empty();
        // A page of its own fills the panel with its view (`.set-view`), unless searching.
        let screen = self
            .screen
            .as_ref()
            .filter(|s| !searching && s.page() == self.page)
            .map(|s| {
                div()
                    .id("settings-panel")
                    .role(Role::TabPanel)
                    .aria_label(tr(pages::page(self.page).label))
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .when(!narrow, |d| d.h_full())
                    .child(s.element())
            });
        let (title, rows) = if screen.is_some() {
            (SharedString::default(), vec![])
        } else {
            self.body(window, cx)
        };
        let about = self.page == PageId::About && !searching;
        let menu = self.theme_menu_layer(window, cx);
        let showing_screen = screen.is_some();
        // `.set-page .set`: `clamp(20px, 3.4cqw, 44px)` at the sides, and it rises in
        // (`refresh-rise`, 180ms) each time its page (or the search) changes.
        let pad = (self.width.get() * 0.034).clamp(20., 44.);
        let rise_key = if searching {
            SharedString::from("settings-rise-search")
        } else {
            SharedString::from(format!("settings-rise-{}", self.page.as_str()))
        };
        let width = self.width.clone();
        let measure = canvas(
            move |b, window, _| {
                let zoom = f32::from(window.rem_size()) / 16.;
                let w = f32::from(b.size.width) / zoom.max(0.1);
                let was = width.replace(w);
                // Another layout (narrow, grid columns) once the width moved: draw again.
                if (was - w).abs() >= 1. {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .when(narrow, |d| d.flex_col())
            .bg(theme.background)
            .child(measure)
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.recording.is_some() {
                    cx.stop_propagation();
                    this.record(e, window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key != "escape" {
                    return;
                }
                if this.open_pick.take().is_some() {
                    cx.stop_propagation();
                    return cx.notify();
                }
                if this.web_pairing {
                    cx.stop_propagation();
                    return this.web_close_pairing(cx);
                }
                // Not typing, nothing open: back to the panes.
                if !(this.focus.is_focused(window) || this.nav_focus.is_focused(window)) {
                    return;
                }
                cx.stop_propagation();
                this.flush(cx);
                cx.emit(SettingsEvent::Close);
            }))
            .child(nav)
            .children(screen)
            .when(!showing_screen, |d| {
                d.child(
                    div()
                        .id("settings-panel")
                        .role(Role::TabPanel)
                        .aria_label(if searching {
                            SharedString::from(t!("Search results"))
                        } else {
                            title.clone()
                        })
                        .flex_1()
                        .min_w(px(0.))
                        .min_h(px(0.))
                        .when(!narrow, |d| d.h_full())
                        .overflow_y_scroll()
                        .child(crate::motion::rise(
                            div()
                                .w_full()
                                .max_w(z(if about { 1080. } else { 720. }) + z(2. * pad))
                                .pt(z(26.))
                                .px(z(pad))
                                .pb(z(60.))
                                .flex()
                                .flex_col()
                                .child(
                                    // `.set-title`: 22px, 600.
                                    div()
                                        .text_size(z(22.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(title),
                                )
                                .children(rows),
                            rise_key,
                            180,
                            4.,
                            crate::motion::ui_ease(),
                        )),
                )
            })
            .children(menu)
    }
}

// ---- Row building blocks -------------------------------------------------------------------

/// One setting per row (`Row`): its name and at most one short line on the left, the control
/// on the right; `stack` puts a wide control under the text. `off`: another setting makes it
/// do nothing, so it is dimmed and takes no clicks.
fn set_row(
    title: impl Into<SharedString>,
    desc: Option<SharedString>,
    off: bool,
    stack: bool,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let title: SharedString = title.into();
    let dens = crate::theme::density(cx);
    let text = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(div().text_size(z(13.5)).child(title.clone()))
        .when_some(desc.clone(), |d, desc| {
            d.child(
                div()
                    .text_size(z(13.))
                    .line_height(crate::lang::line_height(1.45))
                    .text_color(faint(cx))
                    .child(desc),
            )
        });
    let control = div()
        .relative()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(z(8.))
        .when(!stack, |d| d.flex_none().justify_end().max_w(relative(0.6)))
        .child(control)
        .when(off, |d| d.child(div().absolute().inset_0().occlude()));
    div()
        .id(SharedString::from(format!("row-{title}")))
        .role(Role::Group)
        .aria_label(title)
        .when_some(desc, |d, desc| d.aria_description(desc))
        .min_h(z(53. * dens))
        .py(z(8. * dens))
        .flex()
        .when(stack, |d| d.flex_col().gap(z(8.)))
        .when(!stack, |d| d.items_center().gap(z(20.)))
        .when(off, |d| d.opacity(0.45))
        .child(text)
        .child(control)
        .into_any_element()
}

/// A row of the older kind (`srow`): name and line, then its controls under them.
fn row(title: &'static str, explain: &'static str, cx: &App) -> Stateful<Div> {
    div()
        .id(title)
        .role(Role::Group)
        .aria_label(title)
        .aria_description(explain)
        .flex()
        .flex_col()
        .gap(z(10.))
        .py(z(16.))
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().text_size(z(13.5)).child(title))
                .child(
                    div()
                        .text_size(z(13.))
                        .line_height(relative(1.45))
                        .text_color(faint(cx))
                        .child(explain),
                ),
        )
}

/// `.hint`: 13px, 1.6, `--fa` (`ui.css` 309).
fn hint(text: &'static str, cx: &App) -> Div {
    hint_owned(text.into(), cx)
}

fn hint_owned(text: String, cx: &App) -> Div {
    div()
        .text_size(z(13.))
        .line_height(relative(1.6))
        .text_color(faint(cx))
        .child(text)
}

fn error_text(text: String, cx: &App) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("err-{}", text.len())))
        .role(Role::Alert)
        .aria_label(text.clone())
        .text_xs()
        .text_color(cx.theme().danger)
        .child(text)
}

fn chips(children: Vec<AnyElement>) -> Div {
    div().flex().flex_wrap().gap_2().children(children)
}

fn chip(id: SharedString, label: impl Into<SharedString>, on: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let label = label.into();
    div()
        .id(id)
        .a11y_toggle(label.clone(), on)
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .text_sm()
        .cursor_pointer()
        .border_color(if on { theme.ring } else { theme.border })
        .when(on, |d| d.bg(theme.secondary))
        .hover(|d| d.bg(theme.secondary))
        .child(label)
}

/// A plain button (`.btn`): a soft fill, no border. A disabled one is dimmed and takes no
/// clicks (callers attach `on_click` only when enabled).
fn small_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let label = label.into();
    let (fill, fill2) = (fill(cx), fill2(cx));
    div()
        .id(id.into())
        .a11y_button(label.clone())
        .h(z(30.))
        .px(z(13.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(z(8.))
        .bg(fill)
        .text_size(z(13.))
        .flex_shrink_0()
        .when(enabled, |d| d.cursor_pointer().hover(move |d| d.bg(fill2)))
        .when(!enabled, |d| d.opacity(0.45))
        .child(label)
}

/// A quiet button (`.btn.gh`): no fill until hovered.
fn ghost_button(id: impl Into<SharedString>, label: &'static str, cx: &App) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let fill = fill(cx);
    div()
        .id(id.into())
        .a11y_button(label)
        .h(z(30.))
        .px(z(13.))
        .flex()
        .items_center()
        .rounded(z(8.))
        .text_size(z(13.))
        .text_color(theme.muted_foreground)
        .cursor_pointer()
        .hover(move |d| d.bg(fill).text_color(theme.foreground))
        .child(label)
}

/// An on/off setting: a switch with its label.
fn switch(
    key: &'static str,
    label: &'static str,
    on: bool,
    set: fn(&mut Settings, bool),
    cx: &mut Context<SettingsView>,
) -> Switch {
    // `.sw.on`: the accent, as in the React app.
    let accent = crate::theme::accent(cx);
    Switch::new(key)
        .color(accent)
        .checked(on)
        .label(label)
        .on_click(cx.listener(move |this, v: &bool, _, cx| {
            let v = *v;
            this.update(cx, move |s| set(s, v))
        }))
}

/// − value + (`Stepper`); a side is off at its limit.
fn stepper_el(
    key: &'static str,
    label: &'static str,
    value: String,
    min: bool,
    max: bool,
    on_step: impl Fn(&mut SettingsView, i64, &mut Context<SettingsView>) + 'static,
    cx: &mut Context<SettingsView>,
) -> Stateful<Div> {
    // `.step` (base.css + parts.css): one `--fill` pill 32px tall, its − and + 34px wide in
    // `--mu` 16px (the text colour and `--raise` under the pointer), the value 64px wide.
    let on_step = Rc::new(on_step);
    let fill2 = fill2(cx);
    let (mu, tx) = (cx.theme().muted_foreground, cx.theme().foreground);
    let side = |d: i64, glyph: &'static str, off: bool, cx: &mut Context<SettingsView>| {
        let on_step = on_step.clone();
        div()
            .id(SharedString::from(format!(
                "{key}-{}",
                if d < 0 { "less" } else { "more" }
            )))
            .a11y_button(format!("{label}: {}", if d < 0 { "less" } else { "more" }))
            .w(z(34.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(z(8.))
            .text_size(z(16.))
            .text_color(mu)
            .when(off, |d| d.opacity(0.35))
            .when(!off, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(fill2).text_color(tx))
                    .on_click(cx.listener(move |this, _, _, cx| on_step(this, d, cx)))
            })
            .child(glyph)
    };
    div()
        .id(SharedString::from(format!("step-{key}")))
        .role(Role::Group)
        .aria_label(label)
        .h(z(32.))
        .flex()
        .items_center()
        .rounded(z(8.))
        .bg(fill(cx))
        .text_size(z(13.))
        .child(side(-1, "−", min, cx))
        .child(div().min_w(z(64.)).text_center().child(value))
        .child(side(1, "+", max, cx))
}

fn effort_label(e: ChatEffort) -> &'static str {
    match e {
        ChatEffort::Low => "Low",
        ChatEffort::Medium => "Medium",
        ChatEffort::High => "High",
        ChatEffort::Xhigh => "Extra high",
        ChatEffort::Max => "Max",
    }
}

pub(crate) fn mode_label(m: ChatMode) -> &'static str {
    match m {
        ChatMode::Default => "Ask before edits",
        ChatMode::AcceptEdits => "Accept edits",
        ChatMode::Plan => "Plan",
        ChatMode::Auto => "Auto",
        ChatMode::DontAsk => "Don't ask",
        ChatMode::BypassPermissions => "Full access",
    }
}

pub(crate) fn mode_hint(m: ChatMode) -> &'static str {
    match m {
        ChatMode::Default => "Asks before it edits files or runs commands",
        ChatMode::AcceptEdits => "Edits files on its own; still asks before commands",
        ChatMode::Plan => "Reads and plans only; changes nothing",
        ChatMode::Auto => "Decides on its own what is safe to run",
        ChatMode::DontAsk => "Refuses anything that is not already allowed",
        ChatMode::BypassPermissions => "Runs everything without asking",
    }
}

/// Settings → Appearance → Sidebar (`sidebarStyle`, 2.16): List, Cards or Compact, each with a
/// small drawing of its rows (`SidebarStyleRow`, `.ss-pick` in side-styles.css).
pub(super) fn sidebar_style_row(
    current: crate::chat_places::SidebarStyle,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    use crate::chat_places::SidebarStyle;
    let theme = cx.theme().clone();
    let tx = theme.foreground;
    let bar = |w: Option<f32>, a: f32| {
        div()
            .h(px(3.))
            .rounded(px(2.))
            .bg(tx.opacity(a))
            .map(|d| match w {
                Some(w) => d.w(relative(w)),
                None => d.flex_1(),
            })
    };
    let mark = || {
        div()
            .flex_none()
            .size(px(6.))
            .rounded(px(2.))
            .bg(tx.opacity(0.3))
    };
    let drawing = |style: SidebarStyle| -> Div {
        let base = div()
            .h(px(58.))
            .p(px(6.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border);
        match style {
            SidebarStyle::List => base.gap(px(7.)).children((0..4).map(|_| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(mark())
                    .child(bar(None, 0.22))
            })),
            SidebarStyle::Cards => base.gap(px(6.)).children((0..2).map(|_| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .pl(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(mark())
                            .child(bar(Some(0.8), 0.22)),
                    )
                    .child(div().ml(px(10.)).child(bar(Some(0.45), 0.12)))
            })),
            SidebarStyle::Compact => base.gap(px(5.)).children((0..6).map(|_| bar(None, 0.22))),
        }
    };
    let options: Vec<AnyElement> = SidebarStyle::ALL
        .iter()
        .map(|(style, label)| {
            let (style, on) = (*style, *style == current);
            let desc = match style {
                SidebarStyle::List => "One line per chat",
                SidebarStyle::Cards => "Title and state, then details",
                SidebarStyle::Compact => "Short rows for many chats",
            };
            div()
                .id(SharedString::from(format!("side-style-{}", style.as_str())))
                .role(Role::RadioButton)
                .aria_label(*label)
                .aria_description(desc)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .w(px(112.))
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(8.))
                .cursor_pointer()
                .text_xs()
                .text_color(if on {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .when(on, |d| {
                    d.bg(tx.opacity(0.09)).font_weight(FontWeight::SEMIBOLD)
                })
                .when(!on, |d| d.hover(|s| s.bg(tx.opacity(0.055))))
                .tooltip(move |window, cx| crate::tooltip::tip(desc).build(window, cx))
                .child(drawing(style))
                .child(*label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update(cx, move |s| {
                        s.prefs.insert("sidebarStyle".into(), style.as_str().into());
                    })
                }))
                .into_any_element()
        })
        .collect();
    row("Sidebar", "How chats are listed in the sidebar.", cx)
        .child(div().flex().gap_2().children(options))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use core::prelude::v1::test;

    fn apply(field: Field, value: &str) -> Result<Config, String> {
        let patch = field_patch(field, value)?;
        let mut c = wraithgrid_core::config::default_config();
        patch(&mut c);
        Ok(c)
    }

    #[test]
    fn text_options_save_as_typed_within_their_limits() {
        let c = apply(Field::BranchPrefix, " feat/ x").unwrap();
        assert_eq!(c.settings.prefs["branchPrefix"], "feat/x");
        assert!(apply(Field::BranchPrefix, &"a".repeat(41)).is_err());
        let c = apply(Field::CliArgs(AgentCli::Codex), "--a\n--b").unwrap();
        assert_eq!(c.settings.prefs["cliArgsCodex"], "--a --b");
        let c = apply(Field::QuietFrom, "7:30").unwrap();
        assert_eq!(c.settings.prefs["quietFrom"], "07:30");
        assert!(apply(Field::QuietTo, "late").is_err());
        assert!(apply(Field::DefaultCwd, "  ").is_err());
        assert_eq!(
            apply(Field::ChatModel, "").unwrap().settings.chat_model,
            None
        );
    }
}

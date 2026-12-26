//! The persisted config (`config.json`): types, validation and repair, ported from
//! `src/shared/schema.ts` and `src/shared/types.ts`. Both apps read the same file during the
//! move to GPUI, so the rules are zod's to the letter: a field with `.default` may be missing,
//! a field with `.catch` falls back when it is bad, anything else bad rejects the whole file
//! (the store then backs it up and starts from defaults). Unlike zod, unknown keys are kept, so
//! a field a newer Electron build adds survives a round trip through this app. Fields are
//! declared in schema order so the file is written in the same order as before.

use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::agent_cli::AgentCli;
use crate::event_job::EventTrigger;
use crate::task_link::{parse_task_link, parse_task_scopes, TaskLink, TaskScope};
use crate::types::*;

pub const CONFIG_VERSION: i64 = 1;

/// Unknown keys of an object, kept as they were.
pub type Extra = Map<String, Value>;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub version: i64,
    /// Override for the claude binary. Empty means auto-detect from PATH.
    pub claude_path: String,
    pub accounts: Vec<Account>,
    pub account_folders: Vec<AccountFolder>,
    pub workspaces: Vec<Workspace>,
    pub machines: Vec<Machine>,
    pub active_workspace: String,
    pub recent_folders: Vec<String>,
    pub settings: Settings,
    /// Scheduled chats (#77).
    #[serde(flatten, serialize_with = "schedule_keys")]
    pub schedules: Vec<ScheduledJob>,
    /// The open windows' places, and what the ones beside the main show (#280, `windows.rs`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<crate::windows::SavedWindow>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    /// Which CLI its panes run.
    #[serde(flatten, serialize_with = "cli_keys")]
    pub cli: AgentCli,
    /// Passed to the CLI in its config-dir variable; may start with `~`. Never read by us.
    pub config_dir: String,
    pub color: String,
    /// Beekumi's own flag, never derived from files inside configDir.
    pub signed_in: bool,
    pub imported: bool,
    pub icon: String,
    /// The sidebar folder it sits in, or None for the top level.
    pub folder_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `cli`, and for qwen `provider` beside it: 2.19.0 and before read an unknown `cli` as claude
/// and save it so, but keep keys they don't know.
fn cli_keys<S: Serializer>(cli: &AgentCli, s: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = s.serialize_map(None)?;
    map.serialize_entry("cli", cli)?;
    if *cli == AgentCli::Qwen {
        map.serialize_entry("provider", cli)?;
    }
    map.end()
}

const EVENT_JOBS_KEY: &str = "eventSchedules";

/// `schedules`, with the jobs that wait for an event (#284) under their own key: 2.19.0 and
/// before drop a job of a kind they don't know for good, but keep keys they don't know.
fn schedule_keys<S: Serializer>(jobs: &[ScheduledJob], s: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let (events, timed): (Vec<_>, Vec<_>) = jobs
        .iter()
        .partition(|j| matches!(j.when, ScheduleWhen::Event(_)));
    let mut map = s.serialize_map(None)?;
    map.serialize_entry("schedules", &timed)?;
    if !events.is_empty() {
        map.serialize_entry(EVENT_JOBS_KEY, &events)?;
    }
    map.end()
}

const QWEN_PATH_KEY: &str = "qwenCliPath";

/// `cliPaths`, with qwen's path under its own key: 2.19.0 and before drop every custom path
/// on meeting a CLI they don't know.
fn cli_path_keys<S: Serializer>(paths: &[(AgentCli, String)], s: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    struct Others<'a>(&'a [(AgentCli, String)]);
    impl Serialize for Others<'_> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            let others = self.0.iter().filter(|(c, _)| *c != AgentCli::Qwen);
            s.collect_map(others.map(|(c, p)| (c, p)))
        }
    }
    let mut map = s.serialize_map(None)?;
    map.serialize_entry("cliPaths", &Others(paths))?;
    if let Some((_, path)) = paths.iter().find(|(c, _)| *c == AgentCli::Qwen) {
        map.serialize_entry(QWEN_PATH_KEY, path)?;
    }
    map.end()
}

/// A sidebar folder that groups accounts. One level deep.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountFolder {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
    pub icon: String,
    /// Icon tint, '#rrggbb', or '' for neutral.
    pub color: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pane {
    pub id: String,
    /// None only for plain shell panes.
    pub account_id: Option<String>,
    pub cwd: String,
    pub args: Vec<String>,
    pub shell: bool,
    pub title: String,
    /// Continue the pane's conversation when Beekumi restores it.
    pub resume: bool,
    /// Something was sent to the agent, so there is a conversation to continue.
    pub has_conversation: bool,
    pub view: PaneView,
    /// The chat view's conversation id, resumed when the pane starts again.
    pub chat_session_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<ChatEffort>,
    pub chat_mode: Option<ChatMode>,
    /// The project team agent it was started as (#79).
    pub team_agent_id: Option<String>,
    /// Shown in the sidebar's Pinned section; closing the chat unpins it.
    pub pinned: bool,
    /// A chat's terminal drawer (shown, height); None: never opened. `paneSchema.drawer`.
    pub drawer: Option<PaneDrawer>,
    /// Done for now: in its project's "Settled" group in the sidebar.
    pub settled: bool,
    /// Hidden in the "Snoozed" group until then (`SNOOZE_UNTIL_PATTERN`); None: not snoozed.
    pub snooze_until: Option<String>,
    /// When its last turn ended (ms); None: none since this was saved (auto-settle).
    pub last_turn_at: Option<i64>,
    /// The issue it was started from (#276).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskLink>,
    /// The file a file tab shows, by its whole path (#291).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The shell docked under a chat; its pty is `drawer_pane_id(pane)` in the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PaneDrawer {
    pub open: bool,
    pub height: u32,
}

pub const DRAWER_HEIGHT_MIN: i64 = 180;
pub const DRAWER_HEIGHT_SAVED_MAX: i64 = 4000;
const DRAWER_SUFFIX: &str = "-drawer";

/// The pty id of a chat's drawer (`drawerPaneId` in types.ts): the id cut to fit 64 chars.
pub fn drawer_pane_id(pane_id: &str) -> String {
    let keep: String = pane_id.chars().take(64 - DRAWER_SUFFIX.len()).collect();
    format!("{keep}{DRAWER_SUFFIX}")
}

/// The pane a pty belongs to: a drawer's chat, else the id itself (`drawerOwnerId` in types.ts).
pub fn drawer_owner(pty_id: &str) -> &str {
    pty_id.strip_suffix(DRAWER_SUFFIX).unwrap_or(pty_id)
}

const SIDE_SUFFIX: &str = "-side";

/// The pane an id belongs to, for its account, folder, machine and PORT: a drawer's or a side
/// chat's pane (`<paneId>-side`, a temporary chat docked in it), else the id itself
/// (`ownerPaneId` in types.ts).
pub fn pane_owner(id: &str) -> &str {
    id.strip_suffix(SIDE_SUFFIX)
        .unwrap_or_else(|| drawer_owner(id))
}

fn parse_drawer(v: &Value) -> Option<Option<PaneDrawer>> {
    nullable(v, |v| {
        let o = v.as_object()?;
        let height = o.get("height")?.as_i64()?;
        (DRAWER_HEIGHT_MIN..=DRAWER_HEIGHT_SAVED_MAX)
            .contains(&height)
            .then_some(PaneDrawer {
                open: o.get("open")?.as_bool()?,
                height: height as u32,
            })
    })
}

/// One agent of a project's team (#79): started as a chat titled with its role.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamAgent {
    pub id: String,
    pub role: String,
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<ChatEffort>,
    pub chat_mode: Option<ChatMode>,
    /// Sent as its first message when it starts; '' = none.
    pub prompt: String,
    /// `worktree` (its own branch) or `shared` (the project's folder).
    pub folder: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum LayoutNode {
    /// A place in the grid: the chat, terminal or preview it shows, and the ids of all its
    /// tabs in order, `pane_id` among them (#291). `tabs` is empty for a single one, as every
    /// Beekumi before wrote it; an older one keeps the shown one and lists the others as
    /// hidden.
    #[serde(rename_all = "camelCase")]
    Pane {
        pane_id: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tabs: Vec<String>,
    },
    #[serde(rename_all = "camelCase")]
    Empty { slot_id: String },
    Split {
        dir: SplitDir,
        #[serde(serialize_with = "js_numbers")]
        sizes: Vec<f64>,
        children: Vec<LayoutNode>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Preview {
    pub command: String,
    pub url: String,
    /// The project's agents may use the page (#281). Written only when on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub agent: bool,
}

/// A closed chat, kept so it can be reopened and carry on.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedChat {
    pub pane: Pane,
    pub closed_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
    /// Every pane in the workspace. Panes missing from `layout` are hidden, not closed.
    pub panes: Vec<Pane>,
    pub layout: Option<LayoutNode>,
    /// The machine its panes run on (H5); None: this computer.
    pub machine_id: Option<String>,
    /// The project's folder: where its new chats start. '' = none picked.
    pub folder: String,
    pub preview: Preview,
    pub account_id: Option<String>,
    /// Chats closed here, newest first.
    pub history: Vec<ArchivedChat>,
    pub team: Vec<TeamAgent>,
    /// New panes start on a branch of their own, a git worktree (#162).
    pub worktree_panes: bool,
    /// What a new worktree gets (#168): files copied, a command run, its own PORT.
    pub worktree_setup: WorktreeSetup,
    /// The PORT given to each worktree folder made here.
    pub worktree_ports: Vec<WorktreePort>,
    /// Races started here (#168), as `raceSchema` checks them. Only the renderer reads them,
    /// but it reads `races` on every project: always an array, never missing.
    pub races: Vec<Value>,
    /// Named commands run in a terminal in the project's folder.
    pub actions: Vec<ProjectAction>,
    /// The Linear team and Jira projects its Tasks list is about (#276).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub task_scopes: Vec<TaskScope>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `projectActionSchema`: a project's named command, typed into a new terminal in its folder.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProjectAction {
    pub id: String,
    pub name: String,
    pub command: String,
    pub icon: String,
}

/// `src/shared/worktree-setup.ts`: paths copied from the main checkout, the command run in a
/// new worktree (None: suggested from the lockfile; "": none) and the PORT base.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeSetup {
    pub copy: Vec<String>,
    pub command: Option<String>,
    pub base_port: i64,
}

impl Default for WorktreeSetup {
    fn default() -> Self {
        Self {
            copy: vec![".env*".into()],
            command: None,
            base_port: 3000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WorktreePort {
    pub dir: String,
    pub port: u16,
}

/// `validCopyPattern`: relative, `/`-separated, no `..`/empty parts or `.git`, globs only in
/// the last part.
pub fn valid_copy_pattern(p: &str) -> bool {
    if !(1..=200).contains(&len16(p)) || p.starts_with('/') || p.contains(['\\', ':', '\0']) {
        return false;
    }
    let parts: Vec<&str> = p.split('/').collect();
    if parts
        .iter()
        .any(|s| s.is_empty() || *s == "." || *s == ".." || *s == ".git")
    {
        return false;
    }
    let (last, dirs) = parts.split_last().expect("split gives one part");
    dirs.iter().all(|s| !s.contains(['*', '?', '[', ']'])) && !last.contains(['[', ']'])
}

fn parse_worktree_setup(v: &Value) -> Option<WorktreeSetup> {
    let o = v.as_object()?;
    let d = WorktreeSetup::default();
    let copy = match o.get("copy") {
        None => d.copy,
        Some(c) => {
            let a = c.as_array().filter(|a| a.len() <= 20)?;
            let all: Option<Vec<String>> = a
                .iter()
                .map(|x| str_where(x, |s| len16(s) <= 200))
                .collect();
            all?.into_iter().filter(|p| valid_copy_pattern(p)).collect()
        }
    };
    let command = match o.get("command") {
        None => None,
        Some(c) => nullable(c, |c| str_where(c, |s| len16(s) <= 1000))?,
    };
    let base_port = match o.get("basePort") {
        None => d.base_port,
        Some(b) => as_int(b).filter(|n| (0..=65000).contains(n))?,
    };
    Some(WorktreeSetup {
        copy,
        command,
        base_port,
    })
}

fn parse_worktree_ports(v: &Value) -> Option<Vec<WorktreePort>> {
    let a = v.as_array().filter(|a| a.len() <= 64)?;
    a.iter()
        .map(|x| {
            let o = x.as_object()?;
            Some(WorktreePort {
                dir: str_where(o.get("dir")?, is_path)?,
                port: as_int(o.get("port")?)
                    .filter(|n| (1..=65535).contains(n))
                    .map(|n| n as u16)?,
            })
        })
        .collect()
}

/// `RACES_MAX`, `RACE_RUNNERS_MIN`/`_MAX`, `RACE_PROMPT_MAX` in src/shared/types.ts.
const RACES_MAX: usize = 4;
const RACE_RUNNERS: std::ops::RangeInclusive<usize> = 2..=4;
const RACE_PROMPT_MAX: usize = 4000;

/// `races` in `workspaceSchema`: more than `RACES_MAX` drops them all (`.max().catch([])`);
/// a race that fails `raceSchema` is dropped on its own. Kept races come back normalised
/// (`model` and `keptId` default to null), so the renderer can read every field.
fn parse_races(v: &Value) -> Option<Vec<Value>> {
    let a = v.as_array().filter(|a| a.len() <= RACES_MAX)?;
    Some(a.iter().filter_map(parse_race).collect())
}

fn parse_race(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    let id = |k: &str| str_where(o.get(k)?, is_id);
    let base = o.get("base")?.as_object()?;
    let sha = str_where(base.get("sha")?, |s| {
        (7..=64).contains(&s.len()) && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
    })?;
    let branch = nullable(base.get("branch")?, |v| {
        str_where(v, |s| (1..=255).contains(&len16(s)))
    })?;
    let runners = o.get("runners")?.as_array()?;
    if !RACE_RUNNERS.contains(&runners.len()) {
        return None;
    }
    let runners = runners
        .iter()
        .map(|r| {
            let r = r.as_object()?;
            let rid = |k: &str| str_where(r.get(k)?, is_id);
            let model = r
                .get("model")
                .and_then(|v| str_where(v, is_chat_model))
                .map_or(Value::Null, Value::String);
            Some(serde_json::json!({
                "id": rid("id")?,
                "paneId": rid("paneId")?,
                "accountId": rid("accountId")?,
                "model": model,
                "branch": str_where(r.get("branch")?, |s| (1..=100).contains(&len16(s)))?,
                "dir": str_where(r.get("dir")?, is_path)?,
            }))
        })
        .collect::<Option<Vec<_>>>()?;
    let kept_id = match o.get("keptId") {
        None | Some(Value::Null) => Value::Null,
        Some(v) => Value::String(str_where(v, is_id)?),
    };
    Some(serde_json::json!({
        "id": id("id")?,
        "prompt": str_where(o.get("prompt")?, |s| len16(s) <= RACE_PROMPT_MAX)?,
        "createdAt": as_int(o.get("createdAt")?).filter(|n| *n >= 0)?,
        "base": {
            "cwd": str_where(base.get("cwd")?, is_path)?,
            "branch": branch,
            "sha": sha,
        },
        "runners": runners,
        "keptId": kept_id,
    }))
}

/// `PROJECT_ACTIONS_MAX`, `PROJECT_ACTION_NAME_MAX`, `PROJECT_ACTION_COMMAND_MAX` in
/// src/shared/types.ts.
const PROJECT_ACTIONS_MAX: usize = 20;
const PROJECT_ACTION_NAME_MAX: usize = 40;
const PROJECT_ACTION_COMMAND_MAX: usize = 2000;

/// `actions` in `workspaceSchema`: more than the limit drops them all; a broken action is
/// dropped on its own. Name and command are kept trimmed, as zod's `.trim()` does.
fn parse_actions(v: &Value) -> Option<Vec<ProjectAction>> {
    let a = v.as_array().filter(|a| a.len() <= PROJECT_ACTIONS_MAX)?;
    Some(a.iter().filter_map(parse_action).collect())
}

fn parse_action(v: &Value) -> Option<ProjectAction> {
    let o = v.as_object()?;
    let trimmed = |k: &str, max: usize| {
        o.get(k)?
            .as_str()
            .map(str::trim)
            .filter(|s| (1..=max).contains(&len16(s)))
            .map(String::from)
    };
    Some(ProjectAction {
        id: str_where(o.get("id")?, is_id)?,
        name: trimmed("name", PROJECT_ACTION_NAME_MAX)?,
        command: trimmed("command", PROJECT_ACTION_COMMAND_MAX)?,
        icon: catch(o.get("icon"), String::new(), |v| {
            str_where(v, |s| len16(s) <= 64)
        }),
    })
}

impl Workspace {
    /// The PORT of a worktree folder made in this project (#168), by its resolved path.
    pub fn worktree_port(&self, cwd: &str, home: &std::path::Path) -> Option<u16> {
        let want = crate::paths::resolve_user_path(cwd, home);
        self.worktree_ports
            .iter()
            .find(|p| p.dir == cwd || crate::paths::resolve_user_path(&p.dir, home) == want)
            .map(|p| p.port)
    }
}

/// Another computer whose Beekumi runs this workspace's panes, reached with `ssh` (H5).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub ssh_host: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub font_family: TerminalFont,
    pub font_size: i64,
    #[serde(serialize_with = "js_number")]
    pub ui_zoom: f64,
    pub theme: ThemePreference,
    pub theme_dark: String,
    pub theme_light: String,
    pub accent: Accent,
    pub terminal_palette: TerminalPalette,
    pub default_account_id: Option<String>,
    pub default_cwd: String,
    pub pinned_folders: Vec<String>,
    pub sidebar_collapsed: bool,
    pub sidebar_open_projects: Vec<String>,
    pub sidebar_width: i64,
    pub diff_width: i64,
    pub shared_mode: SharedMode,
    pub check_updates_on_launch: bool,
    pub notify_panes: bool,
    pub auto_switch_mode: AutoSwitchMode,
    pub auto_switch_at: i64,
    pub shell_path: String,
    pub shell_args: Vec<String>,
    pub mod_dirs: Vec<String>,
    pub gpu_terminal: bool,
    pub on_window_close: CloseMode,
    pub cli_access: bool,
    /// Agents may ask to use desktop apps (#289, experimental). 2.19 and before keep the key unread.
    pub computer_use: bool,
    pub new_pane_view: PaneView,
    pub chat_only_migrated: bool,
    pub chat_model: Option<String>,
    pub chat_effort: Option<ChatEffort>,
    pub chat_mode: Option<ChatMode>,
    #[serde(flatten, serialize_with = "cli_path_keys")]
    pub cli_paths: Vec<(AgentCli, String)>,
    /// Changed keys only: a chord string (the form before `when`) or `{ chord, when }`.
    #[serde(serialize_with = "ordered_map")]
    pub shortcuts: Vec<(ShortcutId, ShortcutSetting)>,
    /// Saved prompts and commands (#279), see saved.rs. 2.19 and before keep the key unread.
    pub saved_prompts: Vec<crate::saved::SavedItem>,
    /// The settings screen's options (#174), see prefs.rs.
    pub prefs: serde_json::Map<String, Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            font_family: TerminalFont::JetBrainsMono,
            font_size: FONT_SIZE_DEFAULT,
            ui_zoom: 1.0,
            theme: ThemePreference::Dark,
            theme_dark: "wraith".into(),
            theme_light: "daylight".into(),
            accent: Accent::Theme,
            terminal_palette: TerminalPalette::Match,
            default_account_id: None,
            default_cwd: "~".into(),
            pinned_folders: vec![],
            sidebar_collapsed: false,
            sidebar_open_projects: vec![],
            sidebar_width: SIDEBAR_WIDTH_DEFAULT,
            diff_width: DIFF_WIDTH_DEFAULT,
            shared_mode: SharedMode::Overall,
            check_updates_on_launch: true,
            notify_panes: true,
            auto_switch_mode: AutoSwitchMode::Ask,
            auto_switch_at: 95,
            shell_path: String::new(),
            shell_args: vec![],
            mod_dirs: vec![],
            gpu_terminal: false,
            on_window_close: CloseMode::Ask,
            cli_access: false,
            computer_use: false,
            new_pane_view: PaneView::Chat,
            chat_only_migrated: false,
            chat_model: None,
            chat_effort: None,
            chat_mode: None,
            cli_paths: vec![],
            shortcuts: vec![],
            saved_prompts: vec![],
            prefs: crate::prefs::parse_prefs(None),
            extra: Extra::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScheduleWhen {
    Once {
        at: String,
    },
    Weekly {
        days: Vec<i64>,
        time: String,
    },
    Hours {
        every: i64,
        from: String,
    },
    /// `fiveHour` or `sevenDay`.
    Reset {
        window: String,
    },
    /// When something happens (#284), not at a time.
    Event(Box<EventTrigger>),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScheduleTarget {
    New,
    #[serde(rename_all = "camelCase")]
    Chat {
        pane_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRun {
    pub at: i64,
    /// running, done, failed, missed, skipped or waiting.
    pub result: String,
    pub pane_id: Option<String>,
    pub note: String,
    /// What started it ("#12 Fix login", "Run now"); empty: its time came.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub started_by: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledJob {
    pub id: String,
    pub ws_id: String,
    pub account_id: String,
    pub prompt: String,
    pub model: Option<String>,
    pub effort: Option<ChatEffort>,
    pub chat_mode: Option<ChatMode>,
    pub when: ScheduleWhen,
    pub target: ScheduleTarget,
    /// `wait` or `switch`.
    pub at_limit: String,
    pub enabled: bool,
    pub one_shot: bool,
    pub next_at: Option<i64>,
    pub runs: Vec<ScheduleRun>,
}

// ---- Serialization helpers: write numbers and maps the way JSON.stringify does ----------

/// `1` rather than `1.0` for a whole number, as JavaScript writes it.
fn js_number<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() < 9.007_199_254_740_992e15 {
        s.serialize_i64(*v as i64)
    } else {
        s.serialize_f64(*v)
    }
}

fn js_numbers<S: Serializer>(v: &[f64], s: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = s.serialize_seq(Some(v.len()))?;
    for n in v {
        seq.serialize_element(&JsNum(*n))?;
    }
    seq.end()
}

struct JsNum(f64);
impl Serialize for JsNum {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        js_number(&self.0, s)
    }
}

fn ordered_map<K: Serialize, V: Serialize, S: Serializer>(
    v: &[(K, V)],
    s: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = s.serialize_map(Some(v.len()))?;
    for (k, val) in v {
        map.serialize_entry(k, val)?;
    }
    map.end()
}

// ---- Value checks shared by the schema ---------------------------------------------------

/// zod measures string length in UTF-16 code units.
fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

fn chars_in(s: &str, extra: &str) -> bool {
    s.chars()
        .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

pub fn is_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && chars_in(s, "_-")
}

fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// `CHAT_MODEL_PATTERN`, plus `/` and `:` after the first character (provider model ids);
/// the first is never `-`. Same rule as the chat crate's `is_valid_model`.
pub fn is_chat_model(s: &str) -> bool {
    (1..=100).contains(&s.len()) && !s.starts_with(['-', '/', ':']) && chars_in(s, "._[]-/:")
}

/// `chatSessionIdSchema`: /^[A-Za-z0-9_-]{1,128}$/
pub fn is_chat_session_id(s: &str) -> bool {
    (1..=128).contains(&s.len()) && chars_in(s, "_-")
}

/// Never starts with `-` (it would be read as an ssh option) and has no spaces or quotes.
pub fn is_ssh_host(s: &str) -> bool {
    let ok = |c: char| c.is_ascii_alphanumeric() || "_.@%:[]".contains(c);
    (1..=255).contains(&s.len())
        && s.chars().next().is_some_and(ok)
        && s.chars().skip(1).all(|c| ok(c) || c == '-')
}

fn is_hhmm(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && matches!(
            (b[0], b[1]),
            (b'0'..=b'1', b'0'..=b'9') | (b'2', b'0'..=b'3')
        )
        && (b'0'..=b'5').contains(&b[3])
        && b[4].is_ascii_digit()
}

/// `LOCAL_DATETIME_PATTERN`: YYYY-MM-DDTHH:MM
fn is_local_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 16
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && b[10] == b'T'
        && is_hhmm(&s[11..])
}

/// `SNOOZE_UNTIL_PATTERN`: `YYYY-MM-DDTHH:MM:SS.mmmZ`, as `Date#toISOString` writes it.
fn is_snooze_until(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    b.len() == 24
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b'T'
        && digits(11..13)
        && b[13] == b':'
        && digits(14..16)
        && b[16] == b':'
        && digits(17..19)
        && b[19] == b'.'
        && digits(20..23)
        && b[23] == b'Z'
}

fn as_int(v: &Value) -> Option<i64> {
    let f = v.as_f64()?;
    (f.fract() == 0.0).then_some(f as i64)
}

/// A `.catch` field: anything missing or invalid becomes the fallback.
fn catch<T>(v: Option<&Value>, fallback: T, parse: impl FnOnce(&Value) -> Option<T>) -> T {
    v.and_then(parse).unwrap_or(fallback)
}

fn nullable<T>(v: &Value, parse: impl FnOnce(&Value) -> Option<T>) -> Option<Option<T>> {
    if v.is_null() {
        Some(None)
    } else {
        parse(v).map(Some)
    }
}

fn str_where(v: &Value, ok: impl FnOnce(&str) -> bool) -> Option<String> {
    v.as_str().filter(|s| ok(s)).map(String::from)
}

fn enum_of<T>(v: &Value, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    v.as_str().and_then(parse)
}

/// An object being validated, with its path for error messages.
struct Obj<'a> {
    map: &'a Map<String, Value>,
    at: String,
}

type Res<T> = Result<T, String>;

impl<'a> Obj<'a> {
    fn new(v: &'a Value, at: impl Into<String>) -> Res<Self> {
        let at = at.into();
        match v.as_object() {
            Some(map) => Ok(Obj { map, at }),
            None => Err(format!("{at}: expected an object")),
        }
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.map.get(key)
    }

    fn fail<T>(&self, key: &str, what: &str) -> Res<T> {
        Err(format!("{}.{key}: {what}", self.at))
    }

    /// Required, checked by `parse`.
    fn req<T>(&self, key: &str, what: &str, parse: impl FnOnce(&Value) -> Option<T>) -> Res<T> {
        match self.get(key).and_then(parse) {
            Some(v) => Ok(v),
            None => self.fail(key, what),
        }
    }

    /// `.default(d)`: missing takes `d`, present must be valid.
    fn or<T>(
        &self,
        key: &str,
        d: T,
        what: &str,
        parse: impl FnOnce(&Value) -> Option<T>,
    ) -> Res<T> {
        match self.get(key) {
            None => Ok(d),
            Some(v) => parse(v).map_or_else(|| self.fail(key, what), Ok),
        }
    }

    fn id(&self, key: &str) -> Res<String> {
        self.req(key, "invalid id", |v| str_where(v, is_id))
    }

    fn name(&self, key: &str) -> Res<String> {
        self.req(key, "must be 1–64 characters", |v| {
            str_where(v, |s| (1..=64).contains(&len16(s)))
        })
    }

    fn bool_or(&self, key: &str, d: bool) -> Res<bool> {
        self.or(key, d, "expected a boolean", Value::as_bool)
    }

    fn icon(&self) -> String {
        catch(self.get("icon"), String::new(), |v| {
            str_where(v, |s| len16(s) <= 64)
        })
    }

    fn tint(&self) -> String {
        catch(self.get("color"), String::new(), |v| {
            str_where(v, |s| s.is_empty() || is_color(s))
        })
    }

    fn nullable_id_or_null(&self, key: &str) -> Res<Option<String>> {
        self.or(key, None, "invalid id", |v| {
            nullable(v, |v| str_where(v, is_id))
        })
    }

    fn catch_model(&self, key: &str) -> Option<String> {
        catch(self.get(key), None, |v| {
            nullable(v, |v| str_where(v, is_chat_model))
        })
    }

    fn catch_effort(&self, key: &str) -> Option<ChatEffort> {
        catch(self.get(key), None, |v| {
            nullable(v, |v| enum_of(v, ChatEffort::parse))
        })
    }

    fn catch_mode(&self, key: &str) -> Option<ChatMode> {
        catch(self.get(key), None, |v| {
            nullable(v, |v| enum_of(v, ChatMode::parse))
        })
    }

    fn extra(&self, known: &[&str]) -> Extra {
        self.map
            .iter()
            .filter(|(k, _)| !known.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

fn is_path(s: &str) -> bool {
    (1..=4096).contains(&len16(s))
}

fn array<'a>(v: &'a Value, at: &str, max: usize) -> Res<&'a Vec<Value>> {
    match v.as_array() {
        Some(a) if a.len() <= max => Ok(a),
        Some(_) => Err(format!("{at}: more than {max} items")),
        None => Err(format!("{at}: expected an array")),
    }
}

fn string_list(v: &Value, max_items: usize, ok: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let a = v.as_array().filter(|a| a.len() <= max_items)?;
    a.iter().map(|x| str_where(x, &ok)).collect()
}

// ---- The schema ---------------------------------------------------------------------------

pub(crate) fn parse_layout(v: &Value, at: &str) -> Res<LayoutNode> {
    let o = Obj::new(v, at)?;
    match o.get("type").and_then(Value::as_str) {
        Some("pane") => {
            let pane_id = o.id("paneId")?;
            // Tabs that make no sense are left out, never the reason to refuse the file.
            let tabs = (o
                .get("tabs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten())
            .filter_map(Value::as_str)
            .filter(|s| is_id(s))
            .map(String::from)
            .collect();
            Ok(crate::layout::group(pane_id, tabs))
        }
        Some("empty") => Ok(LayoutNode::Empty {
            slot_id: o.id("slotId")?,
        }),
        Some("split") => {
            let dir = o.req("dir", "row or col", |v| enum_of(v, SplitDir::parse))?;
            let sizes = o.req("sizes", "sizes 0–100", |v| {
                v.as_array()?
                    .iter()
                    .map(|n| n.as_f64().filter(|f| (0.0..=100.0).contains(f)))
                    .collect::<Option<Vec<f64>>>()
            })?;
            let kids = o.get("children").and_then(Value::as_array);
            let Some(kids) = kids.filter(|k| (1..=16).contains(&k.len())) else {
                return o.fail("children", "1–16 children");
            };
            let children = kids
                .iter()
                .enumerate()
                .map(|(i, c)| parse_layout(c, &format!("{at}.children[{i}]")))
                .collect::<Res<Vec<_>>>()?;
            if sizes.len() != children.len() {
                return o.fail("sizes", "sizes must match children");
            }
            Ok(LayoutNode::Split {
                dir,
                sizes,
                children,
            })
        }
        _ => o.fail("type", "pane, empty or split"),
    }
}

const ACCOUNT_KEYS: &[&str] = &[
    "id",
    "name",
    "cli",
    "configDir",
    "color",
    "signedIn",
    "imported",
    "icon",
    "folderId",
];

fn parse_account(v: &Value, at: &str) -> Res<Account> {
    let o = Obj::new(v, at)?;
    let mut cli = catch(o.get("cli"), AgentCli::Claude, |v| {
        enum_of(v, AgentCli::parse)
    });
    // `provider` (see `cli_keys`) undoes only the claude an older app wrote over qwen: any
    // other `cli` was picked there since.
    let marked = o.get("provider").and_then(Value::as_str) == Some("qwen");
    if marked && cli == AgentCli::Claude {
        cli = AgentCli::Qwen;
    }
    let mut extra = o.extra(ACCOUNT_KEYS);
    if marked || cli == AgentCli::Qwen {
        extra.remove("provider");
    }
    Ok(Account {
        id: o.id("id")?,
        name: o.name("name")?,
        cli,
        config_dir: o.req("configDir", "a path", |v| str_where(v, is_path))?,
        color: o.req("color", "#rrggbb", |v| str_where(v, is_color))?,
        signed_in: o.bool_or("signedIn", false)?,
        imported: o.bool_or("imported", false)?,
        icon: o.icon(),
        folder_id: o.nullable_id_or_null("folderId")?,
        extra,
    })
}

const FOLDER_KEYS: &[&str] = &["id", "name", "collapsed", "icon", "color"];

fn parse_folder(v: &Value, at: &str) -> Res<AccountFolder> {
    let o = Obj::new(v, at)?;
    Ok(AccountFolder {
        id: o.id("id")?,
        name: o.name("name")?,
        collapsed: o.bool_or("collapsed", false)?,
        icon: o.icon(),
        color: o.tint(),
        extra: o.extra(FOLDER_KEYS),
    })
}

const PANE_KEYS: &[&str] = &[
    "id",
    "accountId",
    "cwd",
    "args",
    "shell",
    "title",
    "resume",
    "hasConversation",
    "view",
    "chatSessionId",
    "model",
    "effort",
    "chatMode",
    "teamAgentId",
    "pinned",
    "drawer",
    "settled",
    "snoozeUntil",
    "lastTurnAt",
    "task",
    "file",
];

fn parse_pane(v: &Value, at: &str) -> Res<Pane> {
    let o = Obj::new(v, at)?;
    Ok(Pane {
        id: o.id("id")?,
        account_id: o.req("accountId", "invalid id", |v| {
            nullable(v, |v| str_where(v, is_id))
        })?,
        cwd: o.req("cwd", "a path", |v| str_where(v, is_path))?,
        args: o.or("args", vec![], "up to 32 arguments", |v| {
            string_list(v, 32, |s| len16(s) <= 1000)
        })?,
        shell: o.bool_or("shell", false)?,
        title: o.or("title", String::new(), "up to 128 characters", |v| {
            str_where(v, |s| len16(s) <= 128)
        })?,
        resume: o.bool_or("resume", true)?,
        has_conversation: o.bool_or("hasConversation", false)?,
        // Panes saved before chat views existed stay terminals (their agent may still run).
        view: catch(o.get("view"), PaneView::Terminal, |v| {
            enum_of(v, PaneView::parse)
        }),
        chat_session_id: catch(o.get("chatSessionId"), None, |v| {
            nullable(v, |v| str_where(v, is_chat_session_id))
        }),
        model: o.catch_model("model"),
        effort: o.catch_effort("effort"),
        chat_mode: o.catch_mode("chatMode"),
        team_agent_id: catch(o.get("teamAgentId"), None, |v| {
            nullable(v, |v| str_where(v, is_id))
        }),
        pinned: catch(o.get("pinned"), false, Value::as_bool),
        drawer: catch(o.get("drawer"), None, parse_drawer),
        settled: catch(o.get("settled"), false, Value::as_bool),
        snooze_until: catch(o.get("snoozeUntil"), None, |v| {
            nullable(v, |v| str_where(v, is_snooze_until))
        }),
        last_turn_at: catch(o.get("lastTurnAt"), None, |v| {
            nullable(v, |v| v.as_i64().filter(|n| *n >= 0))
        }),
        task: catch(o.get("task"), None, |v| nullable(v, parse_task_link)),
        file: catch(o.get("file"), None, |v| {
            nullable(v, |v| str_where(v, is_path))
        }),
        extra: o.extra(PANE_KEYS),
    })
}

fn parse_team_agent(v: &Value, at: &str) -> Res<TeamAgent> {
    let o = Obj::new(v, at)?;
    Ok(TeamAgent {
        id: o.id("id")?,
        role: o.req("role", "1–40 characters", |v| {
            v.as_str()
                .map(str::trim)
                .filter(|s| (1..=40).contains(&len16(s)))
                .map(String::from)
        })?,
        account_id: o.req("accountId", "invalid id", |v| {
            nullable(v, |v| str_where(v, is_id))
        })?,
        model: o.catch_model("model"),
        effort: o.catch_effort("effort"),
        chat_mode: o.catch_mode("chatMode"),
        prompt: o.or("prompt", String::new(), "up to 4000 characters", |v| {
            str_where(v, |s| len16(s) <= 4000)
        })?,
        folder: catch(o.get("folder"), "worktree".into(), |v| {
            str_where(v, |s| s == "worktree" || s == "shared")
        }),
    })
}

const WORKSPACE_KEYS: &[&str] = &[
    "id",
    "name",
    "icon",
    "color",
    "panes",
    "layout",
    "machineId",
    "folder",
    "preview",
    "accountId",
    "history",
    "team",
    "worktreePanes",
    "worktreeSetup",
    "worktreePorts",
    "races",
    "actions",
    "taskScopes",
];

fn parse_workspace(v: &Value, at: &str) -> Res<Workspace> {
    let o = Obj::new(v, at)?;
    let panes = o
        .get("panes")
        .ok_or_else(|| format!("{at}.panes: required"))?;
    let panes = array(panes, &format!("{at}.panes"), 64)?
        .iter()
        .enumerate()
        .map(|(i, p)| parse_pane(p, &format!("{at}.panes[{i}]")))
        .collect::<Res<Vec<_>>>()?;
    let layout = match o.get("layout") {
        Some(Value::Null) => None,
        Some(l) => Some(parse_layout(l, &format!("{at}.layout"))?),
        None => return o.fail("layout", "required"),
    };
    let preview = catch(
        o.get("preview"),
        Preview {
            command: String::new(),
            url: String::new(),
            agent: false,
        },
        |v| {
            let p = v.as_object()?;
            let field = |k: &str, max: usize| match p.get(k) {
                None => Some(String::new()),
                Some(x) => str_where(x, |s| len16(s) <= max),
            };
            Some(Preview {
                command: field("command", 1000)?,
                url: field("url", 2048)?,
                agent: p.get("agent") == Some(&Value::Bool(true)),
            })
        },
    );
    let history = catch(o.get("history"), vec![], |v| {
        let a = v.as_array().filter(|a| a.len() <= 200)?;
        a.iter()
            .map(|h| {
                let h = Obj::new(h, "history").ok()?;
                let pane = parse_pane(h.get("pane")?, "history.pane").ok()?;
                let closed_at = h.get("closedAt").and_then(as_int).filter(|n| *n >= 0)?;
                Some(ArchivedChat { pane, closed_at })
            })
            .collect()
    });
    let team = catch(o.get("team"), vec![], |v| {
        let a = v.as_array().filter(|a| a.len() <= TEAM_MAX)?;
        a.iter().map(|t| parse_team_agent(t, "team").ok()).collect()
    });
    Ok(Workspace {
        id: o.id("id")?,
        name: o.name("name")?,
        icon: o.icon(),
        color: o.tint(),
        panes,
        layout,
        machine_id: o.nullable_id_or_null("machineId")?,
        folder: o.or("folder", String::new(), "up to 4096 characters", |v| {
            str_where(v, |s| len16(s) <= 4096)
        })?,
        preview,
        account_id: o.nullable_id_or_null("accountId")?,
        history,
        team,
        worktree_panes: catch(o.get("worktreePanes"), false, Value::as_bool),
        worktree_setup: catch(
            o.get("worktreeSetup"),
            WorktreeSetup::default(),
            parse_worktree_setup,
        ),
        worktree_ports: catch(o.get("worktreePorts"), vec![], parse_worktree_ports),
        races: catch(o.get("races"), vec![], parse_races),
        actions: catch(o.get("actions"), vec![], parse_actions),
        task_scopes: catch(o.get("taskScopes"), vec![], parse_task_scopes),
        extra: o.extra(WORKSPACE_KEYS),
    })
}

fn parse_machine(v: &Value, at: &str) -> Res<Machine> {
    let o = Obj::new(v, at)?;
    Ok(Machine {
        id: o.id("id")?,
        name: o.name("name")?,
        ssh_host: o.req("sshHost", "not a valid ssh host", |v| {
            str_where(v, is_ssh_host)
        })?,
    })
}

/// Settings saved before #161 had `autoSwitchAtLimit: boolean`: on asks first now, off stays
/// off. The old key is then dropped with the other unknown ones.
pub fn migrate_settings(raw: &Value) -> Value {
    let Some(map) = raw.as_object() else {
        return raw.clone();
    };
    if map.contains_key("autoSwitchMode") {
        return raw.clone();
    }
    let Some(on) = map.get("autoSwitchAtLimit").and_then(Value::as_bool) else {
        return raw.clone();
    };
    let mut out = map.clone();
    out.insert(
        "autoSwitchMode".into(),
        Value::from(if on { "ask" } else { "off" }),
    );
    Value::Object(out)
}

const SETTINGS_KEYS: &[&str] = &[
    "fontFamily",
    "fontSize",
    "uiZoom",
    "theme",
    "themeDark",
    "themeLight",
    "accent",
    "terminalPalette",
    "defaultAccountId",
    "defaultCwd",
    "pinnedFolders",
    "sidebarCollapsed",
    "sidebarOpenProjects",
    "sidebarWidth",
    "diffWidth",
    "sharedMode",
    "checkUpdatesOnLaunch",
    "notifyPanes",
    "autoSwitchMode",
    "autoSwitchAt",
    "shellPath",
    "shellArgs",
    "modDirs",
    "gpuTerminal",
    "onWindowClose",
    "cliAccess",
    "computerUse",
    "newPaneView",
    "chatOnlyMigrated",
    "chatModel",
    "chatEffort",
    "chatMode",
    "cliPaths",
    "qwenCliPath",
    "shortcuts",
    "savedPrompts",
    "prefs",
    // Dropped by zod as unknown after migrate_settings has read it.
    "autoSwitchAtLimit",
];

fn int_in(v: &Value, min: i64, max: i64) -> Option<i64> {
    as_int(v).filter(|n| (min..=max).contains(n))
}

fn no_nul(s: &str) -> bool {
    !s.contains('\0')
}

/// An unknown CLI or a bad path drops alone. `qwen` is qwen's own key, which wins over a
/// `cliPaths` entry.
fn parse_cli_paths(map: Option<&Value>, qwen: Option<&Value>) -> Vec<(AgentCli, String)> {
    let path = |x: &Value| str_where(x, |s| len16(s) <= 4096 && no_nul(s));
    let mut out: Vec<(AgentCli, String)> = map
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, x)| Some((AgentCli::parse(k)?, path(x)?)))
        .collect();
    if let Some(p) = qwen.and_then(path) {
        out.retain(|(c, _)| *c != AgentCli::Qwen);
        out.push((AgentCli::Qwen, p));
    }
    out
}

pub fn parse_settings(raw: &Value) -> Res<Settings> {
    let v = migrate_settings(raw);
    let o = Obj::new(&v, "settings")?;
    let d = Settings::default();
    Ok(Settings {
        font_family: o.or("fontFamily", d.font_family, "unknown font", |v| {
            enum_of(v, TerminalFont::parse)
        })?,
        font_size: o.or("fontSize", d.font_size, "10–20", |v| {
            int_in(v, FONT_SIZE_MIN, FONT_SIZE_MAX)
        })?,
        ui_zoom: catch(o.get("uiZoom"), 1.0, |v| {
            v.as_f64().filter(|z| (0.67..=2.0).contains(z))
        }),
        theme: o.or("theme", d.theme, "system, dark or light", |v| {
            enum_of(v, ThemePreference::parse)
        })?,
        theme_dark: catch(o.get("themeDark"), d.theme_dark, |v| str_where(v, is_id)),
        theme_light: catch(o.get("themeLight"), d.theme_light, |v| str_where(v, is_id)),
        accent: o.or("accent", d.accent, "unknown accent", |v| {
            enum_of(v, Accent::parse)
        })?,
        terminal_palette: o.or(
            "terminalPalette",
            d.terminal_palette,
            "unknown palette",
            |v| enum_of(v, TerminalPalette::parse),
        )?,
        default_account_id: o.nullable_id_or_null("defaultAccountId")?,
        default_cwd: o.or("defaultCwd", d.default_cwd, "a path", |v| {
            str_where(v, is_path)
        })?,
        pinned_folders: catch(o.get("pinnedFolders"), vec![], |v| {
            string_list(v, 20, is_path)
        }),
        sidebar_collapsed: o.bool_or("sidebarCollapsed", false)?,
        sidebar_open_projects: catch(o.get("sidebarOpenProjects"), vec![], |v| {
            string_list(v, 500, is_id)
        }),
        sidebar_width: catch(o.get("sidebarWidth"), SIDEBAR_WIDTH_DEFAULT, |v| {
            int_in(v, SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX)
        }),
        diff_width: catch(o.get("diffWidth"), DIFF_WIDTH_DEFAULT, |v| {
            int_in(v, DIFF_WIDTH_MIN, DIFF_WIDTH_MAX)
        }),
        shared_mode: o.or("sharedMode", d.shared_mode, "overall or per-account", |v| {
            enum_of(v, SharedMode::parse)
        })?,
        check_updates_on_launch: o.bool_or("checkUpdatesOnLaunch", true)?,
        notify_panes: o.bool_or("notifyPanes", true)?,
        auto_switch_mode: catch(o.get("autoSwitchMode"), AutoSwitchMode::Ask, |v| {
            enum_of(v, AutoSwitchMode::parse)
        }),
        auto_switch_at: catch(o.get("autoSwitchAt"), 95, |v| int_in(v, 50, 100)),
        shell_path: o.or("shellPath", String::new(), "up to 4096 characters", |v| {
            str_where(v, |s| len16(s) <= 4096)
        })?,
        shell_args: o.or("shellArgs", vec![], "up to 32 arguments", |v| {
            string_list(v, 32, |s| len16(s) <= 1000 && no_nul(s))
        })?,
        mod_dirs: o.or("modDirs", vec![], "up to 16 folders", |v| {
            string_list(v, MOD_DIRS_MAX, |s| is_path(s) && no_nul(s))
        })?,
        gpu_terminal: o.bool_or("gpuTerminal", false)?,
        on_window_close: catch(o.get("onWindowClose"), CloseMode::Ask, |v| {
            enum_of(v, CloseMode::parse)
        }),
        cli_access: o.bool_or("cliAccess", false)?,
        computer_use: catch(o.get("computerUse"), false, Value::as_bool),
        new_pane_view: catch(o.get("newPaneView"), PaneView::Chat, |v| {
            enum_of(v, PaneView::parse)
        }),
        chat_only_migrated: o.bool_or("chatOnlyMigrated", false)?,
        chat_model: o.catch_model("chatModel"),
        chat_effort: o.catch_effort("chatEffort"),
        // Full access is only offered per chat, never by default: a saved one is dropped.
        chat_mode: o
            .catch_mode("chatMode")
            .filter(|m| *m != ChatMode::BypassPermissions),
        cli_paths: parse_cli_paths(o.get("cliPaths"), o.get(QWEN_PATH_KEY)),
        // An unknown command or a bad entry drops alone (`parseShortcutSettings`).
        shortcuts: catch(o.get("shortcuts"), vec![], |v| {
            Some(
                v.as_object()?
                    .iter()
                    .filter_map(|(k, x)| Some((ShortcutId::parse(k)?, parse_shortcut_setting(x)?)))
                    .collect(),
            )
        }),
        saved_prompts: catch(o.get("savedPrompts"), vec![], crate::saved::parse_saved),
        prefs: crate::prefs::parse_prefs(o.get("prefs")),
        extra: o
            .extra(SETTINGS_KEYS)
            .into_iter()
            .filter(|(k, _)| k != "autoSwitchAtLimit")
            .collect(),
    })
}

/// `/^(?:(?:mod|ctrl)\+)?(?:shift\+)?(?:alt\+)?[A-Za-z0-9]{1,24}$/` (`SHORTCUT_CHORD_PATTERN`).
pub fn is_shortcut(s: &str) -> bool {
    let rest = s
        .strip_prefix("mod+")
        .or_else(|| s.strip_prefix("ctrl+"))
        .unwrap_or(s);
    let rest = rest.strip_prefix("shift+").unwrap_or(rest);
    let rest = rest.strip_prefix("alt+").unwrap_or(rest);
    (1..=24).contains(&rest.len()) && rest.chars().all(|c| c.is_ascii_alphanumeric())
}

/// A saved key: the old plain chord, or `{ chord: string | null, when }`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ShortcutSetting {
    Chord(String),
    Entry {
        chord: Option<String>,
        when: ShortcutWhen,
    },
}

fn parse_shortcut_setting(v: &Value) -> Option<ShortcutSetting> {
    if let Some(s) = v.as_str() {
        return is_shortcut(s).then(|| ShortcutSetting::Chord(s.into()));
    }
    let o = v.as_object()?;
    Some(ShortcutSetting::Entry {
        chord: nullable(o.get("chord")?, |c| str_where(c, is_shortcut))?,
        when: enum_of(o.get("when")?, ShortcutWhen::parse)?,
    })
}

/// One scheduled job; a bad job drops alone, not the whole list or the config.
fn parse_job(v: &Value) -> Option<ScheduledJob> {
    let o = Obj::new(v, "job").ok()?;
    let when = {
        let w = Obj::new(o.get("when")?, "when").ok()?;
        match w.get("kind")?.as_str()? {
            "once" => ScheduleWhen::Once {
                at: str_where(w.get("at")?, is_local_datetime)?,
            },
            "weekly" => {
                let days = w
                    .get("days")?
                    .as_array()
                    .filter(|d| (1..=7).contains(&d.len()))?;
                ScheduleWhen::Weekly {
                    days: days
                        .iter()
                        .map(|d| int_in(d, 0, 6))
                        .collect::<Option<_>>()?,
                    time: str_where(w.get("time")?, is_hhmm)?,
                }
            }
            "hours" => ScheduleWhen::Hours {
                every: int_in(w.get("every")?, 1, 24)?,
                from: str_where(w.get("from")?, is_hhmm)?,
            },
            "reset" => ScheduleWhen::Reset {
                window: str_where(w.get("window")?, |s| s == "fiveHour" || s == "sevenDay")?,
            },
            "event" => ScheduleWhen::Event(Box::new(EventTrigger::parse(o.get("when")?)?)),
            _ => return None,
        }
    };
    let target = catch(o.get("target"), ScheduleTarget::New, |v| {
        let t = v.as_object()?;
        match t.get("kind")?.as_str()? {
            "new" => Some(ScheduleTarget::New),
            "chat" => Some(ScheduleTarget::Chat {
                pane_id: str_where(t.get("paneId")?, is_id)?,
            }),
            _ => None,
        }
    });
    let runs = catch(o.get("runs"), vec![], |v| {
        let a = v.as_array().filter(|a| a.len() <= SCHEDULE_RUNS_MAX)?;
        a.iter()
            .map(|r| {
                let r = r.as_object()?;
                let result = ["running", "done", "failed", "missed", "skipped", "waiting"];
                Some(ScheduleRun {
                    at: r.get("at").and_then(as_int).filter(|n| *n >= 0)?,
                    result: str_where(r.get("result")?, |s| result.contains(&s))?,
                    pane_id: nullable(r.get("paneId")?, |v| str_where(v, is_id))?,
                    note: match r.get("note") {
                        None => String::new(),
                        Some(n) => str_where(n, |s| len16(s) <= 300)?,
                    },
                    started_by: catch(r.get("startedBy"), String::new(), |v| {
                        str_where(v, |s| len16(s) <= 300)
                    }),
                })
            })
            .collect()
    });
    let opt_bool = |k: &str, d: bool| match o.get(k) {
        None => Some(d),
        Some(v) => v.as_bool(),
    };
    Some(ScheduledJob {
        id: str_where(o.get("id")?, is_id)?,
        ws_id: str_where(o.get("wsId")?, is_id)?,
        account_id: str_where(o.get("accountId")?, is_id)?,
        prompt: o
            .get("prompt")?
            .as_str()
            .map(str::trim)
            .filter(|s| (1..=8000).contains(&len16(s)))?
            .to_string(),
        model: o.catch_model("model"),
        effort: o.catch_effort("effort"),
        chat_mode: o.catch_mode("chatMode"),
        when,
        target,
        at_limit: catch(o.get("atLimit"), "wait".into(), |v| {
            str_where(v, |s| s == "wait" || s == "switch")
        }),
        enabled: opt_bool("enabled", true)?,
        one_shot: opt_bool("oneShot", false)?,
        next_at: catch(o.get("nextAt"), None, |v| {
            nullable(v, |v| as_int(v).filter(|n| *n >= 0))
        }),
        runs,
    })
}

const CONFIG_KEYS: &[&str] = &[
    "version",
    "claudePath",
    "accounts",
    "accountFolders",
    "workspaces",
    "machines",
    "activeWorkspace",
    "recentFolders",
    "settings",
    "schedules",
    EVENT_JOBS_KEY,
    "windows",
];

fn parse_list<T>(
    o: &Obj,
    key: &str,
    max: usize,
    min: usize,
    required: bool,
    parse: impl Fn(&Value, &str) -> Res<T>,
) -> Res<Vec<T>> {
    let Some(v) = o.get(key) else {
        return if required {
            o.fail(key, "required")
        } else {
            Ok(vec![])
        };
    };
    let a = array(v, &format!("config.{key}"), max)?;
    if a.len() < min {
        return o.fail(key, &format!("at least {min} item"));
    }
    a.iter()
        .enumerate()
        .map(|(i, x)| parse(x, &format!("config.{key}[{i}]")))
        .collect()
}

fn parse_current(v: &Value) -> Res<Config> {
    let o = Obj::new(v, "config")?;
    if o.get("version").and_then(as_int) != Some(CONFIG_VERSION) {
        return o.fail("version", "must be 1");
    }
    Ok(Config {
        version: CONFIG_VERSION,
        claude_path: o.or("claudePath", String::new(), "up to 4096 characters", |v| {
            str_where(v, |s| len16(s) <= 4096)
        })?,
        accounts: parse_list(&o, "accounts", 64, 0, true, parse_account)?,
        account_folders: parse_list(&o, "accountFolders", 32, 0, false, parse_folder)?,
        workspaces: parse_list(&o, "workspaces", 32, 1, true, parse_workspace)?,
        machines: parse_list(&o, "machines", 32, 0, false, parse_machine)?,
        active_workspace: o.id("activeWorkspace")?,
        recent_folders: o.or("recentFolders", vec![], "up to 20 paths", |v| {
            string_list(v, 20, is_path)
        })?,
        settings: match o.get("settings") {
            None => Settings::default(),
            Some(s) => parse_settings(s)?,
        },
        schedules: ["schedules", EVENT_JOBS_KEY]
            .into_iter()
            .flat_map(|key| {
                catch(o.get(key), vec![], |v| {
                    let a = v.as_array().filter(|a| a.len() <= SCHEDULES_MAX)?;
                    Some(a.iter().filter_map(parse_job).collect())
                })
            })
            .collect(),
        windows: crate::windows::parse_windows(o.get("windows")),
        extra: o.extra(CONFIG_KEYS),
    })
}

pub fn default_workspace() -> Workspace {
    Workspace {
        id: "ws-default".into(),
        name: "default".into(),
        icon: String::new(),
        color: String::new(),
        panes: vec![],
        layout: None,
        machine_id: None,
        folder: String::new(),
        preview: Preview {
            command: String::new(),
            url: String::new(),
            agent: false,
        },
        account_id: None,
        history: vec![],
        team: vec![],
        worktree_panes: false,
        worktree_setup: WorktreeSetup::default(),
        worktree_ports: vec![],
        races: vec![],
        actions: vec![],
        task_scopes: vec![],
        extra: Extra::new(),
    }
}

pub fn default_config() -> Config {
    Config {
        version: CONFIG_VERSION,
        claude_path: String::new(),
        accounts: vec![],
        account_folders: vec![],
        workspaces: vec![default_workspace()],
        machines: vec![],
        active_workspace: "ws-default".into(),
        recent_folders: vec![],
        // The new install's themes (Carbon; Graphite in #175); a saved config without them
        // keeps wraith/daylight.
        settings: Settings {
            theme_dark: "carbon".into(),
            theme_light: "carbon-light".into(),
            ..Settings::default()
        },
        schedules: vec![],
        windows: vec![],
        extra: Extra::new(),
    }
}

/// Upgrades an older on-disk shape to the current version. Unversioned files are the
/// requirements §9 shape (v0). Returns the input untouched when it is already current.
pub fn migrate_config(raw: &Value) -> Value {
    let Some(map) = raw.as_object() else {
        return raw.clone();
    };
    if map.contains_key("version") {
        // Current, or an unknown future/past version: let validation decide.
        return raw.clone();
    }
    let arr = |k: &str| map.get(k).and_then(Value::as_array).cloned();
    let (accounts, workspaces) = (arr("accounts"), arr("workspaces"));
    if accounts.is_none() && workspaces.is_none() {
        return raw.clone();
    }
    let objects = |list: Option<Vec<Value>>| -> Vec<Map<String, Value>> {
        list.unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_object().cloned())
            .collect()
    };
    let migrated: Vec<Value> = objects(workspaces)
        .into_iter()
        .enumerate()
        .map(|(i, w)| {
            let id = w
                .get("id")
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or(format!("ws-{}", i + 1));
            let name = w
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or(format!("workspace {}", i + 1));
            let panes: Vec<Value> = objects(w.get("panes").and_then(Value::as_array).cloned())
                .into_iter()
                .map(|mut p| {
                    if p.get("accountId").is_none_or(Value::is_null) {
                        p.insert("accountId".into(), Value::Null);
                    }
                    if !p.get("title").is_some_and(Value::is_string) {
                        let cwd = match p.get("cwd") {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Null) | None => String::new(),
                            Some(other) => other.to_string(),
                        };
                        p.insert("title".into(), Value::from(crate::paths::base_name(&cwd)));
                    }
                    Value::Object(p)
                })
                .collect();
            // A v0 layout was an opaque object; a null layout is auto-arranged.
            serde_json::json!({ "id": id, "name": name, "panes": panes, "layout": null })
        })
        .collect();
    let accounts: Vec<Value> = objects(accounts)
        .into_iter()
        .enumerate()
        .map(|(i, mut a)| {
            if !a.get("color").is_some_and(Value::is_string) {
                a.insert(
                    "color".into(),
                    Value::from(ACCOUNT_COLORS[i % ACCOUNT_COLORS.len()].1),
                );
            }
            // Accounts configured before v1 were set up by hand and already used.
            if !a.get("signedIn").is_some_and(Value::is_boolean) {
                a.insert("signedIn".into(), Value::Bool(true));
            }
            if !a.get("imported").is_some_and(Value::is_boolean) {
                a.insert("imported".into(), Value::Bool(false));
            }
            Value::Object(a)
        })
        .collect();
    let claude_path = match map.get("claudePath").and_then(Value::as_str) {
        Some(p) if p != "claude" => p.to_string(),
        _ => String::new(),
    };
    let active = migrated
        .first()
        .and_then(|w| w["id"].as_str())
        .unwrap_or("ws-default")
        .to_string();
    let workspaces = if migrated.is_empty() {
        vec![serde_json::to_value(default_workspace()).unwrap()]
    } else {
        migrated
    };
    let settings = map
        .get("settings")
        .filter(|s| s.is_object())
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    serde_json::json!({
        "version": CONFIG_VERSION,
        "claudePath": claude_path,
        "accounts": accounts,
        "accountFolders": [],
        "workspaces": workspaces,
        "activeWorkspace": active,
        "recentFolders": [],
        "settings": settings,
    })
}

/// Repairs cross-references validation cannot express. Never fails.
pub fn sanitize_config(mut cfg: Config) -> Config {
    let folder_ids: Vec<String> = cfg.account_folders.iter().map(|f| f.id.clone()).collect();
    for a in &mut cfg.accounts {
        if a.folder_id
            .as_ref()
            .is_some_and(|f| !folder_ids.contains(f))
        {
            a.folder_id = None;
        }
    }
    let account_ids: Vec<String> = cfg.accounts.iter().map(|a| a.id.clone()).collect();
    let machine_ids: Vec<String> = cfg.machines.iter().map(|m| m.id.clone()).collect();
    let cli_of = |id: &Option<String>| {
        cfg.accounts
            .iter()
            .find(|a| Some(&a.id) == id.as_ref())
            .map_or(AgentCli::Claude, |a| a.cli)
    };
    // Chat-capable agent panes show as chats (#110): a saved terminal turns into one, once;
    // terminals made later stay terminals.
    let migrated = cfg.settings.chat_only_migrated;
    let chats: Vec<AgentCli> = AgentCli::ALL
        .iter()
        .copied()
        .filter(|cli| cfg.opens_chat(*cli))
        .collect();
    let to_chat = |p: &mut Pane, remote: bool, cli: AgentCli| {
        if !migrated && !remote && !p.shell && p.view == PaneView::Terminal && chats.contains(&cli)
        {
            p.view = PaneView::Chat;
        }
    };
    for w in &mut cfg.workspaces {
        if w.machine_id
            .as_ref()
            .is_some_and(|m| !machine_ids.contains(m))
        {
            w.machine_id = None;
        }
        let remote = w.machine_id.is_some();
        if w.account_id
            .as_ref()
            .is_some_and(|a| !account_ids.contains(a))
        {
            w.account_id = None;
        }
        for p in &mut w.panes {
            if p.account_id
                .as_ref()
                .is_some_and(|a| !account_ids.contains(a))
            {
                p.account_id = None;
            }
            let cli = cli_of(&p.account_id);
            to_chat(p, remote, cli);
        }
        for h in &mut w.history {
            let cli = cli_of(&h.pane.account_id);
            to_chat(&mut h.pane, remote, cli);
        }
    }
    if !cfg.workspaces.iter().any(|w| w.id == cfg.active_workspace) {
        cfg.active_workspace = cfg.workspaces[0].id.clone();
    }
    if cfg
        .settings
        .default_account_id
        .as_ref()
        .is_some_and(|a| !account_ids.contains(a))
    {
        cfg.settings.default_account_id = None;
    }
    cfg.settings.chat_only_migrated = true;
    crate::windows::repair(&mut cfg);
    cfg
}

/// Validates and repairs untrusted config input. Only files read from disk are migrated.
pub fn parse_config(raw: &Value, migrate: bool) -> Result<Config, String> {
    let v = if migrate {
        migrate_config(raw)
    } else {
        raw.clone()
    };
    parse_current(&v).map(sanitize_config)
}

/// A pane folder under `~/.beekumi/worktrees/` (`isWorktreeCwd`): a branch of its own.
pub fn is_worktree_cwd(cwd: &str) -> bool {
    beekumi_home::tail(&cwd.replace('\\', "/")).is_some_and(|t| t.starts_with("worktrees/"))
}

impl Workspace {
    /// Where the project's new chats start (`projectFolder`): its folder, else the folder of
    /// its newest open chat, else of its most recently closed one (worktrees never count).
    pub fn project_folder(&self) -> Option<String> {
        if !self.folder.is_empty() {
            return Some(self.folder.clone());
        }
        let usable = |p: &Pane| !p.shell && !p.cwd.is_empty() && !is_worktree_cwd(&p.cwd);
        if let Some(p) = self.panes.iter().rev().find(|p| usable(p)) {
            return Some(p.cwd.clone());
        }
        let mut closed: Vec<&ArchivedChat> = self.history.iter().collect();
        closed.sort_by_key(|h| std::cmp::Reverse(h.closed_at));
        closed
            .into_iter()
            .find(|h| usable(&h.pane))
            .map(|h| h.pane.cwd.clone())
    }
}

impl Config {
    /// The file's text: `JSON.stringify(config, null, 2) + '\n'`.
    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("config serializes");
        s.push('\n');
        s
    }

    pub fn active(&self) -> &Workspace {
        self.workspaces
            .iter()
            .find(|w| w.id == self.active_workspace)
            .unwrap_or(&self.workspaces[0])
    }

    pub fn account(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// Whether a new pane of `cli` is a chat. Cursor's chat is a choice (Settings → Agent
    /// CLIs), as it was never tried with a real account; a handoff to it opens one either way.
    pub fn opens_chat(&self, cli: AgentCli) -> bool {
        cli.spec().chat
            && (cli != AgentCli::Cursor || crate::prefs::flag(&self.settings.prefs, "cursorChat"))
    }

    /// Settings → Chat, "New chats open as": Beekumi's chat, else the CLI in a terminal.
    pub fn new_as_chat(&self) -> bool {
        crate::prefs::text(&self.settings.prefs, "newChatView") != "cli"
    }

    /// The PORT a pane on a Beekumi worktree gets (#168), from its saved folder.
    pub fn pane_port(&self, pane_id: &str, home: &std::path::Path) -> Option<u16> {
        let pane_id = pane_owner(pane_id);
        self.workspaces.iter().find_map(|w| {
            let p = w.panes.iter().find(|p| p.id == pane_id)?;
            w.worktree_port(&p.cwd, home)
        })
    }

    /// `moveWorkspace` (#179): the project moves to `index` (clamped) and the rest close up;
    /// an unknown id changes nothing. Its new place, or None when nothing moved.
    pub fn move_workspace(&mut self, id: &str, index: usize) -> Option<usize> {
        let from = self.workspaces.iter().position(|w| w.id == id)?;
        let to = index.min(self.workspaces.len() - 1);
        if to == from {
            return None;
        }
        let w = self.workspaces.remove(from);
        self.workspaces.insert(to, w);
        Some(to)
    }
}

impl Workspace {
    /// When the project was made (`createdAt`, ms); None for projects from before it was kept.
    pub fn created_at(&self) -> Option<i64> {
        self.extra
            .get("createdAt")
            .and_then(Value::as_i64)
            .filter(|n| *n >= 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn moving_a_workspace() {
        let mut c = default_config();
        for (i, id) in ["b", "c"].iter().enumerate() {
            c.workspaces.push(Workspace {
                id: id.to_string(),
                name: id.to_string(),
                extra: [("createdAt".to_string(), json!(i))].into_iter().collect(),
                ..default_workspace()
            });
        }
        let first = c.workspaces[0].id.clone();
        let ids = |c: &Config| {
            c.workspaces
                .iter()
                .map(|w| w.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(c.move_workspace("c", 0), Some(0));
        assert_eq!(ids(&c), ["c", first.as_str(), "b"]);
        assert_eq!(c.move_workspace("c", 99), Some(2));
        assert_eq!(ids(&c), [first.as_str(), "b", "c"]);
        assert_eq!(c.move_workspace("c", 2), None);
        assert_eq!(c.move_workspace("nope", 0), None);
        assert_eq!(c.workspaces[1].created_at(), Some(0));
        assert_eq!(c.workspaces[0].created_at(), None);
    }

    #[test]
    fn reads_worktree_setup_and_ports_and_keeps_races() {
        let mut raw = minimal();
        let ws = &mut raw["workspaces"][0];
        ws["worktreeSetup"] = json!({ "copy": [".env*", "../x", "a/*/b", "apps/web/.env.local"], "command": "bun install", "basePort": 4000 });
        ws["worktreePorts"] = json!([{ "dir": "~/.beekumi/worktrees/r/race-a-1", "port": 4001 }]);
        ws["panes"][0]["cwd"] = json!("~/.beekumi/worktrees/r/race-a-1");
        let race = json!({
            "id": "r1", "prompt": "fix it", "createdAt": 1,
            "base": { "cwd": "/home/u/r", "branch": "main", "sha": "abc1234" },
            "runners": [
                { "id": "a", "paneId": "p1", "accountId": "acc", "branch": "race/fix-1", "dir": "/w/1" },
                { "id": "b", "paneId": "p2", "accountId": "acc", "model": "bad model", "branch": "race/fix-2", "dir": "/w/2" }
            ]
        });
        ws["races"] = json!([race, { "id": "r2" }]);
        let c = parse_config(&raw, false).unwrap();
        let w = &c.workspaces[0];
        assert_eq!(w.worktree_setup.copy, [".env*", "apps/web/.env.local"]);
        assert_eq!(w.worktree_setup.command.as_deref(), Some("bun install"));
        assert_eq!(w.worktree_setup.base_port, 4000);
        let home = std::path::Path::new(if cfg!(windows) {
            r"C:\Users\u"
        } else {
            "/home/u"
        });
        assert_eq!(c.pane_port("p1", home), Some(4001));
        // A side chat and a drawer shell run with their chat's PORT.
        assert_eq!(c.pane_port("p1-side", home), Some(4001));
        assert_eq!(c.pane_port("p1-drawer", home), Some(4001));
        assert_eq!(c.pane_port("nope", home), None);
        // Valid races are kept (defaults filled in), broken ones dropped.
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        let races = out["workspaces"][0]["races"].as_array().unwrap();
        assert_eq!(races.len(), 1);
        assert_eq!(races[0]["id"], json!("r1"));
        assert_eq!(races[0]["keptId"], Value::Null);
        assert_eq!(races[0]["runners"][0]["model"], Value::Null);
        assert_eq!(races[0]["runners"][1]["model"], Value::Null);
        assert_eq!(
            out["workspaces"][0]["worktreeSetup"]["basePort"],
            json!(4000)
        );
        // Missing or bad: the defaults. A project without races still has `races: []`: the
        // renderer reads it on start (2.8.0 showed a black window without it).
        let c = parse_config(&minimal(), false).unwrap();
        assert_eq!(c.workspaces[0].worktree_setup, WorktreeSetup::default());
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(out["workspaces"][0]["races"], json!([]));
        let mut raw = minimal();
        raw["workspaces"][0]["races"] = json!([1, 2, 3, 4, 5]);
        let c = parse_config(&raw, false).unwrap();
        assert!(c.workspaces[0].races.is_empty());
        let mut raw = minimal();
        raw["workspaces"][0]["worktreeSetup"] = json!({ "basePort": 70000 });
        raw["workspaces"][0]["worktreePorts"] = json!([{ "dir": "x", "port": 0 }]);
        let c = parse_config(&raw, false).unwrap();
        assert_eq!(c.workspaces[0].worktree_setup, WorktreeSetup::default());
        assert!(c.workspaces[0].worktree_ports.is_empty());
        assert!(valid_copy_pattern(".env*") && !valid_copy_pattern(".git/config"));
        assert!(!valid_copy_pattern("/etc/passwd") && !valid_copy_pattern("a//b"));
    }

    #[test]
    fn cursor_opens_as_a_chat_only_when_asked() {
        let mut c = parse_config(&minimal(), false).unwrap();
        assert!(c.opens_chat(AgentCli::Claude) && c.opens_chat(AgentCli::Gemini));
        assert!(!c.opens_chat(AgentCli::Cursor));
        // Unset, the file is as an older version wrote it.
        assert!(!c.to_json().contains("cursorChat"));
        c.settings.prefs.insert("cursorChat".into(), json!(true));
        let raw: Value = serde_json::from_str(&c.to_json()).unwrap();
        let back = parse_config(&raw, false).unwrap();
        assert!(back.opens_chat(AgentCli::Cursor));
    }

    #[test]
    fn a_file_and_a_diff_in_a_tab_round_trip() {
        let mut raw = minimal();
        let pane = &mut raw["workspaces"][0]["panes"][0];
        (pane["view"], pane["file"]) = (json!("file"), json!("/code/a b.rs"));
        let c = parse_config(&raw, false).unwrap();
        let p = &c.workspaces[0].panes[0];
        assert_eq!(
            (p.view, p.file.as_deref()),
            (PaneView::File, Some("/code/a b.rs"))
        );
        assert!(p.view.is_doc() && !p.view.runs());
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(parse_config(&out, false).unwrap().workspaces, c.workspaces);

        raw["workspaces"][0]["panes"][0]["view"] = json!("diff");
        raw["workspaces"][0]["panes"][0]["file"] = json!(7);
        let c = parse_config(&raw, false).unwrap();
        let p = &c.workspaces[0].panes[0];
        assert_eq!((p.view, &p.file), (PaneView::Diff, &None));
        // Other panes are written as before: older versions read this config too.
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert!(out["workspaces"][0]["panes"][0].get("file").is_none());
    }

    #[test]
    fn settled_and_snoozed_chats_round_trip() {
        let mut raw = minimal();
        let ws = &mut raw["workspaces"][0];
        ws["panes"][0]["settled"] = json!(true);
        ws["panes"][0]["snoozeUntil"] = json!("2026-12-10T02:00:00.000Z");
        ws["history"] = json!([
            { "pane": { "id": "p0", "accountId": "a1", "cwd": "~", "settled": 1, "snoozeUntil": "tomorrow" }, "closedAt": 1 },
            { "pane": { "id": "p9", "accountId": "a1", "cwd": "~", "snoozeUntil": "2026-12-10T02:00:00Z" }, "closedAt": 2 }
        ]);
        let c = parse_config(&raw, false).unwrap();
        let w = &c.workspaces[0];
        assert!(w.panes[0].settled);
        assert_eq!(
            w.panes[0].snooze_until.as_deref(),
            Some("2026-12-10T02:00:00.000Z")
        );
        // Bad values fall back, as `.catch()` does: not settled, not snoozed.
        assert!(!w.history[0].pane.settled);
        assert_eq!(w.history[0].pane.snooze_until, None);
        // Only `toISOString`'s exact form is a wake time.
        assert_eq!(w.history[1].pane.snooze_until, None);
        // Saved and read again: the same.
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(out["workspaces"][0]["panes"][0]["settled"], json!(true));
        assert_eq!(
            out["workspaces"][0]["panes"][0]["snoozeUntil"],
            json!("2026-12-10T02:00:00.000Z")
        );
        let again = parse_config(&out, false).unwrap();
        assert_eq!(again.workspaces[0], c.workspaces[0]);

        // Missing: always written out, `false` and `null`, for the renderer.
        let c = parse_config(&minimal(), false).unwrap();
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(out["workspaces"][0]["panes"][0]["settled"], json!(false));
        assert_eq!(out["workspaces"][0]["panes"][0]["snoozeUntil"], Value::Null);
        assert!(is_snooze_until("2026-12-10T02:00:00.000Z"));
        assert!(!is_snooze_until("2026-12-10T02:00:00.000+07:00"));
        assert!(!is_snooze_until("2026-12-10 02:00:00.000Z"));
    }

    #[test]
    fn a_chats_last_turn_time_round_trips_and_old_configs_get_null() {
        let mut raw = minimal();
        raw["workspaces"][0]["panes"][0]["lastTurnAt"] = json!(1_765_000_000_000_i64);
        raw["workspaces"][0]["history"] = json!([
            { "pane": { "id": "p0", "accountId": "a1", "cwd": "~", "lastTurnAt": -5 }, "closedAt": 1 },
            { "pane": { "id": "p9", "accountId": "a1", "cwd": "~", "lastTurnAt": 1.5 }, "closedAt": 2 },
            { "pane": { "id": "p8", "accountId": "a1", "cwd": "~", "lastTurnAt": "yesterday" }, "closedAt": 3 }
        ]);
        let c = parse_config(&raw, false).unwrap();
        let w = &c.workspaces[0];
        assert_eq!(w.panes[0].last_turn_at, Some(1_765_000_000_000));
        // Bad values fall back to null, as `.catch(null)` does.
        assert!(w.history.iter().all(|h| h.pane.last_turn_at.is_none()));
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(
            out["workspaces"][0]["panes"][0]["lastTurnAt"],
            json!(1_765_000_000_000_i64)
        );
        assert_eq!(
            parse_config(&out, false).unwrap().workspaces[0],
            c.workspaces[0]
        );
        // Missing (a config from before): always written out as null, for the renderer.
        let c = parse_config(&minimal(), false).unwrap();
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(out["workspaces"][0]["panes"][0]["lastTurnAt"], Value::Null);
        assert!(out["workspaces"][0]["panes"][0]
            .as_object()
            .unwrap()
            .contains_key("lastTurnAt"));
    }

    #[test]
    fn pinned_chats_and_project_actions_round_trip() {
        let mut raw = minimal();
        let ws = &mut raw["workspaces"][0];
        ws["panes"][0]["pinned"] = json!(true);
        ws["history"] = json!([{ "pane": { "id": "p0", "accountId": "a1", "cwd": "~", "pinned": "yes" }, "closedAt": 1 }]);
        ws["actions"] = json!([
            { "id": "act1", "name": "  Dev server ", "command": " bun run dev ", "icon": "material:play" },
            { "id": "bad id", "name": "x", "command": "y" },
            { "id": "act2", "name": "", "command": "y" },
            { "id": "act3", "name": "Test", "command": "bun run test" }
        ]);
        let c = parse_config(&raw, false).unwrap();
        let w = &c.workspaces[0];
        assert!(w.panes[0].pinned);
        // A bad value falls back to unpinned, as `.catch(false)` does.
        assert!(!w.history[0].pane.pinned);
        assert_eq!(w.actions.len(), 2);
        assert_eq!(w.actions[0].name, "Dev server");
        assert_eq!(w.actions[0].command, "bun run dev");
        assert_eq!(w.actions[0].icon, "material:play");
        assert_eq!(w.actions[1].icon, "");
        // Saved and read again: the same.
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(out["workspaces"][0]["panes"][0]["pinned"], json!(true));
        assert_eq!(
            out["workspaces"][0]["actions"][0],
            json!({ "id": "act1", "name": "Dev server", "command": "bun run dev", "icon": "material:play" })
        );
        let again = parse_config(&out, false).unwrap();
        assert_eq!(again.workspaces[0], c.workspaces[0]);

        // Missing: unpinned and `actions: []`, always sent to the renderer.
        let c = parse_config(&minimal(), false).unwrap();
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(out["workspaces"][0]["panes"][0]["pinned"], json!(false));
        assert_eq!(out["workspaces"][0]["actions"], json!([]));
        assert_eq!(
            serde_json::to_value(default_workspace()).unwrap()["actions"],
            json!([])
        );
        // Over the limit: none, like `.max().catch([])`.
        let mut raw = minimal();
        raw["workspaces"][0]["actions"] = Value::Array(
            (0..21)
                .map(|i| json!({ "id": format!("a{i}"), "name": "n", "command": "c" }))
                .collect(),
        );
        assert!(parse_config(&raw, false).unwrap().workspaces[0]
            .actions
            .is_empty());
    }

    fn minimal() -> Value {
        json!({
            "version": 1,
            "accounts": [{ "id": "a1", "name": "Work", "configDir": "~/.beekumi/accounts/a1", "color": "#7c5cff" }],
            "workspaces": [{ "id": "ws1", "name": "proj", "panes": [{ "id": "p1", "accountId": "a1", "cwd": "~" }], "layout": { "type": "pane", "paneId": "p1" } }],
            "activeWorkspace": "ws1"
        })
    }

    #[test]
    fn qwen_survives_what_2_19_0_saves() {
        let mut v = minimal();
        v["accounts"][0]["cli"] = json!("qwen");
        v["settings"] = json!({ "cliPaths": { "qwen": "/opt/qwen", "codex": "/opt/codex" } });
        let c = parse_config(&v, true).unwrap();
        let mut saved: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(saved["accounts"][0]["cli"], "qwen");
        assert_eq!(saved["accounts"][0]["provider"], "qwen");
        assert_eq!(
            saved["settings"]["cliPaths"],
            json!({ "codex": "/opt/codex" })
        );
        assert_eq!(saved["settings"]["qwenCliPath"], "/opt/qwen");

        // 2.19.0 doesn't know qwen: it writes claude and keeps the keys it doesn't know.
        saved["accounts"][0]["cli"] = json!("claude");
        let back = parse_config(&saved, true).unwrap();
        assert_eq!(back.accounts[0].cli, AgentCli::Qwen);
        assert!(back.accounts[0].extra.is_empty());
        assert!(back.settings.extra.is_empty());
        let qwen = (AgentCli::Qwen, "/opt/qwen".to_string());
        assert!(back.settings.cli_paths.contains(&qwen));
    }

    #[test]
    fn a_provider_picked_later_does_not_flip_back_to_qwen() {
        let mut v = minimal();
        v["accounts"][0]["cli"] = json!("claude");
        v["accounts"][0]["provider"] = json!("qwen");
        // In the app: the account becomes claude, and stays so.
        let mut c = parse_config(&v, true).unwrap();
        assert_eq!(c.accounts[0].cli, AgentCli::Qwen);
        c.accounts[0].cli = AgentCli::Claude;
        let saved: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert!(saved["accounts"][0].get("provider").is_none());
        let back = parse_config(&saved, true).unwrap();
        assert_eq!(back.accounts[0].cli, AgentCli::Claude);
        // In an older app: another CLI than the claude it writes on its own.
        v["accounts"][0]["cli"] = json!("codex");
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.accounts[0].cli, AgentCli::Codex);
        assert!(c.accounts[0].extra.is_empty());
    }

    #[test]
    fn other_providers_are_written_as_before_and_unknown_entries_drop_alone() {
        let mut v = minimal();
        v["accounts"][0]["provider"] = json!("codex");
        v["settings"] = json!({ "cliPaths": { "someday": "/x", "codex": "/opt/codex" } });
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.accounts[0].cli, AgentCli::Claude);
        let codex = (AgentCli::Codex, "/opt/codex".to_string());
        assert_eq!(c.settings.cli_paths, vec![codex]);
        let saved: Value = serde_json::from_str(&c.to_json()).unwrap();
        // Only qwen's `provider` means anything: another is an unknown key, kept.
        assert_eq!(saved["accounts"][0]["provider"], "codex");
        // Byte for byte: the keys sit where they did.
        let text = c.to_json();
        assert!(text.contains("\"cli\": \"claude\",\n      \"configDir\""));
        assert!(text.contains(
            "\"cliPaths\": {\n      \"codex\": \"/opt/codex\"\n    },\n    \"shortcuts\""
        ));
        assert!(saved["settings"].get("qwenCliPath").is_none());
        v["accounts"][0].as_object_mut().unwrap().remove("provider");
        let plain = parse_config(&v, true).unwrap().to_json();
        assert!(!plain.contains("\"provider\""));
    }

    #[test]
    fn model_ids_with_a_provider_pass() {
        assert!(is_chat_model("openai/gpt-4o-mini"));
        assert!(is_chat_model("z-ai/glm-4.5-air:free"));
        for no in [
            "-m", "/etc", ":x", "a b", "a&b", "a|b", "a<b", "a>b", "a^b", "a%b", "a\"b",
        ] {
            assert!(!is_chat_model(no), "{no}");
        }
    }

    #[test]
    fn shortcut_keys_round_trip_and_old_maps_still_load() {
        // Before `when`: a plain id → chord map.
        let mut raw = minimal();
        raw["settings"] =
            json!({ "shortcuts": { "palette": "mod+alt+KeyK", "newPane": "mod+shift+KeyT" } });
        let c = parse_config(&raw, false).unwrap();
        assert_eq!(c.settings.shortcuts.len(), 2);
        for (id, chord) in [
            (ShortcutId::Palette, "mod+alt+KeyK"),
            (ShortcutId::NewPane, "mod+shift+KeyT"),
        ] {
            assert!(c
                .settings
                .shortcuts
                .contains(&(id, ShortcutSetting::Chord(chord.into()))));
        }

        // Now: `{ chord, when }` beside plain chords; a bad entry or unknown id drops alone.
        let mut raw = minimal();
        raw["settings"] = json!({ "shortcuts": {
            "find": { "chord": "mod+KeyG", "when": "notTerminal" },
            "stash": { "chord": null, "when": "chat" },
            "focusNext": "F6",
            "drawer": "ctrl+Backquote",
            "palette": { "chord": "mod+KeyG" },
            "diff": { "chord": "mod+shift+KeyD", "when": "somewhere" },
            "reply": "mod+shift+Key R",
            "newPane": 7,
            "fromTheFuture": "mod+shift+KeyK"
        } });
        let c = parse_config(&raw, false).unwrap();
        let got = |id: ShortcutId| {
            c.settings
                .shortcuts
                .iter()
                .find(|(k, _)| *k == id)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(c.settings.shortcuts.len(), 4);
        assert_eq!(
            got(ShortcutId::Find),
            Some(ShortcutSetting::Entry {
                chord: Some("mod+KeyG".into()),
                when: ShortcutWhen::NotTerminal
            })
        );
        assert_eq!(
            got(ShortcutId::Stash),
            Some(ShortcutSetting::Entry {
                chord: None,
                when: ShortcutWhen::Chat
            })
        );
        assert_eq!(
            got(ShortcutId::FocusNext),
            Some(ShortcutSetting::Chord("F6".into()))
        );
        assert_eq!(
            got(ShortcutId::Drawer),
            Some(ShortcutSetting::Chord("ctrl+Backquote".into()))
        );

        // Written out as the renderer reads it, and read again the same.
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        let keys = &out["settings"]["shortcuts"];
        assert_eq!(
            keys["find"],
            json!({ "chord": "mod+KeyG", "when": "notTerminal" })
        );
        assert_eq!(keys["stash"], json!({ "chord": null, "when": "chat" }));
        assert_eq!(keys["focusNext"], json!("F6"));
        let again = parse_config(&out, false).unwrap();
        assert_eq!(again.settings.shortcuts, c.settings.shortcuts);

        // Not a map at all: none, the rest of the config still loads.
        let mut raw = minimal();
        raw["settings"] = json!({ "shortcuts": ["mod+KeyK"], "fontSize": 14 });
        let c = parse_config(&raw, false).unwrap();
        assert!(c.settings.shortcuts.is_empty());
        assert_eq!(c.settings.font_size, 14);
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(out["settings"]["shortcuts"], json!({}));

        assert!(is_shortcut("mod+shift+alt+KeyN") && is_shortcut("ctrl+Backquote"));
        assert!(is_shortcut("shift+F6") && is_shortcut("F6"));
        assert!(
            !is_shortcut("mod+") && !is_shortcut("alt+shift+KeyK") && !is_shortcut("meta+KeyK")
        );
    }

    #[test]
    fn defaults_fill_in() {
        let c = parse_config(&minimal(), true).unwrap();
        assert_eq!(c.settings.font_size, 13);
        assert_eq!(c.accounts[0].cli, AgentCli::Claude);
        let p = &c.workspaces[0].panes[0];
        assert!(p.resume && !p.shell);
        // A saved terminal of a chat-capable CLI turns into a chat once (#110).
        assert_eq!(p.view, PaneView::Chat);
        assert!(c.settings.chat_only_migrated);
    }

    #[test]
    fn a_chats_drawer_round_trips_and_a_bad_one_falls_back() {
        let mut v = minimal();
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.workspaces[0].panes[0].drawer, None);
        // Emitted even when never opened: the renderer reads `drawer`, never undefined.
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(out["workspaces"][0]["panes"][0]["drawer"], Value::Null);

        v["workspaces"][0]["panes"][0]["drawer"] = json!({ "open": true, "height": 320 });
        let c = parse_config(&v, true).unwrap();
        assert_eq!(
            c.workspaces[0].panes[0].drawer,
            Some(PaneDrawer {
                open: true,
                height: 320
            })
        );
        let out: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(
            out["workspaces"][0]["panes"][0]["drawer"],
            json!({ "open": true, "height": 320 })
        );
        let again = parse_config(&out, true).unwrap();
        assert_eq!(
            again.workspaces[0].panes[0].drawer,
            c.workspaces[0].panes[0].drawer
        );

        for bad in [
            json!({ "open": true, "height": 20 }),
            json!({ "open": 1, "height": 300 }),
            json!("x"),
        ] {
            v["workspaces"][0]["panes"][0]["drawer"] = bad;
            assert_eq!(
                parse_config(&v, true).unwrap().workspaces[0].panes[0].drawer,
                None
            );
        }
        assert_eq!(drawer_owner("p1-drawer"), "p1");
        assert_eq!(drawer_owner("p1"), "p1");
        assert_eq!(pane_owner("p1-side"), "p1");
        assert_eq!(pane_owner("p1-drawer"), "p1");
        assert_eq!(pane_owner("p1"), "p1");
        assert_eq!(drawer_owner("p1-side"), "p1-side");
        assert_eq!(drawer_pane_id("p1"), "p1-drawer");
        let long = "x".repeat(70);
        assert_eq!(drawer_pane_id(&long).len(), 64);
        assert_eq!(drawer_owner(&drawer_pane_id("p1")), "p1");
    }

    #[test]
    fn catch_fields_fall_back() {
        let mut v = minimal();
        v["settings"] = json!({ "uiZoom": 9, "sidebarWidth": 5, "autoSwitchMode": "nope", "cliPaths": { "bogus": "x" } });
        v["workspaces"][0]["panes"][0]["model"] = json!("bad model!");
        v["workspaces"][0]["color"] = json!("red");
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.settings.ui_zoom, 1.0);
        assert_eq!(c.settings.sidebar_width, SIDEBAR_WIDTH_DEFAULT);
        assert_eq!(c.settings.auto_switch_mode, AutoSwitchMode::Ask);
        assert!(c.settings.cli_paths.is_empty());
        assert_eq!(c.workspaces[0].panes[0].model, None);
        assert_eq!(c.workspaces[0].color, "");
    }

    #[test]
    fn full_access_is_never_the_default_mode() {
        let mut v = minimal();
        v["settings"] = json!({ "chatMode": "bypassPermissions" });
        assert_eq!(parse_config(&v, true).unwrap().settings.chat_mode, None);
        v["settings"] = json!({ "chatMode": "plan" });
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.settings.chat_mode, Some(ChatMode::Plan));
    }

    #[test]
    fn strict_fields_reject_the_file() {
        let mut v = minimal();
        v["settings"] = json!({ "fontSize": 99 });
        assert!(parse_config(&v, true).is_err());
        let mut v = minimal();
        v["workspaces"] = json!([]);
        assert!(parse_config(&v, true).is_err());
        let mut v = minimal();
        v["accounts"][0]["id"] = json!("has space");
        assert!(parse_config(&v, true).is_err());
        let mut v = minimal();
        v["version"] = json!(2);
        assert!(parse_config(&v, true).is_err());
    }

    #[test]
    fn sanitize_repairs_references() {
        let mut v = minimal();
        v["workspaces"][0]["panes"][0]["accountId"] = json!("gone");
        v["activeWorkspace"] = json!("missing");
        v["settings"] = json!({ "defaultAccountId": "gone", "chatOnlyMigrated": true });
        v["accounts"][0]["folderId"] = json!("nofolder");
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.workspaces[0].panes[0].account_id, None);
        assert_eq!(c.workspaces[0].panes[0].view, PaneView::Terminal);
        assert_eq!(c.active_workspace, "ws1");
        assert_eq!(c.settings.default_account_id, None);
        assert_eq!(c.accounts[0].folder_id, None);
    }

    #[test]
    fn auto_switch_migration() {
        let s = parse_settings(&json!({ "autoSwitchAtLimit": false })).unwrap();
        assert_eq!(s.auto_switch_mode, AutoSwitchMode::Off);
        assert!(s.extra.is_empty());
        let s = parse_settings(&json!({ "autoSwitchAtLimit": true })).unwrap();
        assert_eq!(s.auto_switch_mode, AutoSwitchMode::Ask);
    }

    #[test]
    fn v0_files_are_migrated() {
        let v0 = json!({
            "claudePath": "claude",
            "accounts": [{ "id": "a", "name": "A", "configDir": "~/a" }],
            "workspaces": [{ "id": "w", "panes": [{ "id": "p", "cwd": "/home/u/proj" }], "layout": { "x": 1 } }]
        });
        let c = parse_config(&v0, true).unwrap();
        assert_eq!(c.claude_path, "");
        assert!(c.accounts[0].signed_in);
        assert_eq!(c.accounts[0].color, "#7c5cff");
        assert_eq!(c.workspaces[0].name, "workspace 1");
        assert_eq!(c.workspaces[0].panes[0].title, "proj");
        assert_eq!(c.workspaces[0].layout, None);
    }

    #[test]
    fn unknown_keys_survive_and_order_is_schema_order() {
        let mut v = minimal();
        v["futureField"] = json!({ "a": 1 });
        v["settings"] = json!({ "newSetting": true, "uiZoom": 1.25 });
        let c = parse_config(&v, true).unwrap();
        let text = c.to_json();
        let back: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back["futureField"], json!({ "a": 1 }));
        assert_eq!(back["settings"]["newSetting"], json!(true));
        assert!(
            text.starts_with("{\n  \"version\": 1,\n  \"claudePath\": \"\",\n  \"accounts\": [")
        );
        assert!(text.contains("\"uiZoom\": 1.25"));
        // Whole numbers are written as JavaScript writes them.
        assert!(parse_config(&minimal(), true)
            .unwrap()
            .to_json()
            .contains("\"uiZoom\": 1,"));
        // Round trip is stable.
        assert_eq!(parse_config(&back, false).unwrap(), c);
    }

    #[test]
    fn saved_prompts_round_trip_and_never_reject_the_file() {
        let mut v = minimal();
        assert!(parse_config(&v, true)
            .unwrap()
            .settings
            .saved_prompts
            .is_empty());
        v["settings"] = json!({ "savedPrompts": [
            { "id": "s-1", "name": "Review", "kind": "prompt", "text": "Look at {{branch}}" },
            { "id": "s-2" },
        ] });
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.settings.saved_prompts.len(), 1);
        let back: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(
            back["settings"]["savedPrompts"][0]["text"],
            "Look at {{branch}}"
        );
        assert_eq!(parse_config(&back, false).unwrap(), c);
        v["settings"] = json!({ "savedPrompts": "no" });
        assert!(parse_config(&v, true).is_ok());
    }

    #[test]
    fn a_linked_issue_is_optional_and_a_bad_one_drops_alone() {
        let mut v = minimal();
        let old = parse_config(&v, true).unwrap();
        assert_eq!(old.workspaces[0].panes[0].task, None);
        assert!(!old.to_json().contains("taskScopes") && !old.to_json().contains("\"task\""));
        let link = json!({ "source": "linear", "key": "ENG-1", "title": "T", "url": "https://linear.app/x/issue/ENG-1" });
        v["workspaces"][0]["panes"][0]["task"] = link.clone();
        v["workspaces"][0]["taskScopes"] =
            json!([{ "source": "linear", "id": "t1", "name": "Engineering" }]);
        let c = parse_config(&v, true).unwrap();
        let back: Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(back["workspaces"][0]["panes"][0]["task"], link);
        assert_eq!(back["workspaces"][0]["taskScopes"][0]["id"], "t1");
        v["workspaces"][0]["panes"][0]["task"] = json!("odd");
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.workspaces[0].panes[0].task, None);
    }

    #[test]
    fn bad_schedule_drops_alone() {
        let mut v = minimal();
        v["schedules"] = json!([
            { "id": "s1", "wsId": "ws1", "accountId": "a1", "prompt": "  hi  ", "when": { "kind": "weekly", "days": [1, 3], "time": "09:30" } },
            { "id": "s2", "wsId": "ws1", "accountId": "a1", "prompt": "x", "when": { "kind": "weekly", "days": [], "time": "09:30" } }
        ]);
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.schedules.len(), 1);
        assert_eq!(c.schedules[0].prompt, "hi");
        assert_eq!(c.schedules[0].target, ScheduleTarget::New);
    }

    #[test]
    fn event_jobs_sit_under_a_key_2_19_keeps_and_doesnt_run() {
        let mut v = minimal();
        v["schedules"] = json!([
            { "id": "s1", "wsId": "ws1", "accountId": "a1", "prompt": "hi", "when": { "kind": "weekly", "days": [1], "time": "09:30" } }
        ]);
        let plain = parse_config(&v, true).unwrap();
        // Nothing new in a config without such a job.
        assert!(!plain.to_json().contains(EVENT_JOBS_KEY));
        v[EVENT_JOBS_KEY] = json!([
            { "id": "s2", "wsId": "ws1", "accountId": "a1", "prompt": "look", "when": { "kind": "event", "on": "pullRequest", "repo": "o/r" },
              "runs": [{ "at": 5, "result": "done", "paneId": null, "note": "", "startedBy": "#12 Fix" }] },
            { "id": "s3", "wsId": "ws1", "accountId": "a1", "prompt": "x", "when": { "kind": "event", "on": "moon" } }
        ]);
        let c = parse_config(&v, true).unwrap();
        assert_eq!(c.schedules.len(), 2);
        assert_eq!(c.schedules[1].runs[0].started_by, "#12 Fix");
        let back: Value = serde_json::from_str(&c.to_json()).unwrap();
        // What 2.19 reads holds only kinds it knows.
        assert_eq!(back["schedules"].as_array().unwrap().len(), 1);
        assert_eq!(back["schedules"][0]["when"]["kind"], "weekly");
        assert_eq!(back[EVENT_JOBS_KEY][0]["when"]["on"], "pullRequest");
        assert_eq!(parse_config(&back, false).unwrap(), c);
    }

    #[test]
    fn layout_rules() {
        let mut v = minimal();
        v["workspaces"][0]["layout"] = json!({ "type": "split", "dir": "row", "sizes": [50, 50], "children": [{ "type": "pane", "paneId": "p1" }, { "type": "empty", "slotId": "s" }] });
        let c = parse_config(&v, true).unwrap();
        assert!(c.to_json().contains("\"sizes\": [\n"));
        v["workspaces"][0]["layout"]["sizes"] = json!([100]);
        assert!(parse_config(&v, true).is_err());
    }
}

//! A chat pane (`ChatView.tsx`, ADR 0002): the conversation drawn from the `wraithgrid-chat`
//! thread, a composer, and the agent CLI running headless behind it. The saved view in
//! `<userData>/chats/<paneId>.json` is the Electron app's, so existing chats open as they were.

use crate::tokens::cpx;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wraithgrid_i18n::t;

/// How long a new row counts as arriving (its rise, 220ms, plus a frame or two).
const FRESH: Duration = Duration::from_millis(300);

/// The message box is this much wider than the messages over it.
const BOX_OVER: f32 = 24.;
/// Between two rows of the conversation; an answer's own buttons fit in it.
const ROW_GAP: f32 = 12.;
pub(super) const TOOLS_H: f32 = 16.;

use crate::a11y::A11y as _;
pub use bots::Attached;
use gpui_kit::component::input::{self, InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::{TextViewMotion, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::files::{rank_paths, system_git, FileLister};
use wraithgrid_chat::slash::{
    build_slash_items, file_item, file_query, leading_command, mention_query, rank_slash,
    rank_with_saved, slash_query, split_mentions, SlashGroup, SlashItem, SLASH_LIMIT,
};
use wraithgrid_chat::views::load_view;
use wraithgrid_chat::{
    chat_adapter_for, now_ms, ApprovalDecision, ArgsOptions, ChatEvent, ChatItem, ChatLaunch,
    ChatSession, ChatStatus, ChatThread, ItemLevel,
};
use wraithgrid_chat::{ChatImage, ChatImageType, ChatMode, ChatModel};

/// The image kinds a message takes, from GPUI's.
fn image_type(f: ImageFormat) -> Option<ChatImageType> {
    Some(match f {
        ImageFormat::Png => ChatImageType::Png,
        ImageFormat::Jpeg => ChatImageType::Jpeg,
        ImageFormat::Gif => ChatImageType::Gif,
        ImageFormat::Webp => ChatImageType::Webp,
        _ => return None,
    })
}

mod accounts;
mod announce;
mod attachments;
mod bots;
mod box_fold;
pub(crate) mod cards;
mod cli;
pub(crate) use cards::step_verb;
pub(crate) use ic::tool_icon;
pub(crate) use steps::in_running_turn;
mod denied;
mod drafts;
mod export;
mod extras;
mod file_links;
pub(crate) use file_links::{file_page, mention_of};
mod files;
mod find;
mod first;
mod fork;
mod glide;
mod hosted;
pub(crate) mod ic;
mod jump;
mod memory;
mod moved;
mod pickers;
mod place;
mod plan;
pub mod plugins;
pub mod prefs;
mod quotes;
mod rewind;
pub mod saved;
mod script;
mod sent;
mod side;
mod steps;
mod stopping;
mod stream;
mod team;
mod timeline;
mod transcript;
mod voice;
mod waiting;
mod web;
pub(crate) mod working;
pub use accounts::{clock_text, AccountChoice};
pub use drafts::delete_draft;
pub use export::Kind as ExportKind;

pub use extras::Queued;
pub use first::{chat_slug, FirstChat, FirstCtx, LimitSay};
pub use fork::{
    fork_divider, fork_items, fork_title, has_message, seed as fork_seed, settle_approvals,
    with_seed_field, FORK_SEED_HEADER,
};
pub use rewind::{forget as forget_checkpoints, prune as prune_checkpoints};
pub use voice::VoicePrefs;

const SAVE_DELAY: Duration = Duration::from_millis(800);

/// Everything needed to start the pane's CLI, resolved by the window.
#[derive(Clone)]
pub struct ChatSetup {
    /// Where the chat's CLI runs (ADR 0006).
    pub host: Arc<wraithgrid_core::host::client::PaneHost>,
    pub cli: String,
    pub cwd: PathBuf,
    pub env: std::collections::BTreeMap<String, String>,
    pub config_dir: Option<PathBuf>,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<wraithgrid_chat::ChatMode>,
    /// The pane's workspace id: the attach chooser opens where it last did in it (#206).
    pub workspace: String,
    /// The folder whose project memory the chat starts with (the project's when the chat runs
    /// in it or one of its worktrees, `memory::memory_folder_for`).
    pub memory_folder: String,
}

pub enum ChatViewEvent {
    /// A message was sent: the pane has a conversation (and a title, from the first one).
    Submitted {
        text: String,
    },
    /// The CLI named its conversation: resumed on the next start.
    SessionId(String),
    Status(ChatStatus),
    /// The chat's model, effort or mode changed: saved on the pane for its next start.
    Choices {
        model: Option<String>,
        effort: Option<String>,
        mode: Option<ChatMode>,
    },
    /// `/usage`.
    OpenUsage,
    /// A plugin's command (#290): it runs there, nothing goes to the CLI.
    Plugin {
        plugin: String,
        command: String,
    },
    /// A Settings page by its id (`chat`: a microphone error's Settings button).
    OpenSettings(&'static str),
    /// Limits and turn costs for usage.json, in the usage crate's terms.
    Usage(wraithgrid_usage::store::UsageEvent),
    /// A turn ended (`error` set when it failed): the window decides on switching at the limit.
    TurnEnded {
        error: Option<String>,
    },
    /// "Send later" (#77): queue the text for this chat.
    Queue {
        text: String,
        when: wraithgrid_schedule::SendLater,
    },
    /// A queued message: cancelled, or sent now (job id).
    CancelQueued(String),
    SendQueuedNow(String),
    /// The account chip: carry the chat on as this account.
    ContinueAs(String),
    /// The account chip picked an account that is not signed in.
    SignIn(String),
    /// "Report this" on "The agent stopped.": Send feedback as a Bug, with the exit message.
    Report {
        title: String,
        log: String,
    },
    /// The first screen (`FirstScreen.tsx`): move this new chat to a folder (`chatMove`), pick
    /// one, clone a repository as a new project, reopen an earlier chat (project, pane), show
    /// a project's chats or another chat, or send the first message in a worktree of its own.
    MoveTo(String),
    ChooseFolder,
    CloneRepo,
    Reopen(String, String),
    OpenProject(String),
    Reveal(String),
    SendInWorktree(String),
    /// "<CLI> did not start" → "Choose its path…": Settings → Agent CLIs (#237).
    ChooseCliPath,
    /// Fork this chat from a reply (None: from its end) into a new chat (`forkChat`).
    Fork(Option<String>),
    /// Read this answer aloud, or stop it (`<pane>:<item>`, its markdown).
    ReadAloud(String, String),
    /// Its side chat opened (the Running page lists it).
    SideOpened,
    /// Rewound to an earlier message: the pane starts a new session (no conversation to resume).
    Rewound,
    /// "Race this prompt" with what is in the box.
    Race(String),
    /// A saved prompt or command picked, or text to save as one (`saved.rs`, #279).
    Saved(saved::SavedAsk),
    /// "Start fresh with memory": a new chat in this chat's folder and account (after what
    /// this one learned was saved).
    StartFresh,
    /// A finished turn's "View diff" or one of its files (`TurnFiles`): the Changes panel on
    /// this chat's Last turn (`openDiffSource(paneId, 'turn')`).
    ShowTurnChanges,
    /// A file named in the chat (a link, a tool card, a turn's file): the Files tab, at its
    /// line, else where `near` (what an edit wrote) is.
    OpenFile {
        target: wraithgrid_files::link::Target,
        near: Option<String>,
    },
}

/// The `/`, `$` or `@` menu over the composer (`SlashMenu`): its items, the sigil that opened
/// it, what was typed after it, and where the word it completes starts.
struct Menu {
    items: Vec<SlashItem>,
    selected: usize,
    sigil: char,
    query: String,
    start: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Model,
    Effort,
    Mode,
}

/// Why the CLI isn't running (`chat-bar err`): it could not start, or it stopped.
struct Stopped {
    message: Option<String>,
    spawn_error: bool,
}

/// claude's own aliases, offered before the CLI has listed its models. Other CLIs list theirs
/// once started; until then the picker says so.
fn fallback_models(cli: &str) -> Vec<ChatModel> {
    if cli != "claude" {
        return Vec::new();
    }
    [("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")]
        .iter()
        .map(|(v, l)| ChatModel {
            value: v.to_string(),
            label: l.to_string(),
            description: String::new(),
            efforts: ["low", "medium", "high", "xhigh", "max"]
                .iter()
                .map(|e| e.to_string())
                .collect(),
            auto_mode: false,
        })
        .collect()
}

/// Files for the `@` menu and the Files tab's filter, one lister for every chat (each folder's list is cached).
pub(crate) fn file_lister() -> &'static FileLister {
    static LISTER: std::sync::OnceLock<FileLister> = std::sync::OnceLock::new();
    LISTER.get_or_init(|| FileLister::new(system_git(4 * 1024 * 1024)))
}

pub struct ChatView {
    pane_id: String,
    focus: FocusHandle,
    thread: ChatThread,
    setup: ChatSetup,
    session: Option<ChatSession>,
    /// Set while the CLI is not running because it failed to start or stopped.
    exit: Option<Stopped>,
    composer: Entity<TextareaState>,
    /// The issue it was started from (#276).
    task_line: Option<Entity<crate::task_line::TaskLine>>,
    /// What the agent does in other apps (#289).
    computer_line: Option<Entity<crate::computer::ComputerLine>>,
    markdown: HashMap<String, Entity<TextViewState>>,
    /// Sent messages' Markdown (#271).
    sent_md: sent::SentCache,
    views_dir: PathBuf,
    /// The transcript, virtualized: only rows in view (and a screen around) are laid out,
    /// so a 1000-message chat costs what a short one does. Entry `items.len()` is the tail
    /// (Working line, background tasks). Follows the end until the reader scrolls up.
    list: ListState,
    /// The first item's id when the list was last synced: another conversation resets it.
    list_head: Option<String>,
    /// Items that arrived while the chat was open, and when: they rise in (`chat-rise`).
    fresh: HashMap<String, std::time::Instant>,
    /// A fork's or side chat's earlier conversation, sent once ahead of the first message
    /// (`seed` in the saved view).
    seed: Option<String>,
    /// The side chat docked on the right, while open (`side.rs`).
    side: Option<(Entity<side::SideChat>, Subscription)>,
    /// The open "Rewind to here" dialog (`rewind.rs`).
    rw: Option<rewind::RewindBox>,
    /// A wheel glide in progress (`glide.rs`).
    glide: glide::Glide,
    /// Jump to latest: the pill's fade, the "new" mark and a smooth jump (`jump.rs`).
    jp: jump::JumpState,
    /// The message box's width last frame, for its narrow look (`ccrow` breakpoints).
    box_w: std::rc::Rc<std::cell::Cell<f32>>,
    /// The pane, box and open chip as last drawn: where the box's pop-ups open (#260).
    geo: place::Geo,
    /// A pane in the grid that isn't the one in use: its empty box is one row (`refresh.css`).
    idle_pane: bool,
    box_fold: box_fold::BoxFold,
    /// Messages sent while a turn runs that wait for its end (`whileWorking`).
    waiting: waiting::WaitQueue,
    /// The model picker's family tab (`ModelTabs`), while it is open.
    model_tab: Option<String>,
    /// Runs and their folds for this frame (`steps.rs`), and which rows were folded last
    /// frame: a row that folds or opens is measured again.
    plan: steps::StepPlan,
    folded_prev: Vec<bool>,
    /// While the reader is up in the chat: the items folded when they left the end; only
    /// those may fold until they are back (`held`, #235).
    held: Option<std::collections::HashSet<String>>,
    /// The transcript's own focus: the scroll keys work on it (#235).
    list_focus: FocusHandle,
    /// The `/` menu's list, kept so the highlighted row stays in view.
    menu_scroll: ScrollHandle,
    /// Under the box: the folder and branch.
    meta: Vec<String>,
    /// Redraws every second while a turn or background work runs (the elapsed times).
    _tick: Option<Task<()>>,
    error: Option<String>,
    menu: Option<Menu>,
    picker: Option<Picker>,
    /// The box's Saved menu is open (`saved.rs`).
    saved_menu: bool,
    /// The account chip's picker (#160), and what it offers.
    account_picker: Option<accounts::AccountPicker>,
    account_choices: Vec<AccountChoice>,
    current_account: Option<String>,
    /// Debug builds: the picker shows demo accounts (`demo_account_picker`); the window's
    /// refreshes leave them be.
    accounts_pinned: bool,
    /// Pasted images waiting to be sent, and their thumbnails.
    images: Vec<(ChatImage, Arc<Image>)>,
    /// The attachment limit's note, images still being made to fit, the send chain (#206).
    att: attachments::AttachState,
    /// Saving as PDF / Word: the menu open, the "Saved" note, the agent's documents (#204).
    exp: export::ExportState,
    /// Quotes, history, questions, image viewer and send-later state (`extras`).
    x: extras::Extras,
    /// Voice typing in the box (`voice.rs`).
    voice: voice::VoiceUi,
    /// Find in chat (Ctrl+F): its bar and the answers it marked.
    find: find::FindBox,
    /// The unsent draft being written, and the stash's list while open.
    drafts: drafts::Drafts,
    /// Each finished turn's files changed, by its turn item's id (worked out once).
    turn_files: HashMap<String, Option<std::rc::Rc<files::TurnEdits>>>,
    /// The first screen's git facts for the folder (`first.rs`).
    first: first::FirstState,
    /// Project memory: Remember notes, the context meter, Start fresh (`memory.rs`).
    mem: memory::MemoryUi,
    /// Screen readers: what the chat's live region says (`announce.rs`, #240).
    ann: announce::Announcer,
    /// The answer being written, a word at a time (`stream.rs`, #240).
    pacer: stream::Pacer,
    /// What agy may do in this chat beyond its settings (`denied.rs`, #264).
    access: denied::Access,
    /// Stop for a CLI whose process has to be ended (`stopping.rs`, #267).
    halt: stopping::Stopping,
    /// The CLI in the background host (`hosted.rs`, #285).
    hosted: hosted::Hosted,
    _events: Option<Task<()>>,
    _save: Option<Task<()>>,
    _files: Option<Task<()>>,
    _subscription: Subscription,
}

impl ChatView {
    pub fn new(
        pane_id: String,
        setup: ChatSetup,
        views_dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let raw = load_view(&views_dir, &pane_id);
        let mut thread = ChatThread::parse(raw.as_deref());
        let back = wraithgrid_chat::live::restore(raw.as_deref(), &setup.cli, &mut thread);
        let mut waiting = waiting::WaitQueue::default();
        let hosted = hosted::Hosted::restored(back, &mut waiting);
        let seed = fork::seed_field(raw.as_deref());
        let composer = Self::new_box(window, cx);
        let sub = Self::composer_events(&composer, window, cx);
        let list = ListState::new(0, ListAlignment::Top, cpx(1024.));
        list.set_follow_mode(FollowMode::Tail);
        let weak = cx.weak_entity();
        list.set_scroll_handler(move |e, _, cx| {
            let following = e.is_following_tail;
            let _ = weak.update(cx, |this, cx| {
                this.x.unstuck = !following;
                this.x.reply_at = None;
                // Scrolled by hand: the answer being written shows all that came (#240).
                this.pacer.catch_up();
                if !following {
                    this.cancel_jump();
                }
                cx.notify();
            });
        });
        // The CLI starts as the view opens (`requestStart`), so its models and commands are
        // there before the first message. After this update: a handoff made with the view
        // starts it itself.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.start_on_open(cx));
        })
        .detach();
        let mut view = ChatView {
            pane_id,
            focus: cx.focus_handle(),
            thread,
            setup,
            session: None,
            exit: None,
            task_line: None,
            computer_line: None,
            composer,
            markdown: HashMap::new(),
            sent_md: Default::default(),
            views_dir,
            list,
            list_head: None,
            fresh: HashMap::new(),
            glide: Default::default(),
            jp: Default::default(),
            seed,
            side: None,
            rw: None,
            box_w: Default::default(),
            geo: Default::default(),
            idle_pane: false,
            box_fold: Default::default(),
            waiting,
            model_tab: None,
            plan: steps::StepPlan::default(),
            folded_prev: Vec::new(),
            held: None,
            list_focus: cx.focus_handle(),
            menu_scroll: ScrollHandle::new(),
            _tick: None,
            meta: Vec::new(),
            error: None,
            menu: None,
            picker: None,
            saved_menu: false,
            account_picker: None,
            account_choices: Vec::new(),
            current_account: None,
            accounts_pinned: false,
            images: Vec::new(),
            att: Default::default(),
            exp: Default::default(),
            x: extras::Extras::default(),
            voice: Default::default(),
            find: find::FindBox::default(),
            drafts: drafts::Drafts::default(),
            turn_files: HashMap::new(),
            first: first::FirstState::default(),
            mem: memory::MemoryUi::default(),
            ann: Default::default(),
            pacer: Default::default(),
            access: Default::default(),
            halt: Default::default(),
            hosted,
            _events: None,
            _save: None,
            _files: None,
            _subscription: sub,
        };
        view.load_draft(window, cx);
        view.debug_script(window, cx);
        view
    }

    /// The composer's Enter and edits, handled in this window.
    fn composer_events(
        composer: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            composer,
            window,
            |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { shift, secondary } => {
                    let (shift, ctrl) = (*shift, *secondary);
                    // Enter while listening writes it down; it doesn't send.
                    if this.voice.busy() {
                        if !shift && matches!(this.voice.state, voice::VoiceState::Recording(_)) {
                            this.voice_finish(window, cx);
                        }
                    } else if shift && !ctrl {
                        // Shift+Enter: the box has put a new line in.
                    } else if this.drafts.stash.is_some() {
                        this.stash_nav("enter", window, cx);
                    } else if this.menu.as_ref().is_some_and(|m| !m.items.is_empty()) {
                        this.accept_menu(window, cx);
                    } else {
                        // Settings → Send with (`enterSends`); an Enter that doesn't send
                        // starts a new line.
                        let text = this.composer.read(cx).value().to_string();
                        let mode = prefs::get().send_with;
                        if prefs::enter_sends(&mode, shift, ctrl, &text) {
                            this.send(window, cx);
                        } else if !shift {
                            this.composer.update(cx, |c, cx| c.insert("\n", window, cx));
                            this.draft_changed(cx);
                        }
                    }
                }
                InputEvent::Change => {
                    // Typing ends walking through earlier prompts.
                    this.x.history = Default::default();
                    this.update_menu(cx);
                    this.draft_changed(cx);
                }
                _ => {}
            },
        )
    }

    pub fn status(&self) -> ChatStatus {
        self.thread.status()
    }

    pub fn composer_focus(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }

    /// The CLI's name for the box's placeholder and the first screen.
    fn cli_label(&self) -> &'static str {
        wraithgrid_core::agent_cli::AgentCli::parse(&self.setup.cli)
            .map_or(t!("the agent"), |c| c.spec().label)
    }

    /// The process is up and nothing stopped it: messages go straight to it.
    fn ready(&self) -> bool {
        self.exit.is_none() && self.session.as_ref().is_some_and(|s| s.is_running())
    }

    /// Starts the CLI when the view opens, unless something (a handoff) already did. A CLI
    /// that can't start says why in the bar above the box.
    fn start_on_open(&mut self, cx: &mut Context<Self>) {
        if self.session.as_ref().is_some_and(|s| s.is_running()) || self.exit.is_some() {
            return;
        }
        self.start_or_report(cx);
    }

    /// [`Self::start`], with a failure kept for the stopped bar.
    fn start_or_report(&mut self, cx: &mut Context<Self>) -> bool {
        match self.start(cx) {
            Ok(()) => {
                self.exit = None;
                true
            }
            Err(e) => {
                self.exit = Some(Stopped {
                    message: Some(e),
                    spawn_error: true,
                });
                cx.notify();
                false
            }
        }
    }

    /// The stopped bar's Restart: the CLI again, resuming the conversation.
    fn restart(&mut self, cx: &mut Context<Self>) {
        self.end_cli();
        self.exit = None;
        self.error = None;
        self.start_or_report(cx);
        cx.notify();
    }

    /// Starts the CLI, resuming the pane's conversation when it has one.
    fn start(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        // Checked first: a CLI without a chat adapter says so whether or not it is installed.
        let adapter = chat_adapter_for(&self.setup.cli).ok_or_else(|| {
            t!(
                "The chat view for {cli} isn't ported yet. Open its CLI in a terminal.",
                cli = self.setup.cli
            )
        })?;
        if self.has_left() || self.attach(cx) {
            return Ok(());
        }
        // Looked up on every start, so "Try again" sees a path or an install made since.
        let cli = wraithgrid_core::agent_cli::AgentCli::parse(&self.setup.cli)
            .ok_or_else(|| t!("Unknown CLI: {cli}", cli = self.setup.cli))?;
        let program = crate::runtime::chat_program(cli, &mut self.setup.env)?;
        if self.asks_first(&program, cx) {
            return Ok(());
        }
        self.halt.restart = false;
        let s = &self.setup;
        let mut launch = ChatLaunch::new(program, s.cwd.clone());
        // Codex reads the project's CLAUDE.md when it has no AGENTS.md, as its terminals do.
        if let Some(cli) = wraithgrid_core::agent_cli::AgentCli::parse(&s.cli) {
            launch.args = wraithgrid_core::agent_cli::with_project_doc_args(cli, &[]);
        }
        launch.env = s.env.clone();
        launch.config_dir = s.config_dir.clone();
        crate::agent_tools::attach(&mut launch, cli);
        launch.options = ArgsOptions {
            session_id: self
                .thread
                .session_id
                .clone()
                .or_else(|| s.session_id.clone()),
            continue_last: false,
            model: s.model.clone(),
            effort: s.effort.clone(),
            mode: s.mode,
            memory: None,
            memory_file: None,
            allow: self.access.allow(),
            own_server: denied::own_server(s, &launch.program),
            one_off: false,
        };
        // Project memory (Settings → Chat): claude takes it on every start (its system prompt
        // is the process's), codex and agy only for a new conversation (the adapters decide).
        let (memory, memory_file) =
            crate::project_memory::for_start(&s.memory_folder, prefs::get().project_memory);
        launch.options.memory = memory;
        launch.options.memory_file = memory_file;
        self.open_session(launch, adapter, cx)?;
        cx.notify();
        Ok(())
    }

    fn apply(&mut self, e: &ChatEvent, cx: &mut Context<Self>) {
        self.apply_at(e, now_ms(), cx);
    }

    /// `at`: when it came, which can be before this window was there.
    fn apply_at(&mut self, e: &ChatEvent, at: i64, cx: &mut Context<Self>) {
        let no_start = self.exit_is_no_start(e);
        match e {
            ChatEvent::Limits { limits } => cx.emit(ChatViewEvent::Usage(
                wraithgrid_usage::store::UsageEvent::Limits(usage_limits(limits)),
            )),
            ChatEvent::TurnEnd { error, usage, .. } => {
                self.turn_ended();
                cx.emit(ChatViewEvent::Usage(
                    wraithgrid_usage::store::UsageEvent::TurnEnd(usage.as_ref().map(|u| {
                        wraithgrid_usage::model::TurnUsage {
                            model: u.model.clone(),
                            cost_usd: u.cost_usd,
                            input: u.input,
                            output: u.output,
                            cache_read: u.cache_read,
                            cache_write: u.cache_write,
                        }
                    })),
                ));
                if !self.hold_ended(error) {
                    cx.emit(ChatViewEvent::TurnEnded {
                        error: error.clone(),
                    });
                }
            }
            // A new turn: the last one's error line has had its say.
            ChatEvent::Busy { busy: true } => self.error = None,
            ChatEvent::Context { tokens, window } => self.mem.context = Some((*tokens, *window)),
            ChatEvent::Text { .. } => self.x.text_at = now_ms(),
            ChatEvent::Exit {
                code,
                signal,
                error,
            } => {
                self.exit = Some(Stopped {
                    message: error.clone().or_else(|| match (code, signal) {
                        (Some(c), _) if *c != 0 => Some(t!("Exit code {c}.", c = c)),
                        (_, Some(s)) => Some(t!("Signal {s}.", s = s)),
                        _ => None,
                    }),
                    spawn_error: no_start,
                });
            }
            _ => {}
        }
        let before = (self.thread.session_id.clone(), self.thread.status());
        let was_busy = self.thread.busy;
        if no_start {
            // The bar over the box says why; the conversation has nothing of it.
            self.take_back();
            self.thread.update(&ChatEvent::Busy { busy: false }, at);
        } else {
            self.thread.update(e, at);
        }
        if self.thread.session_id != before.0 {
            if let Some(id) = self.thread.session_id.clone() {
                cx.emit(ChatViewEvent::SessionId(id));
            }
        }
        if self.thread.status() != before.1 && !self.catching_up() {
            cx.emit(ChatViewEvent::Status(self.thread.status()));
        }
        self.end_heard_late(e, was_busy, cx);
        if let ChatEvent::TurnEnd { error, .. } = e {
            self.learned(error.as_deref(), cx);
            // Told on (usage, a bot, a job's run): folded again after a crash, it would be told
            // twice.
            self.save();
        }
        // After the turn's own end, which comes before the chat is idle.
        if waiting::became_idle(was_busy, &self.thread) && !self.catching_up() {
            self.went_idle(cx);
        }
        if matches!(e, ChatEvent::Denied { .. }) {
            denied::ask_support(self, cx);
        }
        if matches!(e, ChatEvent::Capabilities { .. }) {
            self.report_models(cx);
        }
        self.ensure_tick(cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// In a pane you aren't using, an empty box is one row (`refresh.css`): the text, attach,
    /// stop and send; never while it has the keyboard, a draft, files, images, quotes, reports
    /// or a voice note.
    fn box_collapsed(&self, window: &Window, cx: &App) -> bool {
        self.idle_pane
            && !self.composer.read(cx).focus_handle(cx).is_focused(window)
            && self.composer.read(cx).value().is_empty()
            && self.images.is_empty()
            && self.x.files.is_empty()
            && self.x.quotes.is_empty()
            && self.x.notes.is_empty()
            && matches!(self.voice.state, voice::VoiceState::Idle)
    }

    /// The window says whether this pane is one you aren't using (in a grid, not the focused
    /// one): its empty box is one row then.
    pub fn set_idle_pane(&mut self, idle: bool, cx: &mut Context<Self>) {
        if self.idle_pane != idle {
            self.idle_pane = idle;
            cx.notify();
        }
    }

    pub fn set_meta(&mut self, meta: Vec<String>, cx: &mut Context<Self>) {
        if self.meta != meta {
            self.meta = meta;
            cx.notify();
        }
    }

    fn ensure_tick(&mut self, cx: &mut Context<Self>) {
        let live = |this: &Self| this.thread.busy || !this.thread.background.is_empty();
        if !live(self) || self._tick.is_some() {
            return;
        }
        self._tick = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            let go = this.update(cx, |this, cx| {
                cx.notify();
                let on = live(this);
                if !on {
                    this._tick = None;
                }
                on
            });
            if !matches!(go, Ok(true)) {
                break;
            }
        }));
    }

    pub fn set_computer_line(
        &mut self,
        line: Entity<crate::computer::ComputerLine>,
        cx: &mut Context<Self>,
    ) {
        self.computer_line = Some(line);
        cx.notify();
    }

    /// Debug builds only: types `text` into the composer and sends it, for tests.
    pub fn send_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) {
            self.send_now(text, window, cx);
        }
    }

    /// Sends `text` as if typed and sent (the first message of a worktree chat).
    pub fn send_now(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_box(text.to_string(), None, window, cx);
        self.send(window, cx);
    }

    /// Puts `text` in the box with the caret at `caret` (the end when None). Setting a value
    /// leaves a multi-line box's caret at 0, and sends no change event: the draft is told here.
    fn set_box(
        &mut self,
        text: String,
        caret: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = caret.unwrap_or(text.len()).min(text.len());
        self.composer.update(cx, |c, cx| {
            c.set_value(text, window, cx);
            c.set_selected_range(at..at, cx);
        });
        self.draft_changed(cx);
    }

    /// The box's text and caret.
    fn box_state(&self, cx: &App) -> (String, usize) {
        let state = self.composer.read(cx);
        let text = state.value().to_string();
        let caret = state.cursor().min(text.len());
        (text, caret)
    }

    /// Recomputes the `/`, `$` or `@` menu for the word the caret is in. A menu closed with
    /// Esc stays closed until the text changes.
    fn update_menu(&mut self, cx: &mut Context<Self>) {
        let (text, caret) = self.box_state(cx);
        if self.x.dismissed.as_deref() == Some(text.as_str()) {
            self.menu = None;
            return cx.notify();
        }
        self.x.dismissed = None;
        let mut all = build_slash_items(&self.thread.commands, &self.thread.terminal_only);
        // `/side` (alias `/btw`) is this app's own, as in the Tauri app's slash list.
        let at = all
            .iter()
            .rposition(|c| c.group == wraithgrid_chat::slash::SlashGroup::App)
            .map_or(0, |i| i + 1);
        all.insert(
            at,
            SlashItem {
                name: "side".into(),
                description: t!("Ask a side question in a separate chat beside this one").into(),
                argument_hint: "<question>".into(),
                aliases: vec!["btw".into()],
                group: wraithgrid_chat::slash::SlashGroup::App,
                source: None,
                sigil: '/',
                saved: None,
            },
        );
        all.insert(
            at + 1,
            SlashItem {
                name: "remember".into(),
                description: t!("Save a note to this folder's memory; new chats start with it")
                    .into(),
                argument_hint: "<note>".into(),
                aliases: Vec::new(),
                group: wraithgrid_chat::slash::SlashGroup::App,
                source: None,
                sigil: '/',
                saved: None,
            },
        );
        let mentions: Vec<SlashItem> = all.iter().filter(|c| c.sigil == '$').cloned().collect();
        // Settings → Skills in the / menu (`slashMenuItems`); `$` still lists them.
        if !prefs::get().slash_skills {
            all.retain(|c| c.group != SlashGroup::Skill);
        }
        all.extend(self.plugin_slash());
        let next = if let Some(q) = slash_query(&text, caret) {
            // Shown even when nothing matches: "No command matches".
            let (known, term) = (!self.thread.commands.is_empty(), &self.thread.terminal_only);
            let items = rank_with_saved(&all, self.saved_slash(), q, |n| {
                !known || term.iter().any(|t| t.eq_ignore_ascii_case(n))
            });
            Some(('/', q.to_string(), 0, items))
        } else if let Some(w) = (!mentions.is_empty())
            .then(|| mention_query(&text, caret))
            .flatten()
        {
            let items = rank_slash(&mentions, &w.query, SLASH_LIMIT);
            (!items.is_empty()).then_some(('$', w.query, w.start, items))
        } else if let Some(w) = file_query(&text, caret) {
            self.list_files(cx);
            let items: Vec<SlashItem> = rank_paths(&self.x.paths, &w.query, 12)
                .iter()
                .map(|p| file_item(p))
                .collect();
            (!items.is_empty()).then_some(('@', w.query, w.start, items))
        } else {
            None
        };
        self.menu = next.map(|(sigil, query, start, items)| {
            // The highlight stays while the same word is typed at; a new word starts at the top.
            let selected = self
                .menu
                .as_ref()
                .filter(|m| m.sigil == sigil && m.query == query)
                .map_or(0, |m| m.selected.min(items.len().saturating_sub(1)));
            Menu {
                items,
                selected,
                sigil,
                query,
                start,
            }
        });
        cx.notify();
    }

    /// The pane's file list for the `@` menu, read off the UI thread (`git ls-files`); the
    /// menu is ranked again when it comes. Until then the last list is used.
    fn list_files(&mut self, cx: &mut Context<Self>) {
        if self._files.is_some() {
            return;
        }
        let cwd = self.setup.cwd.clone();
        self._files = Some(cx.spawn(async move |this, cx| {
            let paths = cx
                .background_executor()
                .spawn(async move { file_lister().list(&cwd) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this._files = None;
                if this.x.paths != paths {
                    this.x.paths = paths;
                    if this.menu.as_ref().is_none_or(|m| m.sigil == '@') {
                        this.update_menu(cx);
                    }
                }
            });
        }));
    }

    /// Puts the picked item in place of the word being typed (`pick` of Composer.tsx). One of
    /// Wraithgrid's own commands runs at once.
    fn accept_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        let Some(item) = menu.items.get(menu.selected).cloned() else {
            return;
        };
        let (text, caret) = self.box_state(cx);
        if let Some(id) = item.saved {
            return self.pick_saved(id, &text[caret..], window, cx);
        }
        if item.group == SlashGroup::Plugin {
            self.plugin_command(&item.name, window, cx);
            return;
        }
        // Only a command that takes nothing runs at once; `/side <question>` goes in the box.
        if item.group == SlashGroup::App && item.argument_hint.is_empty() {
            self.set_box(String::new(), None, window, cx);
            self.app_command(&item.name, window, cx);
            return;
        }
        let start = menu.start.min(caret);
        let rest = &text[caret..];
        let (next, at) = match item.sigil {
            '@' => {
                // A file replaces the `@word`; a folder stays open (`@src/`) to go on into it.
                let dir = item.name.ends_with('/');
                let head = format!(
                    "{}@{}{}",
                    &text[..start],
                    item.name,
                    if dir { "" } else { " " }
                );
                let tail = if dir { rest } else { rest.trim_start() };
                (format!("{head}{tail}"), head.len())
            }
            '$' => {
                let head = format!("{}${} ", &text[..start], item.name);
                (format!("{head}{}", rest.trim_start()), head.len())
            }
            // A `/` command is the text.
            _ => {
                let head = format!("/{} ", item.name);
                (head.clone(), head.len())
            }
        };
        self.set_box(next, Some(at), window, cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        if item.sigil == '@' && item.name.ends_with('/') {
            self.update_menu(cx);
        }
        cx.notify();
    }

    /// Keys that reach the composer as keys (not bound by the text box): Ctrl+Shift+R.
    fn composer_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice_key(e) || self.extras_key(e, window, cx) {
            cx.stop_propagation();
        }
    }

    /// Any of the chips' lists is open.
    fn popover_open(&self) -> bool {
        self.picker.is_some()
            || self.saved_menu
            || self.account_picker.is_some()
            || self.x.later_open()
            || self.drafts.stash.is_some()
    }

    /// Closes the chips' lists (a click outside, Esc).
    fn close_popovers(&mut self, cx: &mut Context<Self>) {
        self.picker = None;
        self.saved_menu = false;
        self.model_tab = None;
        self.account_picker = None;
        self.x.close_later();
        self.x.bypass_confirm = false;
        self.drafts.stash = None;
        cx.notify();
    }

    /// ↑ / ↓ / Tab / Esc as the text box's actions: the `/` and `@` menu takes them first, then
    /// ↑ / ↓ walk earlier prompts; Esc closes a list, else stops a running turn. True when
    /// taken (the box doesn't move its caret).
    fn composer_nav(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Voice typing: Esc throws it away (or closes its bar); the rest waits while it runs.
        if !matches!(self.voice.state, voice::VoiceState::Idle) {
            if key == "escape" {
                self.voice_cancel(cx);
                return true;
            }
            if self.voice.busy() {
                return true;
            }
        }
        if self.stash_nav(key, window, cx) {
            return true;
        }
        if let Some(menu) = &mut self.menu {
            let n = menu.items.len();
            match key {
                "down" if n > 0 => menu.selected = (menu.selected + 1) % n,
                "up" if n > 0 => menu.selected = (menu.selected + n - 1) % n,
                "tab" if n > 0 => self.accept_menu(window, cx),
                "escape" => {
                    self.x.dismissed = Some(self.box_state(cx).0);
                    self.menu = None;
                }
                _ => return false,
            }
            cx.notify();
            return true;
        }
        match key {
            "escape" if self.popover_open() => {
                self.close_popovers(cx);
                true
            }
            "escape" if self.thread.busy => {
                self.stop(cx);
                true
            }
            // ↓ in an empty box on the first screen goes into its rows (#237).
            "up" | "down" if !self.popover_open() => {
                self.history_key(key == "up", window, cx)
                    || (key == "down" && self.first_rows_focus(window, cx))
            }
            _ => false,
        }
    }

    /// An image on the clipboard is attached rather than pasted as text: all of them, up to
    /// the limits.
    fn paste_image(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let images: Vec<Image> = item
            .entries()
            .iter()
            .filter_map(|e| match e {
                ClipboardEntry::Image(image) => Some(image.clone()),
                _ => None,
            })
            .collect();
        if images.is_empty() {
            return false;
        }
        // Up to the limit (#206), made to fit off the UI thread.
        let raw: Vec<(Vec<u8>, ChatImageType)> = images
            .into_iter()
            .filter_map(|i| image_type(i.format).map(|t| (i.bytes, t)))
            .collect();
        if raw.is_empty() {
            self.error = Some(t!("Only PNG, JPEG, GIF and WebP images can be sent.").into());
            cx.notify();
        } else {
            self.attach_images(raw, cx);
        }
        true
    }

    /// Debug builds only: attaches files as if dropped, for tests.
    pub fn attach_dropped(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if cfg!(debug_assertions) {
            self.attach_paths(paths, cx);
        }
    }

    /// A picture from elsewhere in the app (Annotate's screenshot) attached to the message.
    pub fn attach_png(&mut self, png: Vec<u8>, cx: &mut Context<Self>) {
        self.attach_images(vec![(png, ChatImageType::Png)], cx);
    }

    /// One image attached at once (a message from the web, sent right after), made to fit.
    fn attach_image(&mut self, image: Image, cx: &mut Context<Self>) {
        use base64::Engine as _;
        let Some(media_type) = image_type(image.format) else {
            self.error = Some(t!("Only PNG, JPEG, GIF and WebP images can be sent.").into());
            return cx.notify();
        };
        if self.attach_room() == 0 {
            self.att.left_out += 1;
            return cx.notify();
        }
        let Some(img) = wraithgrid_chat::attach::fit_image(image.bytes, media_type) else {
            self.error = Some(t!("That image is too big to send.").into());
            return cx.notify();
        };
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&img.data) {
            let format = attachments::gpui_format(img.media_type);
            self.images
                .push((img, Arc::new(Image::from_bytes(format, bytes))));
        }
        cx.notify();
    }

    /// The models to pick from: the CLI's list, or claude's aliases before it has said.
    fn models(&self) -> Vec<ChatModel> {
        if self.thread.models.is_empty() {
            fallback_models(&self.setup.cli)
        } else {
            self.thread.models.clone()
        }
    }

    /// The chosen model as the list names it: the pick, else the CLI's `default` entry, else
    /// the first (what effort and auto mode go by).
    fn current_model(&self) -> Option<ChatModel> {
        let models = self.models();
        let want = self.setup.model.as_deref().unwrap_or("default");
        models
            .iter()
            .find(|m| m.value == want)
            .or_else(|| models.first())
            .cloned()
    }

    /// The model chip's label: the pick shows at once, else what the CLI runs.
    fn model_label(&self) -> String {
        let models = self.models();
        let want = self.setup.model.as_deref().unwrap_or("default");
        match models.iter().find(|m| m.value == want) {
            // claude's "Default (recommended)" names the model in its description.
            Some(m) if m.value == "default" => m
                .description
                .split('·')
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(t!("Default"))
                .to_string(),
            Some(m) => m.label.clone(),
            None => self
                .setup
                .model
                .clone()
                .or_else(|| self.thread.model.clone())
                .unwrap_or_else(|| t!("Model").into()),
        }
    }

    /// The permission mode as picked (the CLI's report follows it, and puts back a refusal).
    fn current_mode(&self) -> ChatMode {
        self.thread
            .mode
            .or(self.setup.mode)
            .unwrap_or(ChatMode::Default)
    }

    fn emit_choices(&mut self, cx: &mut Context<Self>) {
        cx.emit(ChatViewEvent::Choices {
            model: self.setup.model.clone(),
            effort: self.setup.effort.clone(),
            mode: self.setup.mode,
        });
    }

    /// The CLI couldn't switch over its pipe (agy, #41): an idle chat restarts with the new
    /// choice and resumes its conversation, a busy one when its turn ends.
    fn restart_if_idle(&mut self, cx: &mut Context<Self>) {
        if self.catching_up() {
            self.halt.restart = true;
            return;
        }
        match stopping::apply_choice(self.session.as_ref()) {
            stopping::Apply::Now => {
                self.end_cli();
                self.start_or_report(cx);
            }
            stopping::Apply::AtTurnEnd => self.halt.restart = true,
            stopping::Apply::Later => {}
        }
    }

    /// `default` is the CLI's own "Default (recommended)" entry: picking it clears the choice.
    fn choose_model(&mut self, value: String, cx: &mut Context<Self>) {
        let live = self
            .session
            .as_ref()
            .filter(|s| s.is_running())
            .map(|s| s.set_model(&value));
        self.setup.model = (value != "default").then_some(value);
        self.picker = None;
        if live == Some(false) {
            self.restart_if_idle(cx);
        }
        self.emit_choices(cx);
        self.save();
        cx.notify();
    }

    /// Effort is a start option: an idle chat restarts with it and carries on.
    fn choose_effort(&mut self, effort: Option<String>, cx: &mut Context<Self>) {
        if self.thread.busy {
            return;
        }
        self.setup.effort = effort;
        self.picker = None;
        self.restart_if_idle(cx);
        self.emit_choices(cx);
        cx.notify();
    }

    fn choose_mode(&mut self, mode: ChatMode, cx: &mut Context<Self>) {
        let live = self
            .session
            .as_ref()
            .filter(|s| s.is_running())
            .map(|s| s.set_mode(mode));
        self.setup.mode = Some(mode);
        self.thread.mode = Some(mode);
        self.picker = None;
        self.x.bypass_confirm = false;
        if live == Some(false) {
            self.restart_if_idle(cx);
        }
        // Full access here is for this chat; leaving it is for its side chat too (#264).
        if mode != ChatMode::BypassPermissions {
            if let Some((side, _)) = &self.side {
                side.update(cx, |s, cx| s.leave_full_access(mode, cx));
            }
        }
        self.emit_choices(cx);
        self.save();
        cx.notify();
    }

    /// A job that waits for events continues this chat (#284): in the job's mode, whatever the
    /// chat was in, as other people's text starts the run.
    pub fn set_mode_for_run(
        &mut self,
        mode: wraithgrid_core::types::ChatMode,
        cx: &mut Context<Self>,
    ) {
        // While it catches up, what the chat may do now isn't known yet.
        let set = |m: &ChatMode| *m != self.current_mode() || self.catching_up();
        if let Some(m) = ChatMode::parse(mode.as_str()).filter(set) {
            self.choose_mode(m, cx);
        }
    }

    /// `/new`, `/model`, `/effort`, `/mode`, `/usage`: Wraithgrid's own commands.
    fn app_command(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.account_picker = None;
        self.x.close_later();
        match name {
            "new" | "clear" => {
                self.halt.cancel();
                self.end_cli();
                self.thread = ChatThread::new();
                self.setup.session_id = None;
                self.access = Default::default();
                self.markdown.clear();
                // Ids start over with the new thread: nothing kept by id may carry over.
                self.x.sent.clear();
                self.x.thumbs.clear();
                self.x.cards.opened.clear();
                self.turn_files.clear();
                self.exp = Default::default();
                self.find = find::FindBox::default();
                self.exit = None;
                self.error = None;
                self.waiting.hold();
                self.schedule_save(cx);
                self.start_or_report(cx);
            }
            "model" => self.picker = Some(Picker::Model),
            "effort" => {
                if self.efforts().is_empty() {
                    self.error = Some(t!("This model has no effort setting.").into());
                } else {
                    self.picker = Some(Picker::Effort);
                }
            }
            "mode" | "permissions" => self.picker = Some(Picker::Mode),
            "usage" => cx.emit(ChatViewEvent::OpenUsage),
            _ => return false,
        }
        self.set_box(String::new(), None, window, cx);
        self.menu = None;
        cx.notify();
        true
    }

    pub fn items(&self) -> &[ChatItem] {
        &self.thread.items
    }

    /// A chat continued from another CLI (#78): the handoff shows (collapsed) and goes to the
    /// new CLI as its first message.
    pub fn start_handoff(
        &mut self,
        text: &str,
        messages: u64,
        from_cli: &str,
        to_cli: &str,
        divider: &str,
        cx: &mut Context<Self>,
    ) {
        self.thread
            .add_handoff(text, messages, from_cli, to_cli, divider);
        let running = self.session.as_ref().is_some_and(|s| s.is_running());
        if running || self.start_or_report(cx) {
            self.thread.busy = true;
            self.thread.turn_started_at = Some(now_ms());
            if let Some(session) = &self.session {
                session.send(text, &[], &[]);
                self.save();
            } else {
                // agy is asked what it supports first (#267).
                let (text, stops) = (text.to_string(), self.halt.sending());
                cx.spawn(async move |this, cx| {
                    if Self::up(&this, stops, cx).await {
                        let _ = this.update(cx, |this, _| {
                            if let Some(session) = &this.session {
                                session.send(&text, &[], &[]);
                            }
                            this.save();
                        });
                    }
                })
                .detach();
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// "New conversation" from the pane's menu: as `/new`.
    pub fn new_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.app_command("new", window, cx);
    }

    /// A report handed to the chat ("Attach to chat" from a preview, #74): a removable chip
    /// over the box, sent after the message.
    pub fn add_to_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let first = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or(t!("Report"));
        let label = first.trim_start_matches(['#', ' ']);
        let label = if label.chars().count() > 60 {
            format!("{}…", wraithgrid_chat::take_chars(label, 60))
        } else {
            label.to_string()
        };
        self.add_note(label, text, window, cx);
    }

    /// A report under its own chip label, sent after the message.
    pub fn add_note(
        &mut self,
        label: String,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.x.notes.push((label, text.to_string()));
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    /// A `wraithgrid://clone` link's question in the box, ready to send (`draft` in 2.16's
    /// first chat): never sent by itself, the link came from a web page.
    pub fn put_in_box(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_box(text.to_string(), None, window, cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    /// Text handed over from another part of the window (`shell/hand_over.rs`), after what is
    /// typed already; never sent by itself.
    pub fn append_to_box(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.composer.read(cx).value().to_string();
        self.put_in_box(&crate::shell::hand_over::joined(&typed, text), window, cx);
    }

    pub fn set_task_line(
        &mut self,
        line: Option<Entity<crate::task_line::TaskLine>>,
        cx: &mut Context<Self>,
    ) {
        self.task_line = line;
        cx.notify();
    }

    /// Debug builds only: types `text` without sending, so the menus can be looked at.
    pub fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) {
            self.set_box(text.to_string(), None, window, cx);
            self.update_menu(cx);
        }
    }

    /// Something to send: text, images, files, reports or quotes.
    fn can_send(&self, cx: &App) -> bool {
        !self.composer.read(cx).value().trim().is_empty()
            || !self.images.is_empty()
            || !self.x.quotes.is_empty()
            || !self.x.files.is_empty()
            || !self.x.notes.is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        if self.attaching() {
            self.error = Some(t!("Still attaching images \u{2014} send again in a moment.").into());
            return cx.notify();
        }
        // Send while recording: what's in the box is what's sent.
        if self.voice.busy() {
            self.voice_cancel(cx);
        }
        let typed = self.composer.read(cx).value().trim().to_string();
        // `/remember <note>`: a note in the folder's memory; nothing goes to the CLI.
        if let Some(note) = wraithgrid_core::memory::remember_command(&typed) {
            if note.is_empty() {
                self.error = Some(t!("Write the note after /remember.").into());
                return cx.notify();
            }
            self.set_box(String::new(), None, window, cx);
            self.clear_draft();
            self.menu = None;
            return self.remember(&note, cx);
        }
        // `/side <question>` and `/btw`: asked in the side chat, not here (`sideCommand`).
        if self.images.is_empty() {
            let full = self.x.take_message_preview(&typed);
            if let Some((question, quote)) = side::side_command(&full) {
                self.x.quotes.clear();
                self.set_box(String::new(), None, window, cx);
                self.clear_draft();
                self.menu = None;
                return self.open_side(&question, quote.as_deref(), window, cx);
            }
        }
        if self.x.quotes.is_empty() && self.x.notes.is_empty() {
            if let Some(cmd) = leading_command(&typed).filter(|c| c.rest.trim().is_empty()) {
                if self.app_command(&cmd.name, window, cx)
                    || self.plugin_command(&cmd.name, window, cx)
                {
                    return;
                }
            }
        }
        // The first screen's rows fade while the box glides down (#237).
        self.first_leave(cx);
        // Reply quotes go first, as markdown blockquotes (#164); handed-in reports after.
        let text = self.x.take_message(&typed);
        if self.send_in_worktree(&text, window, cx) {
            return;
        }
        // While a turn runs, a CLI that can't take it into the turn (or Settings' "Waits for
        // the turn to end") keeps it until the turn ends (`whileWorking`).
        if self.waits_its_turn() || self.catching_up() {
            let images = std::mem::take(&mut self.images);
            let files = std::mem::take(&mut self.x.files);
            self.keep_waiting(text, images, files, cx);
            self.att.left_out = 0;
            self.set_box(String::new(), None, window, cx);
            self.clear_draft();
            self.menu = None;
            return cx.notify();
        }
        let images = std::mem::take(&mut self.images);
        let files = std::mem::take(&mut self.x.files);
        if !self.deliver(text.clone(), images, files, cx) {
            return cx.notify();
        }
        self.set_box(String::new(), None, window, cx);
        self.clear_draft();
        self.menu = None;
        cx.emit(ChatViewEvent::Submitted { text });
        cx.notify();
    }

    /// Hands a message (its images and attached files) to the CLI, starting it first if it
    /// isn't running; false (and the images and files back in the box) when it can't start.
    fn deliver(
        &mut self,
        text: String,
        images: Vec<(ChatImage, Arc<Image>)>,
        attached: Vec<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.has_left() {
            // Neither sent nor saved any more: it stays with who wrote it.
            self.images = images;
            self.x.files = attached;
            return false;
        }
        if !self.ready() && !self.halt.waits() {
            self.end_cli();
            if !self.start_or_report(cx) {
                self.images = images;
                self.x.files = attached;
                return false;
            }
        }
        self.error = None;
        let (images, shown): (Vec<ChatImage>, Vec<Arc<Image>>) = images.into_iter().unzip();
        // Attached files, then `@path` mentions, go to the CLI as files, as the Electron chat
        // sends them.
        let mut files: Vec<String> = attached;
        for m in split_mentions(&text).into_iter().filter(|p| p.mention) {
            let path = m.text.trim_start_matches('@').to_string();
            if !files.contains(&path) {
                files.push(path);
            }
        }
        files.truncate(wraithgrid_chat::CHAT_FILES_MAX);
        let id = self.thread.add_user_message(&text, images.len(), now_ms());
        self.hosted.on_way(&id, &text, &files);
        let checkpoint = self.checkpoint(&id);
        let msg_id = id.clone();
        if !shown.is_empty() {
            self.x.sent.insert(id.clone(), shown);
            self.make_thumbs(id, images.clone(), cx);
        }
        // A message behind one still on its way must not lose that one's seed.
        if !self.halt.has_unsent() || self.seed.is_some() {
            self.halt.seed = self.seed.clone();
        }
        let wire = self.take_seed(&text);
        let stops = self.halt.sending();
        self.att.left_out = 0;
        // The images saved once in the chat's folder (#206), their paths kept with the message;
        // a message waits for the one before it, so they go in order.
        let store = wraithgrid_chat::views::attachments_dir(&self.views_dir, &self.pane_id)
            .filter(|_| !images.is_empty());
        let (done, next) = futures::channel::oneshot::channel::<()>();
        let prev = self.att.chain.replace(futures::FutureExt::shared(next));
        // The files' checkpoint first (Rewind), then the message.
        cx.spawn(async move |this, cx| {
            if let Some(prev) = prev {
                let _ = prev.await;
            }
            let _ = checkpoint.await;
            let mut images = images;
            if let Some(dir) = store {
                images = cx
                    .background_executor()
                    .spawn(async move {
                        wraithgrid_chat::attach::store_images(&dir, &mut images);
                        images
                    })
                    .await;
            }
            // Not while the process a Stop ended is still there, nor once stopped (#267).
            let up = Self::up(&this, stops, cx).await;
            let _ = this.update(cx, |this, cx| {
                let paths: Vec<String> = images.iter().filter_map(|i| i.path.clone()).collect();
                this.hosted.stored(&msg_id, &paths);
                this.hosted.arrived(&msg_id);
                if paths.len() == images.len()
                    && !paths.is_empty()
                    && this.thread.set_image_paths(&msg_id, paths)
                {
                    this.schedule_save(cx);
                }
                if !up {
                    if this.exit.as_ref().is_some_and(|x| x.spawn_error) {
                        this.take_back();
                    }
                    this.save();
                    return cx.notify();
                }
                if let Some(session) = &this.session {
                    if !session.send(&wire, &images, &files) {
                        this.error = Some(t!("The message is too long to send.").into());
                        cx.notify();
                    }
                }
                this.save();
            });
            let _ = done.send(());
        })
        .detach();
        self.follow_end();
        self.ensure_tick(cx);
        self.save();
        true
    }

    /// The sent images' thumbnails for the saved view (#50), made off the UI thread.
    fn make_thumbs(&mut self, id: String, images: Vec<ChatImage>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let thumbs: Vec<String> = cx
                .background_executor()
                .spawn(async move {
                    images
                        .iter()
                        .filter_map(wraithgrid_chat::attach::thumb_data_url)
                        .collect()
                })
                .await;
            if thumbs.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if this.thread.set_user_thumbs(&id, thumbs) {
                    this.schedule_save(cx);
                }
            });
        })
        .detach();
    }

    /// Sends `text` again (a message the limit refused, after a switch).
    pub fn resend(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_box(text.to_string(), None, window, cx);
        self.send(window, cx);
    }

    /// Mid-turn, or not known yet to be done (`hosted.rs`).
    pub fn is_busy(&self) -> bool {
        self.thread.busy || self.catching_up()
    }

    /// Its CLI runs now (the Running page lists it; Stop there ends it).
    pub fn alive(&self) -> bool {
        self.ready()
    }

    /// The conversation as it stands, read-only (the Running page's viewer).
    pub fn thread(&self) -> &ChatThread {
        &self.thread
    }

    /// The chat's folder, as its tool steps leave it out (the Running page's viewer).
    pub fn folder(&self) -> String {
        self.setup.cwd.to_string_lossy().into_owned()
    }

    pub fn session_id(&self) -> Option<String> {
        self.thread
            .session_id
            .clone()
            .or_else(|| self.setup.session_id.clone())
    }

    /// The last thing the user sent, to send again after a switch at the limit.
    pub fn last_user_text(&self) -> Option<String> {
        self.thread.items.iter().rev().find_map(|i| match i {
            ChatItem::User { text, .. } => Some(text.clone()),
            _ => None,
        })
    }

    /// Stops the CLI (its conversation stays, to be resumed or moved).
    pub fn stop_session(&mut self) {
        if self.halt.cancel() {
            self.seed = self.halt.seed.take().or(self.seed.take());
        }
        self.halt.closed();
        self.end_cli();
        // The view on disk must not say that the CLI goes on.
        self.save();
    }

    /// Its CLI couldn't start or ended with an error; the next start clears it.
    pub fn crashed(&self) -> bool {
        self.exit.as_ref().is_some_and(|e| e.message.is_some())
    }

    /// The chat is closed: a turn that runs ends here, which its saved view says when the close
    /// is undone.
    pub fn close(&mut self) {
        if self.thread.busy {
            for e in wraithgrid_chat::interrupted_events() {
                self.thread.update(&e, now_ms());
            }
        }
        self.stop_session();
    }

    /// The Running page's Stop: as [`Self::stop_session`], and its turn ends here, since the
    /// process says nothing more. The next message starts it again.
    pub fn stop_from_page(&mut self, cx: &mut Context<Self>) {
        self.stop_session();
        if self.thread.busy {
            for e in wraithgrid_chat::interrupted_events() {
                self.apply(&e, cx);
            }
        }
        cx.notify();
    }

    /// A line across the chat ("Continued as home · 14:32") or a notice, saved with the view.
    pub fn add_notice(&mut self, level: ItemLevel, text: &str, cx: &mut Context<Self>) {
        self.thread.add_notice(level, text);
        self.save();
        cx.notify();
    }

    fn approve(&mut self, req_id: String, decision: ApprovalDecision, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            session.approve(&req_id, decision, None);
        }
        self.save();
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if self.thread.busy && (self.session.is_some() || self.halt.has_unsent()) {
            self.waiting.hold();
        }
        if self.stop_later() {
            return cx.notify();
        }
        match &self.session {
            Some(s) if s.interrupts_live() => s.interrupt(),
            _ => self.stop_by_ending(cx),
        }
        self.save();
        cx.notify();
    }

    /// The view is saved shortly after it changes, as the Electron app does.
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.save_due() {
            self.save();
        }
        self._save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |this, _| this.save());
        }));
    }

    fn markdown(&mut self, id: &str, text: &str, cx: &mut Context<Self>) -> Entity<TextViewState> {
        if let Some(state) = self.markdown.get(id) {
            let state = state.clone();
            // An extension of the text is parsed as an append, so streaming stays cheap.
            state.update(cx, |s, cx| s.set_text(text, cx));
            return state;
        }
        // Streamed words fade in as they come (#62); text already there shows at once.
        let state = cx.new(|cx| {
            TextViewState::markdown(text, cx).motion(
                // `.md-w` md-word: under the Animations speed, none with motion off.
                match crate::motion::ms(380) {
                    Some(fade) => TextViewMotion::default()
                        .with_stream_fade(fade)
                        .with_stream_fade_stagger(Duration::from_millis(16)),
                    None => TextViewMotion::default(),
                },
            )
        });
        self.markdown.insert(id.to_string(), state.clone());
        state
    }

    /// The box's placeholder for the chat's state (`Message Claude Code…`, `Starting…`).
    fn sync_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = if self.asking() {
            t!("Answer the questions above, or Skip to type instead…").to_string()
        } else if self.exit.is_none() && !self.ready() {
            t!("Starting…").to_string()
        } else {
            t!("Message {cli_label}…", cli_label = self.cli_label())
        };
        if self.x.placeholder != want {
            self.x.placeholder = want.clone();
            self.composer
                .update(cx, |c, cx| c.set_placeholder(want, window, cx));
        }
    }

    /// Back to the newest message, following it again.
    pub(super) fn follow_end(&mut self) {
        self.x.unstuck = false;
        self.list.set_follow_mode(FollowMode::Tail);
    }

    /// Keeps the list's entries in step with the conversation: appended items are spliced in
    /// (the old tail entry with them); a shorter or different conversation starts over.
    /// Changed rows in view are measured again every frame by the list itself.
    fn sync_list(&mut self) {
        let items = &self.thread.items;
        let want = items.len() + 1;
        let head = items.first().map(|i| i.id().to_string());
        let have = self.list.item_count();
        if head != self.list_head || want < have || have == 0 {
            self.list.reset(want);
            self.list_head = head;
            if !self.x.unstuck {
                self.list.set_follow_mode(FollowMode::Tail);
            }
        } else if want > have {
            self.list.splice(have - 1..have, want - have + 1);
            let now = std::time::Instant::now();
            self.fresh.retain(|_, at| now - *at < FRESH);
            for it in &self.thread.items[have - 1..] {
                self.fresh.insert(it.id().to_string(), now);
            }
        }
    }

    /// Plans the runs (`steps.rs`); rows that fold or open since the last frame are measured
    /// again where they are (the list keeps the rest).
    fn sync_plan(&mut self) {
        let open: std::collections::HashSet<String> = self
            .x
            .cards
            .opened
            .iter()
            .filter_map(|k| k.strip_prefix("run:").map(String::from))
            .collect();
        let cwd = self.setup.cwd.to_string_lossy();
        let home = wraithgrid_core::paths::home_dir();
        let home = home.to_string_lossy();
        // Up in the chat, nothing more folds until the reader is back at its end.
        if !self.x.unstuck {
            self.held = None;
        } else if self.held.is_none() {
            self.held = Some(self.plan.folds.clone());
        }
        let p = prefs::get();
        let mut o = steps::PlanOptions::new(self.thread.busy, &open, &cwd, &home);
        o.turn_started_at = self.thread.turn_started_at;
        o.thinking = steps::Thinking::parse(&p.thinking_view);
        o.fold = p.tool_view != "open";
        o.tool_calls = steps::ToolCalls::parse(&p.tool_calls);
        o.held = self.held.as_ref();
        self.plan = steps::plan_steps(&self.thread.items, &o);
        // Working at the run's end is its last node: the run's last row doesn't end the line.
        if self.working_shown() {
            if let Some(last) = self.plan.rows.iter().rposition(|r| !r.skip && !r.folded) {
                let r = &mut self.plan.rows[last];
                if r.run.is_some() {
                    r.end = false;
                    r.joined = true;
                }
            }
        }
        let now: Vec<bool> = self.plan.rows.iter().map(|r| r.folded).collect();
        let n = now.len().min(self.folded_prev.len());
        let mut i = 0;
        while i < n {
            if now[i] != self.folded_prev[i] {
                let start = i;
                while i < n && now[i] != self.folded_prev[i] {
                    i += 1;
                }
                self.list.remeasure_items(start..i);
            } else {
                i += 1;
            }
        }
        self.folded_prev = now;
    }

    /// One list entry: an item's row, or the tail. Rows sit in the reading column
    /// (`--chat-col`, 760px) centred in the pane, 12px apart; items that draw nothing take
    /// no room.
    fn list_entry(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let plan = self.plan.rows.get(ix).cloned().unwrap_or_default();
        let head = self.plan.heads.get(&ix).cloned();
        let row = if ix < self.thread.items.len() {
            let key = format!("{}-step-{ix}", self.pane_id);
            // A run's rows stay drawn while it folds shut.
            let drawn = match plan.run {
                Some(_) => crate::motion::folding(key.clone(), !plan.folded),
                None => !plan.folded,
            };
            let row = (drawn && !plan.skip)
                .then(|| self.transcript_row(ix, cx))
                .flatten()
                .map(|r| self.quote_flash(ix, r, cx));
            // A run's rows come in as it opens (`useFold`, `.cstep-in`).
            let row = match plan.run {
                Some(_) => {
                    let open = !plan.folded;
                    crate::motion::reveal(key, open && row.is_some(), move || div().children(row))
                }
                None => row,
            };
            let head = head.map(|h| self.run_line(ix, &h, cx));
            match (head, row) {
                (None, None) => None,
                (h, r) => Some(
                    div()
                        .flex()
                        .flex_col()
                        .children(h)
                        .children(r)
                        .into_any_element(),
                ),
            }
        } else {
            let working = self.working_line(cx);
            let tasks = self.background_tasks(cx);
            (working.is_some() || tasks.is_some()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(working)
                    .children(tasks)
                    .into_any_element()
            })
        };
        let Some(row) = row else {
            return div().into_any_element();
        };
        // A run's rows touch, so its timeline is one line; everything else is 12px apart.
        let tight = plan.joined;
        // An answer ends with the line its buttons show on, which is its gap.
        let answer = matches!(self.thread.items.get(ix), Some(ChatItem::Assistant { .. }));
        let gap = if answer { 0. } else { ROW_GAP };
        // A row that just arrived rises in (`.chat-it.enter`: chat-rise 0.22s ease-out); one
        // scrolled back into view later doesn't.
        let rising = self
            .thread
            .items
            .get(ix)
            .and_then(|it| self.fresh.get(it.id()).map(|at| (it.id().to_string(), *at)))
            .filter(|(_, at)| at.elapsed() < FRESH);
        let entry = div()
            .w_full()
            .flex()
            .justify_center()
            .px_5()
            .when(ix == 0, |d| d.pt_5())
            // Your message starts a new part of the chat.
            .when(
                ix > 0 && matches!(self.thread.items.get(ix), Some(ChatItem::User { .. })),
                |d| d.pt(cpx(12.)),
            )
            .child(
                div()
                    .w_full()
                    .max_w(prefs::lane())
                    .when(!tight, |d| d.pb(cpx(gap)))
                    .child(row),
            );
        match rising {
            // `.chat-it.enter` as refresh.css has it: refresh-rise, 4px over `--ui-time`
            // (190ms) on `--ui-ease` (0.22, 1, 0.36, 1).
            Some((id, _)) => crate::motion::rise(
                entry,
                SharedString::from(format!("rise-{id}")),
                190,
                4.,
                crate::motion::glide_ease(),
            )
            .into_any_element(),
            None => entry.into_any_element(),
        }
    }
}

impl EventEmitter<ChatViewEvent> for ChatView {}

impl Focusable for ChatView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cards::fit_verbs(window);
        let theme = cx.theme().clone();
        self.sync_placeholder(window, cx);
        // Following the answer: the end stays in view as it grows, and as the box, a question
        // or an approval takes room under it.
        self.sync_list();
        self.glide_step(window);
        self.sync_jump(window);
        self.sync_plan();
        self.sync_find(cx);
        let collapsed = self.box_collapsed(window, cx);
        self.step_box(collapsed, window, cx);
        self.sync_first_box(self.fold().folded(), cx);
        self.sync_memory();
        // While a list is open, a move of the box or pane draws again so it follows (#260).
        self.geo
            .watch
            .set(self.menu.is_some() || self.popover_open());
        self.sync_announce();
        let question = cards::question_card(self, window, cx);
        let viewer = self.image_viewer(window, cx);
        let empty = self.thread.items.is_empty();
        let view = cx.entity();
        let thread = list(self.list.clone(), move |ix, _, cx| {
            view.update(cx, |this, cx| this.list_entry(ix, cx))
        })
        .size_full();
        let jump = self.jump_button(cx);
        let footer = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .px_5()
            .child(
                div()
                    .w_full()
                    .max_w(prefs::lane_box())
                    .flex()
                    .flex_col()
                    .children(self.error_bar(cx))
                    .when(!self.x.queued.is_empty() || !self.waiting.is_empty(), |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("queued-{}", self.pane_id)))
                                .max_h(cpx(120.))
                                .overflow_y_scroll()
                                .children(self.queued_rows(cx))
                                .children(self.waiting_rows(cx)),
                        )
                    })
                    .children(question)
                    .children(cards::approval_bar(self, cx))
                    .children(denied::denied_bar(self, cx))
                    .children(denied::cant_ask_line(self, cx))
                    .children(self.stopped_bar(cx))
                    .children(self.memory_line(cx))
                    .children(self.task_line.clone())
                    .children(self.computer_line.clone())
                    .child(self.composer_box(window, cx)),
            );
        let find = self.find_bar(window, cx);
        let root = div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::viewer_key))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .child(self.geo.measure(place::Part::Pane));
        let root = if empty {
            // A new chat (`first.css`): the box a fifth down, the folder over it, rows under.
            self.first_screen(root, footer, window, cx)
        } else {
            let (footer, ghost) = self.first_glide(footer, window, cx);
            root.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(SharedString::from(format!("thread-{}", self.pane_id)))
                            .track_focus(&self.list_focus)
                            .on_key_down(cx.listener(Self::thread_key))
                            // Capture phase: the selectable text under the press keeps its own mouse-down.
                            .capture_any_mouse_down(cx.listener(Self::thread_mouse_down))
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::thread_mouse_up))
                            .flex_1()
                            .min_h(px(0.))
                            .relative()
                            .flex()
                            .flex_col()
                            .child(thread)
                            .child(self.glide_layer(cx)),
                    )
                    .children(jump)
                    .children(self.saved_note(cx))
                    .children(find),
            )
            .children(ghost)
            .child(footer)
        };
        let main = root
            // Files dropped anywhere in the chat are attached (#175), images like a paste.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.attach_paths(paths.paths(), cx)
            }))
            // A file of the Files tab is mentioned (#277).
            .on_drop(
                cx.listener(|this, f: &crate::files_view::DraggedFile, window, cx| {
                    this.mention_path(&f.path, window, cx)
                }),
            )
            .child(self.drop_veil(cx))
            .children(self.rewind_dialog(cx))
            .children(self.popover_scrim(window, cx))
            .children(self.reply_button(cx))
            .children(viewer)
            .child(self.announcer());
        match &self.side {
            // The side chat docks on the right of the whole chat (`.sc-panel`).
            Some((side, _)) => div()
                .size_full()
                .flex()
                .child(main.flex_1().min_w_0())
                .child(side.clone()),
            None => main,
        }
    }
}

impl ChatView {
    /// The error line over the box, with ×; it clears on the next turn or a restart.
    fn error_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.error.clone()?;
        let theme = cx.theme();
        Some(
            div()
                .id(SharedString::from(format!("error-{}", self.pane_id)))
                .role(Role::Alert)
                .aria_label(e.clone())
                .mx_2()
                .mt_2()
                .px(cpx(4.))
                .py(cpx(6.))
                .flex()
                .items_center()
                .gap_2()
                .border_t_1()
                .border_color(theme.foreground.opacity(0.08))
                .text_size(cpx(13.))
                .text_color(theme.danger)
                .child(ic::ic("Error", 14., theme.danger))
                .child(div().flex_1().min_w_0().child(e))
                .child(
                    div()
                        .id(SharedString::from(format!("error-x-{}", self.pane_id)))
                        .a11y_button(t!("Dismiss"))
                        .size(cpx(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(crate::tokens::r2())
                        .cursor_pointer()
                        .child(crate::motion::glow(
                            None,
                            theme.secondary,
                            crate::tokens::r2(),
                        ))
                        .child(ic::ic("Close", 12., theme.danger))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.error = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// "The agent stopped." with Restart, or "… is not signed in" with Sign in
    /// (`chat-bar`).
    fn stopped_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let pal = crate::page::pal(cx);
        let dens = crate::theme::density(cx);
        // A line of the chat under a hairline, not a box.
        let bar = |id: &str, _err: bool| {
            div()
                .id(SharedString::from(format!("{id}-{}", self.pane_id)))
                .role(Role::Status)
                .mx_2()
                .mt_2()
                .px(cpx(4.))
                .pt(cpx(8.))
                .pb(cpx(4.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(cpx(8.))
                .border_t_1()
                .border_color(theme.foreground.opacity(0.08))
                .text_size(cpx(13.))
                .text_color(theme.muted_foreground)
        };
        // `.btn` (parts.css): 32px × `--dens`, 0 13px, radius 8, `--fill` (hover `--fill2`),
        // 13px weight 500; `.btn.gh`: no fill, `--mu`, hover `--fill` with `--tx`.
        let button = |id: &str, label: &'static str, ghost: bool| {
            div()
                .id(SharedString::from(format!("{id}-{}", self.pane_id)))
                .a11y_button(label)
                .flex_none()
                .h(cpx(crate::tokens::CTL * dens))
                .px(cpx(11.))
                .flex()
                .items_center()
                .gap(cpx(6.))
                .rounded(crate::tokens::radius(crate::tokens::R2))
                .text_size(cpx(13.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .map(|d| {
                    if ghost {
                        d.text_color(pal.mu)
                            .hover(|d| d.bg(pal.fill).text_color(pal.tx))
                    } else {
                        d.text_color(pal.tx).bg(pal.fill).hover(|d| d.bg(pal.fill2))
                    }
                })
        };
        // The first screen says it itself ("<CLI> did not start", #237).
        let first = self.thread.items.is_empty();
        if let Some(stop) = self.exit.as_ref().filter(|s| !(first && s.spawn_error)) {
            let ported = chat_adapter_for(&self.setup.cli).is_some();
            let text = if stop.spawn_error {
                stop.message
                    .clone()
                    .unwrap_or_else(|| t!("The agent could not start.").into())
            } else {
                t!("The agent stopped.").into()
            };
            let detail = (!stop.spawn_error).then(|| stop.message.clone()).flatten();
            return Some(
                bar("stopped", true)
                    .child(
                        div()
                            .flex_1()
                            .min_w(cpx(180.))
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            // Its own box, or a path in it runs on under the buttons.
                            .child(div().min_w_0().max_w_full().child(text))
                            .when_some(detail, |d, m| {
                                d.child(
                                    // A long path wraps in the room the buttons leave.
                                    div()
                                        .min_w_0()
                                        .max_w_full()
                                        .font_family(crate::terminal::mono(cx))
                                        .child(m),
                                )
                            }),
                    )
                    .when(!stop.spawn_error, |d| {
                        let cli = self.cli_label();
                        let title = t!("{cli} stopped", cli = cli);
                        let log = format!(
                            "{title}\n{}",
                            stop.message.as_deref().unwrap_or(t!("No message."))
                        );
                        d.child(
                            button("report", t!("Report this"), true)
                                .child(t!("Report this"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(ChatViewEvent::Report {
                                        title: title.clone(),
                                        log: log.clone(),
                                    })
                                })),
                        )
                    })
                    .when(ported, |d| {
                        d.child(
                            button("restart", t!("Restart"), false)
                                .child(ic::ic("Restart", 14., theme.foreground))
                                .child(t!("Restart"))
                                .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
                        )
                    })
                    .into_any_element(),
            );
        }
        let account = self.current_choice().filter(|a| !a.signed_in)?.clone();
        Some(
            bar("signin", false)
                .child(div().flex_1().min_w_0().child(t!(
                    "{name} is not signed in. Sign in once, then come back.",
                    name = account.name
                )))
                .child(
                    button("signin-btn", t!("Sign in"), false)
                        .child(t!("Sign in"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ChatViewEvent::SignIn(account.id.clone()))
                        })),
                )
                .into_any_element(),
        )
    }

    /// The box (`cc`): the `/` menu over it; quotes, reports, files and images; the text;
    /// then the chips, send later, race, mic, attach, stop and send.
    fn composer_box(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        // `.cc-box` (parts.css over refresh.css): no border, radius 16 on `--panel`; a hairline
        // ring of `--edge` (0.5px dark, 1px light) and a soft drop shadow; focused, the ring is
        // `--ring` (the text at 50%).
        let focused = self.composer.read(cx).focus_handle(cx).is_focused(window);
        let edge = theme.foreground.opacity(0.1);
        // `.cc-box.listening`: the mic's colour (45% `--err` over `--line2`) while it hears you.
        let listening = self.voice.busy();
        let ring = if listening {
            crate::motion::mix(theme.input, theme.danger, 0.45)
        } else if focused {
            theme.foreground.opacity(0.28)
        } else {
            edge
        };
        // In a pane you aren't using, an empty box is one row (`refresh.css`): the text, attach,
        // stop and send; never with a draft, files, images, quotes or a voice note. It opens
        // and folds over a few frames (`box_fold.rs`).
        let collapsed = self.fold().folded();
        let (fa, pal) = (crate::theme::faint(cx), crate::page::pal(cx));
        let busy = self.thread.busy;
        // While it works, a message joins the turn unless it waits for its end.
        let waits = busy && !self.steers();
        let can_send = self.can_send(cx);
        let menu = self.menu_list(window, cx).or_else(|| {
            let n = self.drafts.stash.as_ref().map_or(0, |(l, _)| l.len());
            let place = self.menu_place(30. * n as f32 + 64., 420.);
            self.stash_menu(place.max_h, cx)
                .map(|m| self.box_popup(m, place, false))
        });
        let images = (!self.images.is_empty()).then(|| self.image_row(cx));
        div()
            .relative()
            .w_full()
            .pt_2()
            .pb_4()
            .child(
                div()
                    .id(SharedString::from(format!("composer-{}", self.pane_id)))
                    .w_full()
                    .map(|d| {
                        if collapsed {
                            d.py(cpx(2.)).pl(cpx(6.)).pr(cpx(8.)).flex().items_center()
                        } else {
                            d.pt(cpx(4.)).pb(cpx(6.)).px(cpx(6.)).flex().flex_col()
                        }
                    })
                    .map(|d| self.fold_box(d, window))
                    .gap_1()
                    .rounded(crate::tokens::radius(crate::tokens::R3))
                    .border_1()
                    .border_color(ring)
                    .bg(theme.popover)
                    // Its width for the narrow chips (`@container ccrow`), read after layout.
                    .relative()
                    .child({
                        let w = self.box_w.clone();
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                let now = f32::from(bounds.size.width) / crate::tokens::zoom();
                                let was = w.replace(now);
                                let narrow = extras::NARROW_CARD_BOX;
                                if (was <= 640.) != (now <= 640.)
                                    || (was <= 760.) != (now <= 760.)
                                    || (was <= narrow) != (now <= narrow)
                                    || (was <= extras::TIGHT_BOX) != (now <= extras::TIGHT_BOX)
                                {
                                    window.refresh();
                                }
                            },
                        )
                        .absolute()
                        .size_full()
                    })
                    .child(self.geo.measure(place::Part::Box))
                    // Claude's questions are open above: the box dims; it still works.
                    .when(self.asking(), |d| d.opacity(0.6))
                    // Files dragged over the box: its ring in `--fa` (`.cc.drop .cc-box`); the
                    // whole chat takes the drop.
                    .drag_over::<ExternalPaths>(move |d, _, _, _| d.border_color(fa))
                    .drag_over::<crate::files_view::DraggedFile>(move |d, _, _, _| {
                        d.border_color(fa)
                    })
                    .children(self.quote_cards(cx))
                    .children(self.note_chips(cx))
                    .children(self.file_chips(cx))
                    .children(images)
                    .children(self.left_out_line(cx))
                    .children(self.voice_bar(cx))
                    .child(
                        div()
                            .capture_key_down(cx.listener(Self::composer_key))
                            // The box binds these keys as actions; the menus, history, modes
                            // and image paste take them first.
                            .capture_action(cx.listener(|this, _: &input::MoveUp, window, cx| {
                                if this.composer_nav("up", window, cx) {
                                    cx.stop_propagation();
                                }
                            }))
                            .capture_action(cx.listener(|this, _: &input::MoveDown, window, cx| {
                                if this.composer_nav("down", window, cx) {
                                    cx.stop_propagation();
                                }
                            }))
                            .capture_action(cx.listener(
                                |this, _: &input::IndentInline, window, cx| {
                                    if this.composer_nav("tab", window, cx) {
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .capture_action(cx.listener(|this, _: &input::Escape, window, cx| {
                                if this.composer_nav("escape", window, cx) {
                                    cx.stop_propagation();
                                }
                            }))
                            .capture_action(cx.listener(|this, _: &input::OutdentInline, _, cx| {
                                if this.menu.is_none() {
                                    this.cycle_mode(cx);
                                }
                                cx.stop_propagation();
                            }))
                            .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                                if this.paste_image(cx) {
                                    cx.stop_propagation();
                                }
                            }))
                            .relative()
                            .when(collapsed, |d| d.flex_1().min_w_0())
                            // `.cc textarea`: `--chat-size`.
                            .text_size(cpx(prefs::chat_size(cx)))
                            .child(Textarea::new(&self.composer).appearance(false))
                            .child(self.geo.measure(place::Part::Text))
                            .map(|d| self.fold_text(d, window)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(collapsed, |d| d.flex_none())
                            .when(!collapsed, |d| {
                                let mut extras = self.more_buttons(cx);
                                extras.push(self.mic_button(cx));
                                let choices = self.fold_control(self.choices_row(cx), true, cx);
                                let tight = (1. ..=extras::TIGHT_BOX).contains(&self.box_w.get());
                                d.when(tight, |d| d.flex_wrap())
                                    .child(if tight {
                                        div().w_full().flex().child(choices).into_any_element()
                                    } else {
                                        choices
                                    })
                                    .child(div().flex_1())
                                    .children(
                                        self.memory_meter(cx)
                                            .map(|m| self.fold_control(m, false, cx)),
                                    )
                                    .child(self.fold_extras(extras, cx))
                            })
                            // What only the open box has comes first (later, race, mic), so
                            // attach, stop and send keep their place as it opens.
                            .child(self.attach_button(cx))
                            .when(busy, |d| {
                                // `.cc-btn.stop`: 30px round on `--fill2` in `--tx`; no pop.
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("stop-{}", self.pane_id)))
                                        .a11y_button(t!("Stop (Esc)"))
                                        .flex_none()
                                        .self_end()
                                        .size(cpx(box_fold::BTN))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .bg(pal.fill2)
                                        .cursor_pointer()
                                        .child(crate::motion::glow(
                                            None,
                                            theme.selection,
                                            cpx(9999.),
                                        ))
                                        .tooltip(|window, cx| {
                                            crate::tooltip::tip(t!("Stop (Esc)")).build(window, cx)
                                        })
                                        .child(
                                            div()
                                                .size(cpx(10.))
                                                .rounded(cpx(2.))
                                                .bg(theme.foreground),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                                )
                            })
                            .child({
                                // While a turn runs, the message waits its turn (Queue).
                                // `.cc-btn.send`: 30px round, `--solid` with `--on-solid`
                                // (hover `--solid-h`); disabled `--tx` at 10% with a `--fa` arrow.
                                let (bg, fg) = if can_send {
                                    (pal.solid, pal.on_solid)
                                } else {
                                    (theme.foreground.opacity(0.1), fa)
                                };
                                div()
                                    .id(SharedString::from(format!("send-{}", self.pane_id)))
                                    .a11y_button(t!("Send (Enter)"))
                                    .flex_none()
                                    .self_end()
                                    .size(cpx(box_fold::BTN))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(bg)
                                    .when(can_send, |d| {
                                        d.cursor_pointer().child(crate::motion::glow(
                                            None,
                                            pal.solid_hover,
                                            cpx(9999.),
                                        ))
                                    })
                                    .tooltip(move |window, cx| {
                                        crate::tooltip::tip(if waits {
                                            t!("Queue message (Enter)")
                                        } else {
                                            t!("Send (Enter)")
                                        })
                                        .build(window, cx)
                                    })
                                    .child(ic::ic("ArrowUp", 16., fg))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.send(window, cx)),
                                    )
                            })
                            .map(|d| self.fold_row(d, window)),
                    )
                    .children(self.voice_recorder(cx)),
            )
            .children(menu)
            .into_any_element()
    }

    /// The `/`, `$` or `@` menu, over the box (`SlashMenu`): group headings on a bare `/`,
    /// argument hints and sources, "No command matches" when nothing does.
    fn menu_list(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        // About how tall it wants to be: 32px a row (50 with a source pill), 26 a heading.
        let mut want = 12. + if menu.items.is_empty() { 36. } else { 0. };
        let theme = cx.theme().clone();
        let fa = crate::theme::faint(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut selected_row = 0;
        if menu.items.is_empty() {
            let what = match menu.sigil {
                '$' => "skill",
                '@' => "file",
                _ => "command",
            };
            // `.slash-none`: 10px, 12.5px `--fa`.
            rows.push(
                div()
                    .p(cpx(10.))
                    .text_size(cpx(13.))
                    .text_color(fa)
                    .child(t!(
                        "No {what} matches “{sigil}{query}”.",
                        what = what,
                        sigil = menu.sigil,
                        query = menu.query
                    ))
                    .into_any_element(),
            );
        }
        for (i, item) in menu.items.iter().enumerate() {
            let head = (menu.query.is_empty() && (i == 0 || menu.items[i - 1].group != item.group))
                .then(|| item.group.label());
            want += if item.source.is_some() || item.saved.is_some() {
                50.
            } else {
                32.
            };
            if let Some(head) = head {
                want += 26.;
                // `.slash-hd`: 8px 10px 4px, 11.5px `--fa` at 500.
                rows.push(
                    div()
                        .pt(cpx(8.))
                        .px(cpx(10.))
                        .pb(cpx(4.))
                        .text_size(cpx(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fa)
                        .child(head)
                        .into_any_element(),
                );
            }
            if i == menu.selected {
                selected_row = rows.len();
            }
            let on = i == menu.selected;
            rows.push(
                div()
                    .id(SharedString::from(format!("menu-{i}")))
                    .role(Role::ListItem)
                    .aria_label(item.shown())
                    .aria_selected(on)
                    .when(on, |d| d.aria_active_descendant())
                    // `.slash-it`: 7px 10px, radius 9, 13px; the current one on `--sel` with
                    // its name in `--acct`. The name, then the source pill (and the
                    // description under them), or the description beside the name.
                    .py(cpx(7.))
                    .px(cpx(10.))
                    .flex()
                    .flex_col()
                    .gap(cpx(2.))
                    .rounded(crate::tokens::r3())
                    .text_size(cpx(13.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme.selection))
                    .child({
                        let name = div()
                            .flex_none()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if on { theme.link } else { theme.foreground })
                            .child(item.shown())
                            .when(!item.argument_hint.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_color(fa)
                                        .font_weight(FontWeight::NORMAL)
                                        .child(format!(" {}", item.argument_hint)),
                                )
                            });
                        let desc = div()
                            .min_w_0()
                            .truncate()
                            .text_size(cpx(12.))
                            .text_color(fa)
                            .child(item.description.clone());
                        let mark = (item.group == SlashGroup::File).then(|| {
                            let path = item.name.trim_end_matches('/');
                            let name = path.rsplit('/').next().unwrap_or(path);
                            if path.len() < item.name.len() {
                                crate::file_icons::folder(name, false, 16., fa)
                            } else {
                                crate::file_icons::file(name, 16., fa)
                            }
                        });
                        let line = div()
                            .flex()
                            .map(|d| match mark {
                                Some(m) => d.items_center().child(m),
                                None => d.items_baseline(),
                            })
                            .gap(cpx(8.))
                            .child(name);
                        match item.source.clone() {
                            // `.slash-src`: a pill on `--raise`, 0 6px, 11px/18px `--mu`.
                            Some(src) => div()
                                .flex()
                                .flex_col()
                                .gap(cpx(2.))
                                .child(
                                    line.child(
                                        div()
                                            .flex_none()
                                            .px(cpx(6.))
                                            .rounded_full()
                                            .bg(theme.muted)
                                            .text_size(cpx(12.))
                                            .line_height(cpx(18.))
                                            .text_color(theme.muted_foreground)
                                            .child(src),
                                    ),
                                )
                                .child(desc),
                            None => line.child(div().flex_1().min_w_0().child(desc)),
                        }
                    })
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(m) = this.menu.as_mut().filter(|m| m.selected != i) {
                            m.selected = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(m) = this.menu.as_mut() {
                            m.selected = i;
                        }
                        this.accept_menu(window, cx);
                    }))
                    .into_any_element(),
            );
        }
        self.menu_scroll.scroll_to_item(selected_row);
        // `.slash`: min(340px, 55vh), and never past the pane: over the box, or under it
        // when there is more room there (#260).
        let place = self.menu_place(
            want,
            f32::from(window.viewport_size().height * 0.55).min(340.),
        );
        Some(
            self.box_popup(
                div()
                    .id(SharedString::from(format!("menu-list-{}", self.pane_id)))
                    .role(Role::List)
                    .aria_label(if menu.sigil == '@' {
                        t!("Files")
                    } else {
                        t!("Commands")
                    })
                    .occlude()
                    // 6px in, the pop frame (radius 12, an `--edge` hairline, the pop
                    // shadow) on `--panel`.
                    .max_h(px(place.max_h))
                    .overflow_y_scroll()
                    .track_scroll(&self.menu_scroll)
                    .p(cpx(6.))
                    .rounded(crate::tokens::r3())
                    .border_1()
                    .border_color(theme.foreground.opacity(0.1))
                    .bg(theme.popover)
                    .shadow(pickers::pop_shadow(cx))
                    .flex()
                    .flex_col()
                    .children(rows),
                place,
                true,
            ),
        )
    }

    fn image_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let thumbs = self.images.iter().enumerate().map(|(i, (_, image))| {
            div()
                .id(SharedString::from(format!("thumb-{i}")))
                .a11y_button(t!(
                    "Preview image {i} of {images}",
                    i = i + 1,
                    images = self.images.len()
                ))
                .relative()
                // `.cc-img` (parts.css): 56px, no border, radius 8 on `--fill`.
                .size(cpx(56.))
                .rounded(crate::tokens::r2())
                .overflow_hidden()
                .bg(theme.foreground.opacity(0.06))
                .cursor_pointer()
                // A click previews it (#163); × only removes.
                .on_click(cx.listener(move |this, _, window, cx| {
                    let all = this.images.iter().map(|(_, i)| i.clone()).collect();
                    this.open_viewer(all, i, window, cx)
                }))
                .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                .child(
                    div()
                        .id(SharedString::from(format!("unattach-{i}")))
                        .a11y_button(t!("Remove image"))
                        // `.cc-img-x`: an 18px circle 3px in, black at 65%, a white 10px ×.
                        .absolute()
                        .top(cpx(3.))
                        .right(cpx(3.))
                        .size(cpx(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(black().opacity(0.65))
                        .cursor_pointer()
                        .child(ic::ic("Close", 10., white()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if i < this.images.len() {
                                this.images.remove(i);
                            }
                            this.att.left_out = 0;
                            cx.notify();
                        })),
                )
        });
        // Twenty wrap into rows, two in view, then scroll: the box stays on screen (#206).
        div()
            .id(SharedString::from(format!("thumbs-{}", self.pane_id)))
            .flex()
            .flex_wrap()
            .gap_2()
            .max_h(cpx(56. * 2. + 8.))
            .overflow_y_scroll()
            .children(thumbs)
            .into_any_element()
    }
}

/// The chat crate's limits in the usage crate's terms (the same shape).
fn usage_limits(l: &wraithgrid_chat::AccountLimits) -> wraithgrid_usage::model::AccountLimits {
    let w = |w: Option<wraithgrid_chat::UsageWindow>| {
        w.map(|w| wraithgrid_usage::model::UsageWindow {
            utilization: w.utilization,
            resets_at: w.resets_at as i64,
        })
    };
    wraithgrid_usage::model::AccountLimits {
        five_hour: w(l.five_hour),
        seven_day: w(l.seven_day),
        at: l.at,
    }
}

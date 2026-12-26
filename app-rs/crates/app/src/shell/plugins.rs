//! Plugins in the window (#290, ADR 0007, `beekumi-plugins`): they are started here, told what
//! the window shows (`World`) and what happens in it, and what one asks for is done here: a
//! notice, a link, a text by the open chat's box. Each runs on a thread of its own; what it says
//! comes as a job, between two frames.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use beekumi_chat::said::{said, SAID_MAX};
use beekumi_chat::{views, ChatStatus, ChatThread};
use beekumi_core::config::Config;
use beekumi_core::paths::{
    current_user_data_dir, home_dir, new_worktrees_root, resolve_user_path, worktrees_root,
};
use beekumi_core::types::PaneView;
use beekumi_i18n::t;
use beekumi_plugins::{
    Chat, Desk, Entry, Event, Happened, Installed, Message, Node, Out, Plugins, Project, Source,
    Tool, World,
};
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use super::{Modal, Shell};
use crate::chat_view::plugins::PluginCommand;
use crate::dialogs::{ChoiceDialog, ChoiceEvent, Palette, PaletteCommand};
use crate::plugins_view::{PluginsEvent, PluginsView};

/// How often the plugins' picture of the window is looked over; what happens in a chat is told
/// at once.
const LOOK: Duration = Duration::from_secs(1);
/// How often a plugin's own folder is looked at, while there is one.
const FOLDERS: Duration = Duration::from_secs(2);
/// How often the catalog is read for blocked builds and updates, while one of its plugins is in.
const CATALOG: Duration = Duration::from_secs(12 * 60 * 60);
/// The tag of a plugin's notice: a click opens Settings → Plugins.
pub(super) const NOTICE: &str = "plugins";

/// The plugins, for every window, Settings and the side panel.
pub struct Hub {
    pub plugins: Arc<Plugins>,
    /// What each running plugin put in its side panel last.
    panels: BTreeMap<String, Vec<Node>>,
    /// Newer versions the last look at the catalog found.
    pub updates: Vec<Entry>,
    /// The project in front, to say when it is another one.
    project: String,
}

struct PluginHub(Entity<Hub>);

impl Global for PluginHub {}

/// None beside a running Electron app, and in tests.
pub fn hub(cx: &App) -> Option<Entity<Hub>> {
    cx.try_global::<PluginHub>().map(|h| h.0.clone())
}

impl Hub {
    pub fn panel(&self, id: &str) -> Option<&Vec<Node>> {
        self.panels.get(id)
    }

    pub fn get(&self, id: &str) -> Option<Installed> {
        self.plugins
            .list()
            .into_iter()
            .find(|p| p.manifest.id == id)
    }

    /// The running plugins with a side panel: id, title and icon.
    pub fn with_panel(&self) -> Vec<(String, String, String)> {
        (self.plugins.list().into_iter())
            .filter(|p| p.running)
            .filter_map(|p| {
                let panel = p.manifest.panel.as_ref()?;
                Some((
                    p.manifest.id.clone(),
                    panel.title.clone(),
                    panel.icon.clone(),
                ))
            })
            .collect()
    }

    pub fn commands(&self) -> Vec<PluginCommand> {
        (self.plugins.list().iter())
            .filter(|p| p.running)
            .flat_map(|p| {
                let m = &p.manifest;
                m.commands.iter().map(|c| PluginCommand {
                    plugin: m.id.clone(),
                    from: m.name.clone(),
                    id: c.id.clone(),
                    title: c.title.clone(),
                    description: c.description.clone(),
                })
            })
            .collect()
    }
}

/// What the plugins' threads see of the window. Neither call waits for it.
struct Ui {
    jobs: UnboundedSender<(String, Out)>,
    chats: PathBuf,
}

impl Desk for Ui {
    fn said(&self, chat: &str, last: usize) -> Vec<Message> {
        let thread = ChatThread::parse(views::load_view(&self.chats, chat).as_deref());
        let mut all = messages(&thread);
        all.split_off(all.len().saturating_sub(last))
    }

    fn tell(&self, plugin: &str, out: Out) {
        let _ = self.jobs.unbounded_send((plugin.to_string(), out));
    }
}

/// The conversation without the app's own lines and the handoff's (they name accounts).
fn messages(thread: &ChatThread) -> Vec<Message> {
    (said(&thread.items, SAID_MAX, true).into_iter())
        .filter(|m| matches!(m.role, "user" | "assistant"))
        .map(|m| Message {
            role: m.role,
            text: m.text,
            at: m.at,
            tools: (m.steps.into_iter())
                .map(|s| Tool {
                    name: s.tool,
                    what: s.what,
                    output: s.output,
                })
                .collect(),
        })
        .collect()
}

/// The places no plugin gets, whatever project holds them (ADR 0007, section 5).
fn never(c: &Config) -> Vec<PathBuf> {
    let home = home_dir();
    let mut out: Vec<PathBuf> = [
        ".claude",
        ".claude.json",
        ".codex",
        ".gemini",
        ".antigravity",
        ".qwen",
        ".cursor",
        ".copilot",
        ".config/opencode",
        ".local/share/opencode",
        ".config/github-copilot",
        ".beekumi",
        ".wraithgrid",
        ".ssh",
        ".gnupg",
        ".aws",
        ".azure",
        ".kube",
        ".docker",
        ".password-store",
        ".config/gcloud",
        ".config/gh",
        ".local/share/keyrings",
        "Library/Keychains",
        "AppData/Roaming/Microsoft",
        "AppData/Local/Microsoft/Credentials",
        "AppData/Local/Microsoft/Vault",
    ]
    .iter()
    .map(|p| home.join(p))
    .collect();
    out.push(current_user_data_dir());
    out.extend((c.accounts.iter()).map(|a| resolve_user_path(&a.config_dir, &home)));
    let vars = beekumi_core::agent_cli::config_dir_vars();
    out.extend((vars.iter()).filter_map(|v| std::env::var_os(v).map(PathBuf::from)));
    out.retain(|p| p.is_absolute() && *p != home);
    out
}

fn state(s: Option<ChatStatus>) -> &'static str {
    match s {
        Some(ChatStatus::Running | ChatStatus::Background) => "running",
        Some(ChatStatus::Approval) => "approval",
        _ => "idle",
    }
}

impl Shell {
    fn plugin_world(&self, cx: &App) -> World {
        let c = self.config();
        let home = home_dir();
        let chosen = beekumi_core::prefs::text(&c.settings.prefs, "worktreeFolder");
        let mut open = vec![worktrees_root(&home)];
        open.extend(new_worktrees_root(&home, chosen).ok());
        open.dedup();
        let chats = c.workspaces.iter().flat_map(|w| {
            (w.panes.iter())
                .filter(|p| p.view == PaneView::Chat && !self.as_terminal.contains(&p.id))
                .map(|p| Chat {
                    id: p.id.clone(),
                    project: w.id.clone(),
                    title: p.title.clone(),
                    state: state(self.chat_states.get(&p.id)),
                })
        });
        World {
            app: crate::runtime::APP_VERSION.into(),
            language: beekumi_i18n::lang().code().into(),
            dark: cx.theme().mode.is_dark(),
            projects: (c.workspaces.iter())
                .map(|w| Project {
                    id: w.id.clone(),
                    name: w.name.clone(),
                    dir: (w.machine_id.is_none() && !w.folder.is_empty())
                        .then(|| resolve_user_path(&w.folder, &home)),
                })
                .collect(),
            chats: chats.collect(),
            never: never(c),
            open,
        }
    }

    /// Reads the plugins and starts those that are on, on a thread of their own.
    pub fn start_plugins(&mut self, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        let data = current_user_data_dir();
        let (jobs, mut rx) = unbounded();
        let desk = Arc::new(Ui {
            jobs,
            chats: data.join("chats"),
        });
        let fetch = Box::new(beekumi_themes::ureq_fetch);
        let plugins = Plugins::open(
            data.join("plugins"),
            crate::runtime::APP_VERSION,
            desk,
            fetch,
        );
        plugins.set_world(self.plugin_world(cx));
        let hub = cx.new(|_| Hub {
            plugins: plugins.clone(),
            panels: BTreeMap::new(),
            updates: Vec::new(),
            project: self.config().active_workspace.clone(),
        });
        // Before the first window is drawn: a plugin's theme may be the one chosen.
        take_themes(&plugins);
        cx.set_global(PluginHub(hub));
        let lead = self.lead();
        cx.spawn(async move |_, cx| {
            while let Some((plugin, out)) = rx.next().await {
                let _ = lead.update(cx, |s, cx| s.plugin_said(&plugin, out, cx));
            }
        })
        .detach();
        let lead = self.lead();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(LOOK).await;
            let _ = lead.update(cx, |s, cx| s.look_for_plugins(cx));
        })
        .detach();
        let of_folder = plugins.clone();
        let _ = std::thread::Builder::new()
            .name("wg-plugins".into())
            .spawn(move || {
                plugins.start_all();
                loop {
                    std::thread::sleep(FOLDERS);
                    of_folder.look_at_folders();
                }
            });
        self.watch_catalog(cx);
    }

    /// Reads the catalog now and then: a blocked build is turned off, and Settings offers
    /// newer versions. Only for someone with a plugin of the catalog, and with update checks on.
    fn watch_catalog(&mut self, cx: &mut Context<Self>) {
        let lead = self.lead();
        cx.spawn(async move |_, cx| loop {
            let on = lead.update(cx, |s, _| s.config().settings.check_updates_on_launch);
            let plugins = cx.update(|cx| hub(cx).map(|h| h.read(cx).plugins.clone()));
            if let (Ok(true), Some(plugins)) = (on, plugins.filter(|p| p.uses_catalog())) {
                let found = cx
                    .background_spawn(async move { plugins.catalog().map(|c| plugins.updates(&c)) })
                    .await;
                if let Ok(found) = found {
                    cx.update(|cx| {
                        let Some(hub) = hub(cx) else { return };
                        hub.update(cx, |h, cx| {
                            h.updates = found;
                            cx.notify();
                        })
                    });
                }
            }
            cx.background_executor().timer(CATALOG).await;
        })
        .detach();
    }

    /// The plugins' picture of the window again, and what changed in it: chats that came or
    /// went, another project in front.
    fn look_for_plugins(&mut self, cx: &mut Context<Self>) {
        let Some(hub) = hub(cx) else { return };
        let plugins = hub.read(cx).plugins.clone();
        let (before, now) = (plugins.world(), self.plugin_world(cx));
        let project = self.config().active_workspace.clone();
        let at = beekumi_usage::now_ms();
        let mut events = Vec::new();
        if hub.read(cx).project != project {
            events.push(Happened {
                event: Event::ProjectChanged,
                chat: None,
                project: project.clone(),
                at,
            });
            hub.update(cx, |h, _| h.project = project);
        }
        if before == now && events.is_empty() {
            return;
        }
        let gone = |of: &World, c: &Chat| !of.chats.iter().any(|o| o.id == c.id);
        let told = |event, c: &Chat| Happened {
            event,
            chat: Some(c.id.clone()),
            project: c.project.clone(),
            at,
        };
        let opened = now.chats.iter().filter(|c| gone(&before, c));
        events.extend(opened.map(|c| told(Event::ChatOpened, c)));
        let closed = before.chats.iter().filter(|c| gone(&now, c));
        events.extend(closed.map(|c| told(Event::ChatClosed, c)));
        plugins.set_world(now);
        events.iter().for_each(|e| plugins.event(e));
    }

    /// A chat's turn ended, or it waits for an approval.
    pub(super) fn tell_plugins(
        &mut self,
        pane_id: &str,
        from: Option<ChatStatus>,
        to: ChatStatus,
        cx: &mut Context<Self>,
    ) {
        let Some(hub) = hub(cx) else { return };
        let worked = matches!(from, Some(ChatStatus::Running | ChatStatus::Background));
        let event = match to {
            ChatStatus::Approval if from != Some(ChatStatus::Approval) => Event::ApprovalNeeded,
            ChatStatus::Idle if worked => Event::TurnFinished,
            _ => return,
        };
        let plugins = hub.read(cx).plugins.clone();
        if !(plugins.list().iter()).any(|p| p.running && p.manifest.events.contains(&event)) {
            return;
        }
        plugins.set_world(self.plugin_world(cx));
        let c = self.config();
        let Some(ws) = (c.workspaces.iter()).find(|w| w.panes.iter().any(|p| p.id == pane_id))
        else {
            return;
        };
        let what = Happened {
            event,
            chat: Some(pane_id.to_string()),
            project: ws.id.clone(),
            at: beekumi_usage::now_ms(),
        };
        // It may read the answer: the saved view has it once it is written.
        let view = self.chats.get(pane_id);
        cx.defer(move |cx| {
            if let Some(view) = view {
                view.read(cx).save();
            }
            plugins.event(&what);
        });
    }

    fn plugin_said(&mut self, plugin: &str, out: Out, cx: &mut Context<Self>) {
        let Some(hub) = hub(cx) else { return };
        let name = (hub.read(cx).get(plugin))
            .map_or_else(|| plugin.to_string(), |p| p.manifest.name.clone());
        match out {
            Out::Panel(nodes) => hub.update(cx, |h, cx| {
                h.panels.insert(plugin.to_string(), nodes);
                cx.notify();
            }),
            Out::Changed => self.plugins_changed(plugin, cx),
            Out::Notify(text) => self.plugin_notice(name, text, cx),
            Out::Refused(why) => self.toast_in_front(NOTICE, name, why, cx),
            Out::OpenLink { url, known: true } => cx.open_url(&url),
            Out::OpenLink { url, known: false } => self.ask_to_open(name, url, cx),
            Out::Draft(text) => self.plugin_text(name, text, cx),
        }
    }

    /// One started, stopped, came or went: its commands and themes with it.
    pub(super) fn plugins_changed(&mut self, plugin: &str, cx: &mut Context<Self>) {
        let Some(hub) = hub(cx) else { return };
        hub.update(cx, |h, cx| {
            if !h.get(plugin).is_some_and(|p| p.running) {
                h.panels.remove(plugin);
            }
            cx.notify();
        });
        crate::chat_view::plugins::sync(hub.read(cx).commands());
        if take_themes(&hub.read(cx).plugins) {
            let settings = self.config().settings.clone();
            crate::theme_editor::apply_settings(&settings, None, cx);
            cx.refresh_windows();
        }
        cx.notify();
    }

    /// `notify`: under the plugin's name, and not in the quiet hours.
    fn plugin_notice(&mut self, name: String, text: String, cx: &mut Context<Self>) {
        let c = self.config();
        let prefs = crate::sounds::prefs(&c.settings.prefs);
        if crate::sounds::is_quiet(&prefs, crate::sounds::local_minutes()) {
            return;
        }
        if self.in_front() {
            return self.toast_in_front(NOTICE, name, text, cx);
        }
        if c.settings.notify_panes {
            cx.show_system_notification(SystemNotification {
                tag: NOTICE.into(),
                title: name.into(),
                body: text.into(),
                actions: vec![],
            });
        }
    }

    /// The window in front does `f`, once this shell isn't borrowed.
    fn in_front_window(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) {
        let lead = self.lead();
        cx.defer(move |cx| {
            if let Some((shell, window)) = lead.open() {
                let _ = window.update(cx, |_, window, cx| {
                    shell.update(cx, |s, cx| f(s, window, cx))
                });
            }
        });
    }

    /// A link to somewhere the user didn't agree to: the whole address first.
    fn ask_to_open(&mut self, name: String, url: String, cx: &mut Context<Self>) {
        self.in_front_window(cx, move |this, window, cx| {
            // Something else asks already: it isn't put aside for a plugin.
            if this.modal.is_some() {
                return;
            }
            let title = t!("{plugin} wants to open a page", plugin = name);
            let choices = vec![(
                "open".to_string(),
                t!("Open in the browser").to_string(),
                String::new(),
            )];
            let dialog = cx.new(|_| ChoiceDialog::new(title, url.clone(), choices, t!("Cancel")));
            cx.subscribe_in(&dialog, window, move |this, _, e, window, cx| {
                if let ChoiceEvent::Pick(_) = e {
                    cx.open_url(&url);
                }
                this.close_modal(window, cx);
            })
            .detach();
            this.modal = Some(Modal::Choice(dialog));
            cx.notify();
        });
    }

    /// `draft`: by the box of the chat in front, never sent.
    fn plugin_text(&mut self, name: String, text: String, cx: &mut Context<Self>) {
        self.in_front_window(cx, move |this, window, cx| {
            let chat = this.focused.as_ref().and_then(|id| this.chats.get(id));
            match chat {
                Some(chat) => {
                    chat.update(cx, |v, cx| v.add_plugin_text(&name, &text, window, cx));
                }
                None => {
                    let line = t!("Open a chat first: its text goes by the message box.");
                    this.show_toast(NOTICE, name, line.into(), cx)
                }
            }
        });
    }

    /// Runs a plugin's command, from the palette or a chat's `/` menu.
    pub(super) fn run_plugin(&mut self, plugin: &str, command: &str, cx: &mut Context<Self>) {
        let Some(hub) = hub(cx) else { return };
        if !hub.read(cx).plugins.command(plugin, command) {
            let name = (hub.read(cx).get(plugin))
                .map_or_else(|| plugin.to_string(), |p| p.manifest.name.clone());
            self.show_toast(NOTICE, name, t!("It isn’t running.").into(), cx);
        }
    }

    /// The palette's "Plugins": the running ones' commands and panels.
    pub(super) fn add_plugin_commands(&self, palette: &Entity<Palette>, cx: &mut Context<Self>) {
        let Some(hub) = hub(cx) else { return };
        let commands = hub.read(cx).commands();
        let mut rows: Vec<(String, String, PaletteCommand)> = (hub.read(cx).with_panel())
            .into_iter()
            .map(|(id, title, _)| {
                let name = hub.read(cx).get(&id).map(|p| p.manifest.name.clone());
                (
                    t!("Open panel: {name}", name = title),
                    name.unwrap_or_default(),
                    PaletteCommand::PluginPanel(id),
                )
            })
            .collect();
        rows.extend(commands.into_iter().map(|c| {
            let detail = match c.description.as_str() {
                "" => c.from,
                more => format!("{} · {more}", c.from),
            };
            let run = PaletteCommand::Plugin {
                plugin: c.plugin,
                command: c.id,
            };
            (c.title, detail, run)
        }));
        palette.update(cx, |p, _| p.add_plugins(rows));
    }

    pub(super) fn show_plugins_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        let Some(settings) = self.settings_for_page(window, cx) else {
            return;
        };
        let view = cx.new(|cx| PluginsView::new(window, cx));
        cx.subscribe_in(
            &view,
            window,
            |this, _, e: &PluginsEvent, window, cx| match e {
                PluginsEvent::Mods => this.open_mods(window, cx),
                PluginsEvent::OpenPanel(id) => {
                    this.drop_settings(cx);
                    this.close_modal(window, cx);
                    this.open_plugin_panel(id, window, cx);
                }
            },
        )
        .detach();
        settings.update(cx, |s, cx| s.show_plugins(view, cx));
        cx.notify();
    }
}

/// True when the themes to choose from changed.
fn take_themes(plugins: &Plugins) -> bool {
    let named = plugins.themes().into_iter().map(|(plugin, mut t)| {
        t.theme.author = Some(plugin);
        t
    });
    beekumi_themes::set_plugin_themes(named.collect())
}

/// Whether a plugin comes from a folder on this computer.
pub fn is_local(p: &Installed) -> bool {
    matches!(p.source, Source::Folder { .. })
}

#[cfg(test)]
mod tests {
    use super::{messages, never};
    use beekumi_chat::ChatThread;
    use core::prelude::v1::test;

    #[test]
    fn account_folders_and_our_own_data_are_never_reached() {
        let c = beekumi_core::config::default_config();
        let home = beekumi_core::paths::home_dir();
        let all = never(&c);
        for p in [
            ".claude",
            ".codex",
            ".beekumi",
            ".wraithgrid",
            ".ssh",
            ".gnupg",
        ] {
            assert!(all.contains(&home.join(p)), "{p}");
        }
        assert!(all.contains(&beekumi_core::paths::current_user_data_dir()));
        assert!(!all.contains(&home));
    }

    #[test]
    fn only_what_was_said_is_handed_out() {
        let mut t = ChatThread::new();
        t.add_user_message("hello", 0, 1);
        t.add_notice(
            beekumi_chat::ItemLevel::Info,
            "Continued as work@example.com",
        );
        let all = messages(&t);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].role, all[0].text.as_str()), ("user", "hello"));
    }
}

//! Chats driven from a messenger (#288, `wraithgrid-bots`): what a bot asks of the window. The
//! bots run on threads of their own; each request comes here as a job, runs between two frames
//! and is answered, through what the window and the command line use themselves: a new chat as
//! `wraithgrid new --chat` opens one, stop, approvals and answers as web access gives them, and
//! another account as the chip under the chat does.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wraithgrid_i18n::{mark, t, tr};

use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt as _;
use gpui_kit::*;
use serde_json::{json, Value};
use wraithgrid_bots::{
    Approvals, Attempt, AttemptKind, Bots, Desk, Look, Platform, Refused, Setup, Want,
};
use wraithgrid_chat::{views, ApprovalDecision, ChatItem, ChatThread};
use wraithgrid_core::chats::find;
use wraithgrid_core::config::{Config, Pane};
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_core::types::ChatMode;
use wraithgrid_relay::messages;
use wraithgrid_relay::wire::WebApprovals;

use super::Shell;
use crate::chat_view::{Attached, ChatView};

/// A job the UI thread didn't get to in this time is called off, and tried again later.
const JOB_WAIT: Duration = Duration::from_secs(20);
/// Notices about strangers come at most this often; Settings lists every one.
const NOTICE_EVERY: Duration = Duration::from_secs(60);
/// The tag of such a notice: a click opens Settings → Bots.
pub(super) const NOTICE: &str = "bots";

/// The bots, for Settings and the tray.
pub struct Connected(pub Arc<Bots>);

impl Global for Connected {}

type Job = Box<dyn FnOnce(&super::Lead, &mut AsyncApp) + Send>;

struct Ui {
    jobs: UnboundedSender<Job>,
    noticed: Mutex<Option<Instant>>,
}

const WAITING: u8 = 0;
const STARTED: u8 = 1;
const CALLED_OFF: u8 = 2;

impl Ui {
    /// Runs `f` on the UI thread. `NotNow` is only said when it surely did not run.
    fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce(&super::Lead, &mut AsyncApp) -> Result<T, Refused> + Send + 'static,
    ) -> Result<T, Refused> {
        let state = Arc::new(AtomicU8::new(WAITING));
        let (tx, rx) = sync_channel(1);
        let at = state.clone();
        let job: Job = Box::new(move |shell, cx| {
            let start = at.compare_exchange(WAITING, STARTED, Ordering::SeqCst, Ordering::SeqCst);
            if start.is_ok() {
                // While the app quits a chat takes nothing, and how its turn ends isn't told
                // before it is known: at the next start.
                let quits = shell.update(cx, |s, _| *s.leaving.read()).unwrap_or(true);
                let _ = tx.send(if quits {
                    Err(Refused::NotNow)
                } else {
                    f(shell, cx)
                });
            }
        });
        if self.jobs.unbounded_send(job).is_err() {
            return Err(Refused::NotNow);
        }
        match rx.recv_timeout(JOB_WAIT) {
            Ok(r) => return r,
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
        }
        let off = state.compare_exchange(WAITING, CALLED_OFF, Ordering::SeqCst, Ordering::SeqCst);
        if off.is_ok() {
            return Err(Refused::NotNow);
        }
        match rx.recv() {
            Ok(r) => r,
            // The app went down in the middle of it. Nobody knows what was done, so nothing is
            // written down as undone.
            Err(_) => loop {
                std::thread::park();
            },
        }
    }

    /// Something that needs no window.
    fn look_at<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Shell, &mut Context<Shell>) -> Result<T, Refused> + Send + 'static,
    ) -> Result<T, Refused> {
        self.ask(move |shell, cx| shell.update(cx, f).unwrap_or(Err(Refused::NotNow)))
    }

    /// Something done in the window. Closed (the app is in the tray), it is brought back, and
    /// the bot asks again.
    fn act<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> Result<T, Refused>
            + Send
            + 'static,
    ) -> Result<T, Refused> {
        self.ask(move |lead, cx| {
            cx.update(|cx| {
                let shell = lead.upgrade().ok_or(Refused::NotNow)?;
                if !shell.read(cx).cloud.signed_in() {
                    return Err(Refused::NotNow);
                }
                let Some((shell, window)) = lead.open() else {
                    shell.update(cx, |s, cx| s.bring_window_back(cx));
                    return Err(Refused::NotNow);
                };
                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |s, cx| f(s, window, cx))
                    })
                    .unwrap_or(Err(Refused::NotNow))
            })
        })
    }
}

fn no<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused::No(why.into()))
}

const GONE: &str = mark!("That chat was closed in Wraithgrid.");

/// The accounts a chat can run as, those `pane` can go on as when there is one. Two of the same
/// name are told apart by their CLI.
fn accounts(c: &Config, pane: Option<&Pane>) -> Vec<(String, String)> {
    let now = pane
        .and_then(|p| p.account_id.as_deref())
        .and_then(|id| c.account(id));
    let can = |a: &&wraithgrid_core::config::Account| {
        a.signed_in
            // A handoff opens a chat wherever there is one; a new chat, where the user has it on.
            && (if pane.is_some() { a.cli.spec().chat } else { c.opens_chat(a.cli) })
            && now.is_none_or(|n| n.id == a.id || n.cli != a.cli || a.cli.can_continue_as())
    };
    let list: Vec<_> = c.accounts.iter().filter(can).collect();
    let twin = |name: &str| list.iter().filter(|a| a.name == name).count() > 1;
    (list.iter())
        .map(|a| {
            let name = match twin(&a.name) {
                true => format!("{} ({})", a.name, a.cli.spec().provider_label),
                false => a.name.clone(),
            };
            (a.id.clone(), name)
        })
        .collect()
}

/// The mode the bot's chats start in; one this version doesn't know asks.
fn mode_of(setup: &Setup) -> ChatMode {
    serde_json::from_value(Value::from(setup.mode.as_str())).unwrap_or(ChatMode::Default)
}

/// The model set for the bot, for an account of the CLI it was chosen for.
fn model_for(c: &Config, setup: &Setup, account: &str) -> Option<String> {
    let cli = |id: &str| c.account(id).map(|a| a.cli);
    let same = cli(setup.account.as_deref()?) == cli(account);
    setup.model.clone().filter(|_| same)
}

impl Shell {
    /// Starts the connected bots. The keyring may have to be waited for: on a thread.
    pub fn start_bots(&mut self, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        let (jobs, mut rx) = unbounded::<Job>();
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            while let Some(job) = rx.next().await {
                job(&this, cx);
            }
        })
        .detach();
        let bots = Arc::new(Bots::open());
        cx.set_global(Connected(bots.clone()));
        let desk = Arc::new(Ui {
            jobs,
            noticed: Mutex::default(),
        });
        let _ = std::thread::Builder::new()
            .name("wg-bots".into())
            .spawn(move || bots.start(desk));
    }

    /// The pane of chat `id`, when it is a chat of this computer.
    fn bot_pane(&self, id: &str) -> Option<&Pane> {
        let (_, p) = find(self.config(), id).filter(|(w, p)| self.is_local_chat(w, p))?;
        Some(p)
    }

    fn bot_view(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Pane, Entity<ChatView>), Refused> {
        let gone = || Refused::No(tr(GONE).into());
        let pane = self.bot_pane(id).ok_or_else(gone)?.clone();
        let view = self.web_chat_view(&pane.id, window, cx).ok_or_else(gone)?;
        // It takes nothing yet, no answer either: the bot asks again.
        if view.read(cx).catching_up() {
            return Err(Refused::NotNow);
        }
        Ok((pane, view))
    }

    fn bot_open(
        &mut self,
        project: &str,
        account: Option<&str>,
        setup: &Setup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, Refused> {
        if !self.config().workspaces.iter().any(|w| w.id == project) {
            return no(t!("Choose the project new chats start in first: in Wraithgrid under Settings, Bots, or here from the list of projects."));
        }
        let mut action = json!({ "workspace": project });
        if let Some(a) = account {
            action["account"] = json!(a);
        }
        let new = self
            .cli_new_chat(&action, window, cx)
            .map_err(|(_, why)| Refused::No(why))?;
        let id = new["id"].as_str().unwrap_or_default().to_string();
        self.update(cx, |c| {
            let used = find(c, &id).and_then(|(_, p)| p.account_id.clone());
            let model = model_for(c, setup, used.as_deref().unwrap_or_default());
            let panes = c.workspaces.iter_mut().flat_map(|w| &mut w.panes);
            for p in panes.filter(|p| p.id == id) {
                p.chat_mode = Some(mode_of(setup));
                if model.is_some() {
                    p.model = model.clone();
                }
            }
        });
        Ok(id)
    }

    /// `/account`: `continue_as`, as the chip under the chat calls it. It says what went wrong
    /// in the chat only, so what it would refuse is looked at first and the outcome after.
    fn bot_switch(
        &mut self,
        chat: &str,
        to: &str,
        setup: &Setup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Refused> {
        // Drawn or not: a handoff to another CLI takes its text from the view.
        let (pane, view) = self.bot_view(chat, window, cx)?;
        if !accounts(self.config(), Some(&pane))
            .iter()
            .any(|a| a.0 == to)
        {
            return no(t!("This chat can\u{2019}t go on as that account."));
        }
        if view.read(cx).is_busy() {
            return Err(Refused::Busy);
        }
        self.continue_as(&pane.id, to, None, window, cx);
        let now = self.bot_pane(chat).cloned();
        let Some(now) = now.filter(|p| p.account_id.as_deref() == Some(to)) else {
            let why = view.read(cx).last_notice();
            return no(why.unwrap_or_else(|| t!("The chat could not be switched.").into()));
        };
        // Another CLI starts in the mode that asks. A chat still in the bot's mode keeps it.
        if now.id != pane.id && pane.chat_mode == Some(mode_of(setup)) {
            if let Some(v) = self.chats.get(&now.id) {
                v.update(cx, |v, cx| v.set_mode_for_run(mode_of(setup), cx));
            }
        }
        Ok(())
    }

    fn bot_stranger(&mut self, platform: Platform, who: &Attempt, cx: &mut Context<Self>) {
        let title = match who.kind {
            AttemptKind::Person => t!(
                "Someone not on the list wrote to your {label} bot",
                label = platform.label()
            ),
            AttemptKind::Group => {
                t!(
                    "Your {label} bot was written to in a group",
                    label = platform.label()
                )
            }
        };
        let name = if who.name.is_empty() {
            &who.id
        } else {
            &who.name
        };
        let body = t!(
            "{name} got no answer. Settings, Bots lists it.",
            name = name
        );
        if self.in_front() {
            return self.show_toast(NOTICE, title, body, cx);
        }
        let c = self.config();
        let prefs = crate::sounds::prefs(&c.settings.prefs);
        if c.settings.notify_panes
            && !crate::sounds::is_quiet(&prefs, crate::sounds::local_minutes())
        {
            cx.show_system_notification(SystemNotification {
                tag: NOTICE.into(),
                title: title.into(),
                body: body.into(),
                actions: vec![],
            });
        }
    }

    pub(super) fn show_bots_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(view) = self.settings_view.clone() {
            view.update(cx, |s, cx| s.show_tab(t!("Bots"), cx));
        }
    }
}

/// Whether a bot is connected: the app then stays in the tray for it.
pub(super) fn any(cx: &App) -> bool {
    cx.try_global::<Connected>().is_some_and(|b| b.0.any())
}

impl Desk for Ui {
    fn projects(&self) -> Result<Vec<(String, String)>, Refused> {
        self.look_at(|s, _| {
            let all = s.config().workspaces.iter();
            Ok(all
                .filter(|w| w.machine_id.is_none() && w.project_folder().is_some())
                .map(|w| (w.id.clone(), w.name.clone()))
                .collect())
        })
    }

    fn accounts(
        &self,
        chat: Option<&str>,
    ) -> Result<(Vec<(String, String)>, Option<String>), Refused> {
        let chat = chat.map(String::from);
        self.look_at(move |s, _| {
            let pane = chat.as_deref().and_then(|id| s.bot_pane(id));
            let now = pane.and_then(|p| p.account_id.clone());
            Ok((accounts(s.config(), pane), now))
        })
    }

    fn open(&self, project: &str, account: Option<&str>, setup: &Setup) -> Result<String, Refused> {
        let (project, account) = (project.to_string(), account.map(String::from));
        let setup = setup.clone();
        self.act(move |s, window, cx| s.bot_open(&project, account.as_deref(), &setup, window, cx))
    }

    fn send(&self, chat: &str, text: &str, files: &[PathBuf]) -> Result<String, Refused> {
        let with = Attached::read(files);
        let (chat, text) = (chat.to_string(), text.to_string());
        self.act(move |s, window, cx| {
            let (_, view) = s.bot_view(&chat, window, cx)?;
            view.update(cx, |v, cx| v.bot_send(&text, with, cx))
        })
    }

    fn look(&self, chat: &str, want: Want) -> Result<Option<Look>, Refused> {
        let id = chat.to_string();
        // What `want` asks for, to look at on the UI thread.
        let since = match want {
            Want::State => None,
            Want::News { pane, item, .. } => Some((pane.to_string(), item.map(String::from))),
        };
        let got = self.look_at(move |s, cx| {
            let c = s.config();
            let Some((ws, p)) = find(c, &id).filter(|(w, p)| s.is_local_chat(w, p)) else {
                return Ok(None);
            };
            let account = p.account_id.as_deref().and_then(|id| c.account(id));
            let mut look = Look {
                pane: p.id.clone(),
                title: p.title.clone(),
                project: ws.name.clone(),
                account: account.map_or_else(String::new, |a| a.name.clone()),
                cli: account.map_or("", |a| a.cli.spec().provider_label).into(),
                folder: resolve_user_path(&p.cwd, &home_dir()),
                found: true,
                ..Look::default()
            };
            let view = s.chats.get(&p.id).map(|v| v.read(cx));
            if let Some(v) = view {
                look.busy = v.is_busy();
                look.behind = v.catching_up();
                if let Some((pane, item)) = since.as_ref().filter(|_| !look.behind) {
                    let want = Want::News {
                        pane,
                        item: item.as_deref(),
                        saved: false,
                    };
                    look.take(v.items(), want);
                }
            }
            let host = view.is_none().then(|| s.host.clone());
            Ok(Some((look, host)))
        })?;
        let Some((mut look, host)) = got else {
            return Ok(None);
        };
        let Some(host) = host else {
            return Ok(Some(look));
        };
        // Not shown since the app started. Asked off the UI thread, and only when it matters.
        let told = matches!(want, Want::News { pane, saved: false, .. } if pane == look.pane);
        if told {
            return Ok(Some(look));
        }
        let running = host.try_running().map_err(|_| Refused::NotNow)?;
        if running.has_chat(&look.pane) {
            // It went on in the host (ADR 0006), and only a view reads what it said.
            (look.busy, look.behind) = (true, true);
            if matches!(want, Want::News { .. }) {
                let id = chat.to_string();
                let _ = self.act(move |s, window, cx| s.bot_view(&id, window, cx).map(drop));
            }
            return Ok(Some(look));
        }
        // Nothing runs in it, and its saved view says how the last turn went.
        if let Want::News { pane, saved, .. } = want {
            if saved || pane != look.pane {
                let dir = wraithgrid_core::paths::current_user_data_dir().join("chats");
                let thread = ChatThread::parse(views::load_view(&dir, &look.pane).as_deref());
                look.take(&thread.items, want);
            }
        }
        Ok(Some(look))
    }

    fn stop(&self, chat: &str) -> Result<(), Refused> {
        let id = chat.to_string();
        let stopped = self.look_at(move |s, cx| {
            let pane = s.bot_pane(&id).map(|p| p.id.clone());
            let view = pane.and_then(|p| s.chats.get(&p));
            if let Some(v) = &view {
                v.update(cx, |v, cx| v.web_stop(cx));
            }
            Ok(view.is_some())
        })?;
        if stopped {
            return Ok(());
        }
        // It works in the host and has no view yet: asked again, and stopped, once it has one.
        let id = chat.to_string();
        self.act(move |s, window, cx| {
            let (_, view) = s.bot_view(&id, window, cx)?;
            view.update(cx, |v, cx| v.web_stop(cx));
            Ok(())
        })
    }

    fn switch(&self, chat: &str, account: &str, setup: &Setup) -> Result<(), Refused> {
        let (chat, to, setup) = (chat.to_string(), account.to_string(), setup.clone());
        self.act(move |s, window, cx| s.bot_switch(&chat, &to, &setup, window, cx))
    }

    fn approve(
        &self,
        chat: &str,
        req: &str,
        at: i64,
        allow: bool,
        may: Approvals,
    ) -> Result<(), Refused> {
        let may = match may {
            Approvals::Off => return no(t!("Answering this is off here: do it in Wraithgrid.")),
            Approvals::Files => WebApprovals::Files,
            Approvals::All => WebApprovals::All,
        };
        let (chat, req) = (chat.to_string(), req.to_string());
        self.act(move |s, window, cx| {
            let (_, view) = s.bot_view(&chat, window, cx)?;
            let (decision, asks) = match allow {
                true => (ApprovalDecision::Allow, messages::ApprovalDecision::Allow),
                false => (ApprovalDecision::Deny, messages::ApprovalDecision::Deny),
            };
            view.update(cx, |v, cx| {
                let asked: Vec<ChatItem> = (v.items().iter())
                    .filter(|i| matches!(i, ChatItem::Tool(t) if t.approval.as_ref().is_some_and(|a| a.req_id == req)))
                    .cloned()
                    .collect();
                // The same checks as for a paired browser.
                crate::web_access::web_approve_check(
                    &crate::web_access::relay_items(&asked),
                    v.thread().busy,
                    &req,
                    at,
                    asks,
                    may,
                    wraithgrid_usage::now_ms(),
                )
                .map_err(|e| Refused::No(e.replace(t!("from the web"), t!("from here"))))?;
                match v.web_approve(&req, decision, cx) {
                    true => Ok(()),
                    false => no(t!("That request isn\u{2019}t waiting any more.")),
                }
            })
        })
    }

    fn answer(&self, chat: &str, ask: &str, answers: Vec<(String, String)>) -> Result<(), Refused> {
        let (chat, ask) = (chat.to_string(), ask.to_string());
        self.act(move |s, window, cx| {
            let (_, view) = s.bot_view(&chat, window, cx)?;
            view.update(cx, |v, cx| v.web_answer(&ask, Some(answers), cx))
                .map_err(Refused::No)
        })
    }

    fn stranger(&self, platform: Platform, who: &Attempt) {
        {
            let mut last = self.noticed.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_some_and(|t| t.elapsed() < NOTICE_EVERY) {
                return;
            }
            *last = Some(Instant::now());
        }
        let who = who.clone();
        let _ = self.look_at(move |s, cx| {
            s.bot_stranger(platform, &who, cx);
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wraithgrid_bots::Setup;
    use wraithgrid_core::config::{parse_config, Config};
    use wraithgrid_core::types::ChatMode;

    use super::{accounts, mode_of, model_for};

    fn config() -> Config {
        let account = |id: &str, name: &str, cli: &str, signed: bool| {
            json!({ "id": id, "name": name, "cli": cli, "configDir": format!("~/{id}"),
                    "color": "#7c5cff", "signedIn": signed })
        };
        parse_config(
            &json!({
                "version": 1,
                "accounts": [
                    account("a1", "Work", "claude", true),
                    account("a2", "Work", "codex", true),
                    account("a3", "Out", "claude", false),
                    account("a4", "Home", "claude", true),
                    account("a5", "Cur", "cursor", true)
                ],
                "workspaces": [{ "id": "w1", "name": "App", "folder": "/src", "layout": null, "panes": [
                    { "id": "p1", "accountId": "a1", "cwd": "/src", "view": "chat" }
                ] }],
                "activeWorkspace": "w1"
            }),
            true,
        )
        .unwrap()
    }

    #[test]
    fn a_chat_goes_on_only_as_an_account_that_can_chat() {
        let c = config();
        let ids = |p| accounts(&c, p).into_iter().map(|a| a.1).collect::<Vec<_>>();
        let claude = wraithgrid_core::agent_cli::AgentCli::Claude
            .spec()
            .provider_label;
        let codex = wraithgrid_core::agent_cli::AgentCli::Codex
            .spec()
            .provider_label;
        let all = [
            format!("Work ({claude})"),
            format!("Work ({codex})"),
            "Home".into(),
        ];
        assert_eq!(ids(None), all);
        // Cursor's chat is off for new chats, but a chat can be handed to it.
        let on = ids(Some(&c.workspaces[0].panes[0]));
        assert_eq!((&on[..3], on[3..].join(",").as_str()), (&all[..], "Cur"));
    }

    #[test]
    fn a_bots_chats_ask_unless_told_and_take_a_model_of_their_own_cli() {
        let c = config();
        let mut s = Setup {
            account: Some("a1".into()),
            model: Some("opus".into()),
            ..Setup::default()
        };
        assert_eq!(mode_of(&s), ChatMode::Default);
        s.mode = "from-the-future".into();
        assert_eq!(mode_of(&s), ChatMode::Default);
        s.mode = "acceptEdits".into();
        assert_eq!(mode_of(&s), ChatMode::AcceptEdits);
        assert_eq!(model_for(&c, &s, "a4").as_deref(), Some("opus"));
        assert_eq!(model_for(&c, &s, "a2"), None);
    }
}

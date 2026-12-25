//! Computer use (#289) at the window: an agent's call becomes a question to the user or an
//! action (`wraithgrid_computer`, on a thread of its own), and what it does is said in its chat:
//! over the box while it happens (`computer.rs`), in the transcript when the turn ends. Access
//! is kept here only, and ends with the chat, a switch of account, or Stop.

use std::cell::RefMut;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use wraithgrid_i18n::mark;

use futures::channel::{mpsc, oneshot};
use futures::future::{select, Either};
use futures::StreamExt as _;
use gpui_kit::*;
use wraithgrid_chat::{ChatStatus, ItemLevel};
use wraithgrid_computer::engine::{doing, Done};
use wraithgrid_computer::flow::{Call, Halt};
use wraithgrid_computer::grants::{Grants, Who};
use wraithgrid_computer::hands::Hands;
use wraithgrid_computer::policy::App as Program;
use wraithgrid_core::agent_tools::computer::Action;
use wraithgrid_core::agent_tools::{access, ToolReply};
use wraithgrid_core::config::{Config, Pane};

use super::Shell;
use crate::computer::{ComputerLine, Ended, Question, Said};
use crate::sounds::NotifyKind;

/// How long the agent waits for the user's answer: under the host's limit (120 s).
const ASK_WAIT: Duration = Duration::from_secs(100);

const STOPPED: Ended = Ended {
    user: mark!("Computer use was stopped. The agent has to ask for each app again."),
    agent: Halt::Stopped.why(),
};
const ENDED: Ended = Ended {
    user: mark!("Access to other apps ended. The agent has to ask again."),
    agent: "This chat's access to other apps ended. Ask for the app again if you still need it.",
};
const NONE: &str = "This chat may not use any app yet. See apps, then ask the user with allow.";

pub(super) struct Computer {
    hands: Arc<Hands>,
    grants: Grants,
    /// By pane.
    lines: HashMap<String, Entity<ComputerLine>>,
    /// By pane: set when the turn that made the calls so far ends.
    turns: HashMap<String, Arc<AtomicBool>>,
    _stops: Task<()>,
}

/// Runs what blocks on a thread of its own: an action may wait for the user for most of a
/// minute, and the shared pool is small.
fn apart<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> oneshot::Receiver<R> {
    let (tx, rx) = oneshot::channel();
    // Without a thread `tx` is dropped, which the caller hears.
    let _ = std::thread::Builder::new()
        .name("computer-use".into())
        .spawn(move || tx.send(f()).ok());
    rx
}

fn pane_of<'a>(c: &'a Config, id: &str) -> Option<&'a Pane> {
    c.workspaces
        .iter()
        .flat_map(|w| &w.panes)
        .find(|p| p.id == id)
}

impl Shell {
    fn computer(&mut self, cx: &mut Context<Self>) -> RefMut<'_, Computer> {
        let this = self.lead();
        RefMut::map(self.computer.write(), |c| {
            c.get_or_insert_with(|| {
                let (tx, mut rx) = mpsc::unbounded();
                let on_stop = move || {
                    let _ = tx.unbounded_send(());
                };
                Computer {
                    hands: Arc::new(Hands::new(Arc::new(crate::computer::paint_sign), on_stop)),
                    grants: Grants::default(),
                    lines: HashMap::new(),
                    turns: HashMap::new(),
                    _stops: cx.spawn(async move |_, cx| {
                        while rx.next().await.is_some() {
                            let _ = this.update(cx, |this, cx| this.computer_stopped(cx));
                        }
                    }),
                }
            })
        })
    }

    /// One call of an agent in `pane`, which its key proved.
    pub(super) fn computer_call(
        &mut self,
        pane: &Pane,
        action: Action,
        cx: &mut Context<Self>,
    ) -> Result<Task<ToolReply>, String> {
        if self.as_terminal.contains(&pane.id) {
            return Err(
                "Computer use works in the chat view only, where the user sees each action.".into(),
            );
        }
        let who = Who::of(pane);
        let line = self.computer_line(&pane.id, cx);
        if let Action::Allow(name) = action {
            return Ok(self.computer_ask(who, name, line, cx));
        }
        let (call, hands, grant) = {
            let mut c = self.computer(cx);
            let over = c.turns.entry(pane.id.clone()).or_default().clone();
            let call = Call::new(&c.hands.flow, over);
            (call, c.hands.clone(), c.grants.of(&who))
        };
        // Between two actions a stop leaves nothing to end: this is where the agent hears of it.
        if grant.apps.is_empty() && action != Action::Apps {
            return Err(line.read(cx).ended().unwrap_or(NONE).into());
        }
        let what = doing(&action);
        line.update(cx, |l, cx| l.begin(what.clone(), cx));
        let this = self.lead();
        Ok(cx.spawn(async move |_, cx| {
            let done = apart(move || hands.run(&action, &grant, call)).await;
            let done = match done {
                Ok(Ok(d)) => d,
                Ok(Err(e)) => Done {
                    said: format!("{what}: {e}"),
                    reply: ToolReply::fail(e),
                },
                Err(_) => Done {
                    said: format!("{what}: it broke off"),
                    reply: ToolReply::fail("Computer use broke off. Try again."),
                },
            };
            let (said, failed) = (done.said, done.reply.failed);
            let _ = this.update(cx, |this, cx| {
                line.update(cx, |l, cx| l.end(&what, said, failed, cx));
                this.computer_after(&who.pane, cx);
            });
            done.reply
        }))
    }

    fn computer_ask(
        &mut self,
        who: Who,
        name: String,
        line: Entity<ComputerLine>,
        cx: &mut Context<Self>,
    ) -> Task<ToolReply> {
        let hands = self.computer(cx).hands.clone();
        let what = format!("Asking to use {name}");
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let found = apart(move || hands.app_named(&name)).await;
            let asked = match found {
                Ok(Ok(app)) => this
                    .update(cx, |this, cx| this.computer_question(&who, app, &line, cx))
                    .unwrap_or_else(|_| Err("The Wraithgrid window is closed.".into())),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("Computer use broke off. Try again.".into()),
            };
            let shown = matches!(asked, Ok(Some(_)));
            let reply = match asked {
                Err(e) => Err(e),
                Ok(None) => Ok("This chat may use it already. See apps for its windows."),
                Ok(Some(rx)) => {
                    let timer = cx.background_executor().timer(ASK_WAIT);
                    match select(rx, Box::pin(timer)).await {
                        Either::Left((Ok(true), _)) => {
                            Ok("The user allowed it for this chat. See apps for its windows.")
                        }
                        Either::Left((Ok(false), _)) => {
                            Err("The user did not allow it. Don't ask again by yourself.".into())
                        }
                        Either::Left((Err(_), _)) => Err(
                            "The question was taken back: ask again if you still need it.".into(),
                        ),
                        Either::Right(_) => Err(
                            "The user has not answered yet. Go on without it, or ask again later."
                                .into(),
                        ),
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                line.update(cx, |l, cx| {
                    // Another call's question stays.
                    if shown {
                        l.question = None;
                    }
                    let (said, failed) = match &reply {
                        Ok(_) => (what.clone(), false),
                        Err(e) => (format!("{what}: {e}"), true),
                    };
                    l.end(&what, said, failed, cx);
                });
                this.computer_after(&who.pane, cx);
            });
            match reply {
                Ok(t) => ToolReply::ok(t),
                Err(e) => ToolReply::fail(e),
            }
        })
    }

    /// Puts the question over the chat's box; None when the chat may use the app already.
    fn computer_question(
        &mut self,
        who: &Who,
        app: Program,
        line: &Entity<ComputerLine>,
        cx: &mut Context<Self>,
    ) -> Result<Option<oneshot::Receiver<bool>>, String> {
        if !self.computer_is_still(who) {
            return Err("This chat went on as another account. Ask again.".into());
        }
        if self.computer(cx).grants.of(who).allows(&app) {
            return Ok(None);
        }
        if line.read(cx).question.is_some() {
            return Err("The user is still being asked about another app.".into());
        }
        let (answer, rx) = oneshot::channel();
        line.update(cx, |l, cx| {
            l.question = Some(Question {
                app,
                who: who.clone(),
                answer,
            });
            cx.notify();
        });
        self.alert(&who.pane, NotifyKind::Approval, cx);
        Ok(Some(rx))
    }

    /// The chat still runs the agent that asked, and computer use is on for it.
    fn computer_is_still(&self, who: &Who) -> bool {
        let c = self.config();
        access::caller(c, &who.pane).is_some_and(|x| {
            access::computer_on(c, x.project, x.pane) && who.goes_on_as(&Who::of(x.pane))
        })
    }

    fn line_of(&self, pane_id: &str) -> Option<Entity<ComputerLine>> {
        self.computer.read().as_ref()?.lines.get(pane_id).cloned()
    }

    /// A click on the chat's line.
    fn computer_said(&mut self, pane_id: &str, said: Said, cx: &mut Context<Self>) {
        let Some(line) = self.line_of(pane_id) else {
            return;
        };
        match said {
            Said::Allow | Said::Deny => {
                let Some(q) = line.update(cx, |l, _| l.question.take()) else {
                    return;
                };
                // Dropped, the agent is told to ask again.
                if !self.computer_is_still(&q.who) {
                    return cx.notify();
                }
                if said == Said::Allow {
                    let shortcut = {
                        let mut c = self.computer(cx);
                        c.grants.allow(&q.who, q.app.clone());
                        c.hands.shortcut()
                    };
                    line.update(cx, |l, cx| l.allowed(q.app.name, shortcut, cx));
                }
                let _ = q.answer.send(said == Said::Allow);
                line.update(cx, |_, cx| cx.notify());
            }
            Said::Pause | Said::Resume => {
                let on = said == Said::Pause;
                let c = self.computer(cx);
                c.hands.flow.pause(on);
                for l in c.lines.values() {
                    l.update(cx, |_, cx| cx.notify());
                }
            }
            Said::Stop => {
                self.computer(cx).hands.flow.stop();
                self.computer_stopped(cx);
            }
            Said::Close => line.update(cx, |l, cx| l.close(cx)),
        }
    }

    /// After Stop, by the button or the shortcut: what ran has ended already; no chat may use
    /// any app until the user allows it again.
    fn computer_stopped(&mut self, cx: &mut Context<Self>) {
        let (ended, lines) = {
            let mut slot = self.computer.write();
            let Some(c) = &mut *slot else { return };
            c.hands.flow.pause(false);
            (c.grants.end_all(), c.lines.clone())
        };
        for (id, l) in &lines {
            l.update(cx, |l, cx| {
                if ended.contains(id) || l.question.is_some() || l.is_busy() {
                    l.over(STOPPED, cx);
                }
                cx.notify();
            });
        }
        self.computer_rest(cx);
    }

    /// After every change of the config: access ends with its chat, its account, and the switch
    /// in Settings.
    pub(super) fn computer_keep(&mut self, cx: &mut Context<Self>) {
        if self.computer.read().is_none() {
            return;
        }
        let conf = self.conf.clone();
        let config = &*conf;
        let mut slot = self.computer.write();
        let Some(c) = &mut *slot else { return };
        let ended = c.grants.keep(config);
        if !config.settings.computer_use {
            c.hands.flow.stop();
        }
        c.lines.retain(|id, l| {
            let Some(pane) = pane_of(config, id) else {
                // Dropped with its question.
                l.update(cx, |l, cx| l.over(ENDED, cx));
                return false;
            };
            let now = Who::of(pane);
            let asks = l.read(cx).question.as_ref();
            let stale =
                asks.is_some_and(|q| !(config.settings.computer_use && q.who.goes_on_as(&now)));
            if stale || ended.contains(id) {
                l.update(cx, |l, cx| l.over(ENDED, cx));
            }
            true
        });
        drop(slot);
        if !ended.is_empty() {
            self.computer_rest(cx);
        }
    }

    /// Lets go of the desktop and the stop shortcut when no chat may use an app or is asking to.
    fn computer_rest(&mut self, cx: &mut Context<Self>) {
        let slot = self.computer.read();
        let Some(c) = &*slot else { return };
        if c.grants.is_empty() {
            // Nothing is left that a pause could hold.
            c.hands.flow.pause(false);
        }
        let wanted = |l: &Entity<ComputerLine>| {
            let l = l.read(cx);
            l.question.is_some() || l.is_busy()
        };
        if c.grants.is_empty() && !c.lines.values().any(wanted) {
            let hands = c.hands.clone();
            drop(apart(move || hands.rest()));
        }
    }

    fn computer_after(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let running = self
            .chat_states
            .get(pane_id)
            .is_some_and(|s| s != ChatStatus::Idle);
        if !running {
            self.computer_note(pane_id, cx);
        }
        self.computer_rest(cx);
    }

    /// The chat's turn ended, or the user stopped it: what it asked for and has not happened yet
    /// doesn't any more.
    pub(super) fn computer_idle(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let turn = (self.computer.write().as_mut()).and_then(|c| c.turns.remove(pane_id));
        if let Some(over) = turn {
            over.store(true, Ordering::SeqCst);
        }
        if let Some(line) = self.line_of(pane_id) {
            // Dropped, so whoever still waits for the answer is told.
            line.update(cx, |l, cx| {
                l.question = None;
                cx.notify();
            });
        }
        self.computer_note(pane_id, cx);
    }

    /// Writes what was done since the last time into the chat, so it is there after the line is
    /// gone. At the end of a turn: between two steps it would tear the turn apart.
    fn computer_note(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let (Some(line), Some(chat)) = (self.line_of(pane_id), self.chats.get(pane_id)) else {
            return;
        };
        if let Some(note) = line.update(cx, |l, _| l.take_note()) {
            chat.update(cx, |v, cx| v.add_notice(ItemLevel::Info, &note, cx));
        }
    }

    fn computer_line(&mut self, pane_id: &str, cx: &mut Context<Self>) -> Entity<ComputerLine> {
        if let Some(l) = self.line_of(pane_id) {
            return l;
        }
        // Not this window's shell: the line goes on when that closes, and its Stop must work.
        let (shell, id) = (self.lead().holding(pane_id), pane_id.to_string());
        let on = move |said: Said, window: &mut Window, cx: &mut App| {
            let (shell, id) = (shell.clone(), id.clone());
            window.defer(cx, move |_, cx| {
                if let Some(shell) = shell.upgrade() {
                    shell.update(cx, |s, cx| s.computer_said(&id, said, cx));
                }
            });
        };
        let flow = self.computer(cx).hands.flow.clone();
        let line = cx.new(|_| ComputerLine::new(flow, on));
        (self.computer(cx).lines).insert(pane_id.to_string(), line.clone());
        self.show_computer_line(pane_id, cx);
        line
    }

    /// Also called when a chat's view is made again (the same chat under another account).
    pub(super) fn show_computer_line(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        if let (Some(line), Some(chat)) = (self.line_of(pane_id), self.chats.get(pane_id)) {
            chat.update(cx, |v, cx| v.set_computer_line(line, cx));
        }
    }
}

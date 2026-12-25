//! One run: its tasks and what happens next. `step` is called about once a second with a look at
//! the chats and gives what to do; nothing here waits, so one bad worker never holds the rest.
//! A chat is known by its stable id (`core::chats`), so a worker that carries on as another
//! account, in the same CLI or another, keeps its task.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::brief;
use crate::setup::{Key, Limits};

/// A failure counts once it lasted this long: a chat that switches accounts at its limit looks
/// failed for a moment, then goes on.
const SETTLE_MS: i64 = 3_000;
/// Kept of an answer.
const ANSWER_MAX: usize = 12_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// For another task, a free worker, or its own agent.
    Waiting,
    Working,
    /// Its chat waits for the user.
    NeedsYou,
    /// Its agent's turn ended; the coordinator has yet to say done, fail or answer.
    Answered,
    Done,
    Failed,
}

impl State {
    /// As the command says it.
    pub fn word(self) -> &'static str {
        match self {
            State::Answered => "answered",
            other => other.shown(),
        }
    }

    /// As the project page says it: an answer the coordinator checks is still being worked on.
    pub fn shown(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Working | State::Answered => "working",
            State::NeedsYou => "needs you",
            State::Done => "done",
            State::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Worker {
    /// The team agent's id.
    pub agent: String,
    pub role: String,
    /// The account it began with, for the coordinator and the page.
    pub account: String,
    pub cli: String,
    pub branch: String,
    /// The user's first message for this agent, sent ahead of its first task.
    pub prompt: String,
    /// Its chat, once it was given work.
    pub chat: Option<String>,
    /// The task its chat had last.
    pub on: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub agent: String,
    pub title: String,
    /// The tasks that must be done first.
    pub after: Vec<String>,
    pub state: State,
    /// Why it failed, or what it needs from the user.
    pub note: String,
    /// What its agent answered last.
    pub answer: String,
    /// The task, as the coordinator gave it.
    pub(crate) text: String,
    /// The coordinator's answer that goes to the agent next.
    pub(crate) next: String,
    /// Its agent has had it: what is sent next is an answer, not the task.
    pub(crate) begun: bool,
    /// It failed by itself (a crash, the time, a limit), not by the coordinator's word: it goes
    /// on when its chat does.
    pub(crate) by_itself: bool,
    /// When its agent started on the last message.
    #[serde(skip)]
    pub(crate) since: i64,
    #[serde(skip)]
    bad_since: Option<i64>,
    #[serde(skip)]
    nudged: bool,
}

impl Task {
    pub(crate) fn new(
        id: String,
        agent: String,
        title: String,
        after: Vec<String>,
        text: String,
    ) -> Task {
        Task {
            id,
            agent,
            title,
            after,
            text,
            next: String::new(),
            state: State::Waiting,
            note: String::new(),
            answer: String::new(),
            begun: false,
            by_itself: false,
            since: 0,
            bad_since: None,
            nudged: false,
        }
    }

    /// The coordinator gave its word.
    fn settled(&self) -> bool {
        self.state == State::Done || (self.state == State::Failed && !self.by_itself)
    }

    /// Its agent has it now.
    fn active(&self) -> bool {
        matches!(self.state, State::Working | State::NeedsYou)
    }
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum End {
    /// Every task has its verdict.
    Finished,
    /// Stop all.
    Stopped,
    /// The coordinator's chat was closed.
    NoCoordinator,
    /// Wraithgrid quit.
    Quit,
}

/// A chat, as the window sees it.
#[derive(Clone, Debug, PartialEq)]
pub enum Now {
    Working,
    Idle,
    /// It waits for the user: for what.
    NeedsYou(String),
    /// Its turn failed or its process ended: why.
    Failed(String),
    /// Nothing runs in it and nothing is known of a failure; a message wakes it.
    Asleep,
}

/// The window's look at the chats.
pub trait Eyes {
    /// The chat with this id; None: it is closed.
    fn chat(&self, id: &str) -> Option<Now>;
    /// The last thing its agent said.
    fn answer(&self, id: &str) -> String;
    /// Why the account of this team agent (of its chat, once it has one) should get no more
    /// work: it is at `stop_at` percent of a limit.
    fn full(&self, agent: &str, chat: Option<&str>, stop_at: i64) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Send this to the worker's chat; without one, open it on its branch first. Then
    /// [`Board::sent`] or [`Board::unsent`].
    Send {
        task: String,
        agent: String,
        branch: String,
        chat: Option<String>,
        text: String,
    },
    /// End what the chat's agent does now.
    Stop { chat: String },
    /// Send this to the coordinator, then [`Board::told`].
    Tell { text: String },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Board {
    pub goal: String,
    /// The coordinator's team agent, its role and its chat.
    pub coordinator_agent: String,
    pub coordinator_role: String,
    pub coordinator: String,
    pub limits: Limits,
    pub workers: Vec<Worker>,
    pub tasks: Vec<Task>,
    pub ended: Option<End>,
    /// Why the coordinator doesn't go on; empty while it does.
    pub trouble: String,
    /// The merges the user confirmed, by branch.
    pub merged: Vec<(String, String)>,
    #[serde(skip)]
    pub(crate) key: Key,
    /// Tasks the coordinator has yet to hear of.
    #[serde(skip)]
    pub(crate) news: Vec<String>,
}

impl Board {
    pub fn new(
        goal: String,
        (agent, role): (String, String),
        workers: Vec<Worker>,
        limits: Limits,
        key: Key,
    ) -> Board {
        Board {
            goal,
            coordinator_agent: agent,
            coordinator_role: role,
            workers,
            limits: limits.sane(),
            key,
            ..Board::default()
        }
    }

    pub fn on(&self) -> bool {
        self.ended.is_none()
    }

    fn leads(&self, id: &str) -> bool {
        self.on() && !id.is_empty() && id == self.coordinator
    }

    /// A secret for chat `id`'s environment: only the coordinator's, only while the run is on.
    /// A new one each time, so of two chats that go by its id (one was opened again from
    /// History) only the later can command.
    pub fn hand_key(&mut self, id: &str) -> Option<String> {
        if !self.leads(id) {
            return None;
        }
        self.key = Key::new().ok()?;
        Some(self.key.text().into())
    }

    /// Whether a command's `key` and `from` (its chat) are this run's coordinator.
    pub fn allows(&self, action: &Value) -> bool {
        let text = |k: &str| action[k].as_str().unwrap_or_default();
        self.key.opens(text("key")) && self.leads(text("from"))
    }

    pub fn task(&self, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub(crate) fn task_mut(&mut self, id: &str) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|t| t.id == id)
    }

    pub fn worker(&self, agent: &str) -> Option<&Worker> {
        self.workers.iter().find(|w| w.agent == agent)
    }

    /// Something still runs or is about to.
    pub fn busy(&self) -> bool {
        let to_tell = !self.news.is_empty() && self.trouble.is_empty();
        self.on() && (to_tell || self.tasks.iter().any(Task::active))
    }

    /// What a waiting task waits for, in words.
    pub fn waits_for(&self, t: &Task) -> String {
        let of = |s: State| {
            let is = |id: &&String| self.task(id).is_some_and(|d| d.state == s);
            t.after.iter().filter(is).cloned().collect::<Vec<_>>()
        };
        let failed = of(State::Failed);
        if !failed.is_empty() {
            return format!("{} failed", failed.join(", "));
        }
        let open = |id: &&String| self.task(id).is_some_and(|d| d.state != State::Done);
        let open: Vec<String> = t.after.iter().filter(open).cloned().collect();
        match open.is_empty() {
            true => String::new(),
            false => format!("after {}", open.join(", ")),
        }
    }

    pub fn step(&mut self, now: i64, eyes: &dyn Eyes) -> Vec<Act> {
        if !self.on() {
            return vec![];
        }
        let Some(coordinator) = eyes.chat(&self.coordinator) else {
            return self.end(End::NoCoordinator);
        };
        let mut acts = vec![];
        for i in 0..self.tasks.len() {
            self.look(i, now, eyes, &mut acts);
        }
        self.start_waiting(now, eyes, &mut acts);
        self.lead(coordinator, eyes, &mut acts);
        acts
    }

    /// Takes in how task `i`'s chat is doing.
    fn look(&mut self, i: usize, now: i64, eyes: &dyn Eyes, acts: &mut Vec<Act>) {
        let t = &self.tasks[i];
        let Some(w) = self.worker(&t.agent) else {
            return;
        };
        let (agent, chat) = (w.agent.clone(), w.chat.clone());
        let its = w.on.as_ref() == Some(&t.id);
        let late = now - t.since > i64::from(self.limits.minutes) * 60_000;
        let minutes = self.limits.minutes;
        let Some(chat) = chat.filter(|_| its) else {
            // Its chat is still being opened.
            if t.state == State::Working && late {
                self.fail(i, format!("Its chat did not open in {minutes} min"));
            }
            return;
        };
        let seen = eyes.chat(&chat);
        let t = &mut self.tasks[i];
        // Going again, after it answered or stopped: the user wrote to it or switched its account.
        let again = match (t.state, &seen) {
            (State::Answered, Some(Now::Working | Now::NeedsYou(_))) => true,
            (State::Failed, Some(Now::Working)) => t.by_itself,
            _ => false,
        };
        if again {
            t.state = State::Working;
            t.since = now;
            t.nudged = false;
            t.note.clear();
        }
        if !t.active() {
            return;
        }
        let seen = match seen {
            // It had work, so something ended it (or it is moving to another account).
            Some(Now::Asleep) => Some(Now::Failed("Its agent is not running".into())),
            other => other,
        };
        if !matches!(seen, Some(Now::Failed(_))) {
            t.bad_since = None;
        }
        match seen {
            None => self.fail(i, "Its chat was closed".into()),
            Some(Now::Working) => {
                if t.state == State::NeedsYou {
                    t.state = State::Working;
                    t.since = now;
                    t.note.clear();
                    return;
                }
                let stop = eyes.full(&agent, Some(&chat), self.limits.stop_at);
                let hung =
                    late.then(|| format!("No answer after {minutes} min, so it was stopped"));
                if let Some(why) = stop.or(hung) {
                    acts.push(Act::Stop { chat });
                    self.fail(i, why);
                }
            }
            Some(Now::Idle) => {
                t.state = State::Answered;
                t.note.clear();
                t.answer = brief::cut(&eyes.answer(&chat), ANSWER_MAX);
                self.tell_of(i);
            }
            Some(Now::NeedsYou(what)) => {
                t.note = what;
                if t.state != State::NeedsYou {
                    t.state = State::NeedsYou;
                    self.tell_of(i);
                }
            }
            Some(Now::Failed(why)) => {
                if now - *t.bad_since.get_or_insert(now) >= SETTLE_MS {
                    self.fail(i, why);
                }
            }
            Some(Now::Asleep) => {}
        }
    }

    /// The coordinator hears of it with the next message, once.
    fn tell_of(&mut self, i: usize) {
        let id = self.tasks[i].id.clone();
        self.news.retain(|n| *n != id);
        self.news.push(id);
    }

    fn fail(&mut self, i: usize, why: String) {
        let t = &mut self.tasks[i];
        t.state = State::Failed;
        t.note = why;
        t.by_itself = true;
        t.bad_since = None;
        self.tell_of(i);
    }

    /// Starts what can start, in the order it was given, up to the workers allowed at once.
    fn start_waiting(&mut self, now: i64, eyes: &dyn Eyes, acts: &mut Vec<Act>) {
        for i in 0..self.tasks.len() {
            let t = &self.tasks[i];
            let ready = |id: &String| self.task(id).is_some_and(|d| d.state == State::Done);
            if t.state != State::Waiting || !t.after.iter().all(ready) {
                continue;
            }
            let working = self.tasks.iter().filter(|t| t.active()).count();
            if working >= self.limits.workers as usize {
                return;
            }
            let Some(w) = self.worker(&t.agent) else {
                continue;
            };
            // Its agent has another task, or the user talks to it.
            let other = |id: &String| *id != t.id && self.has_agent(id);
            let chat = w.chat.clone().filter(|c| eyes.chat(c).is_some());
            let taken = matches!(
                chat.as_deref().and_then(|c| eyes.chat(c)),
                Some(Now::Working | Now::NeedsYou(_))
            );
            if taken || w.on.as_ref().is_some_and(other) {
                continue;
            }
            if let Some(why) = eyes.full(&w.agent, chat.as_deref(), self.limits.stop_at) {
                self.fail(i, why);
                continue;
            }
            let text = brief::for_worker(self, t, w, chat.is_none());
            acts.push(Act::Send {
                task: t.id.clone(),
                agent: w.agent.clone(),
                branch: w.branch.clone(),
                chat: chat.clone(),
                text,
            });
            let (id, agent) = (t.id.clone(), t.agent.clone());
            if let Some(w) = self.workers.iter_mut().find(|w| w.agent == agent) {
                w.chat = chat;
                w.on = Some(id);
            }
            let t = &mut self.tasks[i];
            t.state = State::Working;
            t.since = now;
            t.note.clear();
            t.by_itself = false;
            t.nudged = false;
        }
    }

    /// The task keeps its agent from others: being done, or answered and not judged yet.
    fn has_agent(&self, id: &str) -> bool {
        self.task(id)
            .is_some_and(|t| t.active() || t.state == State::Answered)
    }

    /// The coordinator's side: what it should hear, and whether the run is over.
    fn lead(&mut self, now: Now, eyes: &dyn Eyes, acts: &mut Vec<Act>) {
        self.trouble = match now {
            Now::Working => String::new(),
            Now::NeedsYou(what) => format!("needs you: {what}"),
            Now::Failed(why) => why,
            Now::Idle | Now::Asleep => {
                let (agent, chat) = (&self.coordinator_agent, &self.coordinator);
                match eyes.full(agent, Some(chat), self.limits.stop_at) {
                    Some(why) => why,
                    None => return self.lead_idle(acts),
                }
            }
        };
    }

    fn lead_idle(&mut self, acts: &mut Vec<Act>) {
        self.trouble.clear();
        if let Some(text) = brief::news(self, &self.news, false) {
            return acts.push(Act::Tell { text });
        }
        self.news.clear();
        if self.tasks.is_empty() || self.tasks.iter().any(Task::active) {
            return;
        }
        // Tasks that wait only for others.
        let can_start = |t: &Task| t.state == State::Waiting && !self.never_starts(t);
        let open: Vec<String> = (self.tasks.iter())
            .filter(|t| !t.settled() && t.state != State::Waiting)
            .map(|t| t.id.clone())
            .collect();
        if open.is_empty() {
            if !self.tasks.iter().any(can_start) {
                acts.extend(self.end(End::Finished));
            }
            return;
        }
        // It ended its turn without a verdict: asked for it once, then it is the user's turn.
        if open
            .iter()
            .any(|id| self.task(id).is_some_and(|t| !t.nudged))
        {
            for t in &mut self.tasks {
                t.nudged = true;
            }
            if let Some(text) = brief::news(self, &open, true) {
                acts.push(Act::Tell { text });
            }
        } else {
            self.trouble = format!("has not said whether {} is done", open.join(", "));
        }
    }

    /// Waits for a task the coordinator gave up.
    fn never_starts(&self, t: &Task) -> bool {
        t.after.iter().filter_map(|id| self.task(id)).any(|d| {
            (d.state == State::Failed && !d.by_itself)
                || (d.state == State::Waiting && self.never_starts(d))
        })
    }

    /// The task's message went out, in this chat.
    pub fn sent(&mut self, task: &str, chat: &str) {
        let Some(t) = self.task_mut(task) else { return };
        t.begun = true;
        t.next.clear();
        let agent = t.agent.clone();
        if let Some(w) = self.workers.iter_mut().find(|w| w.agent == agent) {
            w.chat = Some(chat.to_string());
        }
    }

    pub fn unsent(&mut self, task: &str, why: String) {
        if let Some(i) = self.tasks.iter().position(|t| t.id == task) {
            self.fail(i, why);
        }
    }

    /// Whether a chat being opened for this task is still wanted: the run or the task may have
    /// ended meanwhile.
    pub fn wants_chat(&self, task: &str) -> bool {
        self.on()
            && (self.task(task)).is_some_and(|t| {
                t.state == State::Working && self.worker(&t.agent).is_some_and(|w| w.chat.is_none())
            })
    }

    /// The coordinator got the last [`Act::Tell`].
    pub fn told(&mut self) {
        self.news.clear();
    }

    /// The chats of the run that are open or were: the coordinator's first.
    pub fn chats(&self) -> Vec<String> {
        std::iter::once(&self.coordinator)
            .filter(|c| !c.is_empty())
            .chain(self.workers.iter().filter_map(|w| w.chat.as_ref()))
            .cloned()
            .collect()
    }

    /// Ends the run: open tasks fail, working chats stop.
    pub fn end(&mut self, how: End) -> Vec<Act> {
        if !self.on() {
            return vec![];
        }
        self.ended = Some(how);
        self.trouble.clear();
        self.news.clear();
        let why = match how {
            End::Finished => "a task it waits for failed",
            End::Stopped => "Stopped with the team",
            End::NoCoordinator => "The coordinator's chat was closed",
            End::Quit => "Wraithgrid was closed",
        };
        let mut acts = vec![];
        for i in 0..self.tasks.len() {
            if self.tasks[i].settled() {
                continue;
            }
            let chat = self
                .worker(&self.tasks[i].agent)
                .and_then(|w| w.chat.clone());
            if let (true, Some(chat)) = (self.tasks[i].active(), chat) {
                acts.push(Act::Stop { chat });
            }
            let t = &mut self.tasks[i];
            // What went wrong before says more than the end does.
            if t.state != State::Failed {
                t.note = why.into();
            }
            t.state = State::Failed;
        }
        acts
    }

    /// Read from disk: a run still on was cut off when the app quit.
    pub(crate) fn cut_off(&mut self) {
        self.end(End::Quit);
    }

    /// The user merged this branch: said on its tasks.
    pub fn merged(&mut self, branch: &str, line: String) {
        self.merged.retain(|(b, _)| b != branch);
        self.merged.push((branch.to_string(), line));
    }

    /// "1 of 3 done, 1 failed".
    pub fn summary(&self) -> String {
        let n = |s: State| self.tasks.iter().filter(|t| t.state == s).count();
        if self.tasks.is_empty() {
            return "no tasks yet".into();
        }
        let failed = match n(State::Failed) {
            0 => String::new(),
            f => format!(", {f} failed"),
        };
        format!("{} of {} done{failed}", n(State::Done), self.tasks.len())
    }
}

#[cfg(test)]
mod tests;

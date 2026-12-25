//! What the coordinator can ask with `wraithgrid team …`: its own team's tasks, nothing else.
//! Whether it may ask at all is [`Board::allows`].

use serde_json::{json, Value};
use wraithgrid_core::chats::Refusal;

use crate::board::{Act, Board, State, Task};
use crate::brief::{cut, quoted};

const TEXT_MAX: usize = 20_000;
const TITLE_MAX: usize = 80;

type Refused = (Refusal, String);

fn no<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err((Refusal::Failed, why.into()))
}

fn text<'a>(a: &'a Value, key: &str) -> &'a str {
    a[key].as_str().unwrap_or_default().trim()
}

impl Board {
    /// Does one command: the reply, and what to do now (the rest comes with the next step).
    pub fn order(&mut self, a: &Value) -> (Value, Vec<Act>) {
        let mut acts = vec![];
        let reply = match text(a, "op") {
            "list" => Ok(self.listed()),
            "give" => self.give(a),
            "read" => self.with_task(a).map(|t| {
                // What its agent or its CLI wrote, never bare.
                let said = |s: &str| match s {
                    "" => String::new(),
                    s => quoted(s, usize::MAX),
                };
                json!({ "ok": true, "id": t.id, "state": t.state.word(), "note": said(&t.note),
                        "output": said(&t.answer) })
            }),
            "answer" => self.answer(a),
            "done" => self.done(a),
            "fail" => self.give_up(a, &mut acts),
            _ => no("Invalid command"),
        };
        (reply.unwrap_or_else(|(k, why)| k.reply(why)), acts)
    }

    fn with_task(&self, a: &Value) -> Result<&Task, Refused> {
        let id = text(a, "task");
        let gone = || (Refusal::NotFound, format!("No task \"{id}\" (team list)."));
        self.task(id).ok_or_else(gone)
    }

    fn listed(&self) -> Value {
        let state = |agent: &str| {
            let on = |t: &&Task| t.agent == agent && t.state != State::Waiting;
            let busy =
                self.tasks.iter().filter(on).find(|t| {
                    matches!(t.state, State::Working | State::NeedsYou | State::Answered)
                });
            busy.map_or("free".to_string(), |t| format!("on {}", t.id))
        };
        let team: Vec<Value> = (self.workers.iter())
            .map(|w| {
                json!({ "agent": w.role, "cli": w.cli, "account": w.account, "branch": w.branch,
                        "state": state(&w.agent) })
            })
            .collect();
        let tasks: Vec<Value> = (self.tasks.iter())
            .map(|t| {
                let role = self.worker(&t.agent).map_or("", |w| w.role.as_str());
                let note = match t.state {
                    State::Waiting => self.waits_for(t),
                    _ if t.note.is_empty() => String::new(),
                    _ => quoted(&t.note.replace('\n', " "), 200),
                };
                json!({ "id": t.id, "agent": role, "state": t.state.word(), "title": t.title,
                        "after": t.after, "note": note })
            })
            .collect();
        json!({ "ok": true, "team": team, "tasks": tasks,
                "limits": { "workers": self.limits.workers, "tasks": self.limits.tasks } })
    }

    fn give(&mut self, a: &Value) -> Result<Value, Refused> {
        let (name, words) = (text(a, "agent"), text(a, "text"));
        if self.tasks.len() >= self.limits.tasks as usize {
            return no(format!(
                "The user allows {} tasks in one run.",
                self.limits.tasks
            ));
        }
        if name.eq_ignore_ascii_case(&self.coordinator_role) || name == self.coordinator_agent {
            return no("That is you. Give the task to an agent of your team.");
        }
        let same = |r: &str| r.to_lowercase() == name.to_lowercase();
        let worker = (self.workers.iter())
            .find(|w| w.agent == name)
            .or_else(|| self.workers.iter().find(|w| same(&w.role)));
        let Some(worker) = worker else {
            let all: Vec<&str> = self.workers.iter().map(|w| w.role.as_str()).collect();
            let why = format!("No agent \"{name}\". The team: {}.", all.join(", "));
            return Err((Refusal::NotFound, why));
        };
        check_text(words)?;
        let mut after: Vec<String> = vec![];
        // Only tasks given before it, so none can wait for itself.
        for id in a["after"].as_array().into_iter().flatten() {
            let id = id.as_str().unwrap_or_default();
            match self.task(id).map(|t| t.state) {
                None => return Err((Refusal::NotFound, format!("No task \"{id}\" to wait for."))),
                Some(State::Failed) => {
                    return no(format!("{id} failed, so nothing after it would start."))
                }
                Some(_) if after.iter().any(|x| x == id) => {}
                Some(_) => after.push(id.to_string()),
            }
        }
        let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let title = match text(a, "title") {
            "" => one_line(words.lines().next().unwrap_or_default()),
            t => one_line(t),
        };
        let id = format!("t{}", self.tasks.len() + 1);
        self.tasks.push(Task::new(
            id.clone(),
            worker.agent.clone(),
            cut(&title, TITLE_MAX),
            after,
            words.to_string(),
        ));
        Ok(json!({ "ok": true, "id": id }))
    }

    fn answer(&mut self, a: &Value) -> Result<Value, Refused> {
        let t = self.with_task(a)?;
        let (id, words) = (t.id.clone(), text(a, "text").to_string());
        check_text(&words)?;
        match t.state {
            State::Answered => {}
            State::Failed if t.begun => {}
            State::Failed => return no(format!("{id} never started; give it again.")),
            State::NeedsYou => {
                return no(format!("{id} waits for the user, who answers in its chat."))
            }
            s => return no(format!("{id} is {}; answer it when it stops.", s.word())),
        }
        let Some(w) = self.worker(&t.agent) else {
            return no("Its agent left the team.");
        };
        if let Some(on) = w.on.as_ref().filter(|on| **on != id) {
            return no(format!("Its agent has gone on to {on}; give a new task."));
        }
        self.heard(&id);
        if let Some(t) = self.task_mut(&id) {
            t.state = State::Waiting;
            t.next = words;
            t.note.clear();
        }
        Ok(json!({ "ok": true, "id": id }))
    }

    fn done(&mut self, a: &Value) -> Result<Value, Refused> {
        let t = self.with_task(a)?;
        let (id, agent) = (t.id.clone(), t.agent.clone());
        match t.state {
            State::Answered => {}
            State::Done => return Ok(json!({ "ok": true, "id": id })),
            State::Failed if t.begun => {}
            s => return no(format!("{id} is {}, not answered yet.", s.word())),
        }
        self.heard(&id);
        // New work on a branch the user merged before: there is something to merge again.
        if let Some(branch) = self.worker(&agent).map(|w| w.branch.clone()) {
            self.merged.retain(|(b, _)| *b != branch);
        }
        if let Some(t) = self.task_mut(&id) {
            t.state = State::Done;
            t.note.clear();
        }
        Ok(json!({ "ok": true, "id": id }))
    }

    fn give_up(&mut self, a: &Value, acts: &mut Vec<Act>) -> Result<Value, Refused> {
        let t = self.with_task(a)?;
        let (id, state) = (t.id.clone(), t.state);
        if state == State::Done {
            return no(format!("{id} is done."));
        }
        let chat = self.worker(&t.agent).and_then(|w| w.chat.clone());
        if let (State::Working | State::NeedsYou, Some(chat)) = (state, chat) {
            acts.push(Act::Stop { chat });
        }
        self.heard(&id);
        let why = cut(&text(a, "text").replace('\n', " "), 400);
        if let Some(t) = self.task_mut(&id) {
            t.state = State::Failed;
            t.by_itself = false;
            if !why.is_empty() || t.note.is_empty() {
                t.note = match why.is_empty() {
                    true => "The coordinator gave it up".into(),
                    false => why,
                };
            }
        }
        Ok(json!({ "ok": true, "id": id }))
    }

    /// The coordinator acted on it, so it needs no message about it.
    fn heard(&mut self, id: &str) {
        self.news.retain(|n| n != id);
    }
}

fn check_text(words: &str) -> Result<(), Refused> {
    match words.chars().count() {
        0 => no("There is nothing to send."),
        n if n > TEXT_MAX => no(format!("The text is over {TEXT_MAX} characters.")),
        _ => Ok(()),
    }
}

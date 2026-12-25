//! What a bot does with a message, and what it tells of its chats. Runs on a thread of its own:
//! every change is on disk before the next step, and the window is only asked (`Desk`).
//!
//! A message goes to a chat at most once. It is marked as being handed over first; should
//! Wraithgrid stop right then, nobody can know if the agent got it, so the sender is told instead
//! of the agent maybe doing it twice.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use crate::book::{Ask, Book, Letter, Saved, Step, Talk, What};
use crate::commands::{help, pick, read, Command, Said};
use crate::news::{describe, news, Turn};
use crate::text::{chunks, line, quoted, random_id};
use crate::{files, Button, Desk, Look, Platform, Press, Refused, Want};

/// One answer in at most this many messages; the rest stays in Wraithgrid.
const PARTS_MAX: usize = 8;
/// A text file up to this size goes into the message itself, so the agent needs no permission to
/// read it; a larger one, or another kind, is named by its path.
const INLINE_MAX: u64 = 48 * 1024;
const MINE_MAX: usize = 50;
/// "typing…" lasts five seconds.
const TYPING_EVERY_MS: i64 = 4_500;

pub(crate) struct Brain<'a> {
    pub platform: Platform,
    pub book: &'a Book,
    pub desk: &'a dyn Desk,
    pub typing: &'a (dyn Fn(&str) + Sync),
    typed_at: BTreeMap<String, i64>,
    /// By message: the chat opened for it, and its item once the agent has it. When the disk
    /// doesn't take that, only the writing down is tried again.
    opened: RefCell<BTreeMap<String, String>>,
    given: RefCell<BTreeMap<String, String>>,
}

/// Stop for now: the window can't, or the disk didn't take it.
struct Later;
type Go = Result<(), Later>;

impl From<String> for Later {
    fn from(_: String) -> Later {
        Later
    }
}

/// The window's no as text for the sender; `Later` when it can't say yet.
fn no(r: Refused) -> Result<String, Later> {
    match r {
        Refused::NotNow | Refused::Busy => Err(Later),
        Refused::No(e) => Ok(e),
    }
}

fn numbered(list: &[(String, String)], mark: Option<&str>, word: &str) -> String {
    list.iter()
        .enumerate()
        .map(|(i, (id, name))| {
            let here = if Some(id.as_str()) == mark { word } else { "" };
            format!("{}. {}{here}", i + 1, line(name, 80))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl<'a> Brain<'a> {
    pub fn new(
        platform: Platform,
        book: &'a Book,
        desk: &'a dyn Desk,
        typing: &'a (dyn Fn(&str) + Sync),
    ) -> Brain<'a> {
        Brain {
            platform,
            book,
            desk,
            typing,
            typed_at: BTreeMap::new(),
            opened: RefCell::default(),
            given: RefCell::default(),
        }
    }

    fn change<T>(&self, f: impl FnOnce(&mut Saved) -> T) -> Result<T, Later> {
        Ok(self.book.change(f)?)
    }

    fn say_in(&self, s: &mut Saved, place: &str, text: &str, buttons: Vec<Button>) {
        let mut parts = chunks(text, self.platform.text_max(), PARTS_MAX);
        let last = parts.pop();
        for text in parts {
            s.put(
                place,
                What::Text {
                    text,
                    buttons: vec![],
                },
            );
        }
        if let Some(text) = last {
            s.put(place, What::Text { text, buttons });
        }
    }

    /// The letter is dealt with: it goes, and `text` is its answer.
    fn done(&self, l: &Letter, text: &str) -> Go {
        self.done_with(l, text, |_| {})
    }

    fn done_with(&self, l: &Letter, text: &str, also: impl FnOnce(&mut Talk)) -> Go {
        self.change(|s| {
            s.inbox.retain(|x| x.key != l.key);
            also(talk_of(s, l));
            self.say_in(s, &l.place, text, vec![]);
        })
    }

    /// At a start: what was being handed over when Wraithgrid stopped.
    pub fn recover(&self) {
        let _ = self.book.change(|s| {
            let lost: Vec<Letter> = (s.inbox.iter())
                .filter(|l| l.step == Step::Handing)
                .cloned()
                .collect();
            s.inbox.retain(|l| l.step != Step::Handing);
            for l in lost {
                let text = format!(
                    "Wraithgrid was closed while it gave this message to the agent: \u{201c}{}\u{201d}. It may not have arrived, and isn\u{2019}t sent again by itself. Look at {}status, and send it again if nothing came of it.",
                    line(&l.text, 200),
                    self.platform.bang()
                );
                self.say_in(s, &l.place, &text, vec![]);
            }
        });
    }

    /// Acts on what came in, then tells what is new.
    pub fn step(&mut self, now: i64) {
        // Tell first: an answer that is there goes before what the next message starts.
        let _ = self.watch(now);
        let _ = self.act();
    }

    fn act(&self) -> Go {
        let letters = self.book.read(|s| s.inbox.clone());
        for kept in [&self.opened, &self.given] {
            (kept.borrow_mut()).retain(|key, _| letters.iter().any(|l| l.key == *key));
        }
        // Conversations where a message waits: the ones after it wait behind it.
        let mut waits: HashSet<String> = HashSet::new();
        for l in &letters {
            // `/stop` took it out meanwhile, or its sender is off the list.
            if !self.book.read(|s| s.inbox.iter().any(|x| x.key == l.key)) {
                continue;
            }
            if let Some(p) = &l.press {
                self.press(l, p)?;
                continue;
            }
            let me = self.book.read(|s| s.me.at.clone());
            // A command someone else wrote is no command.
            let said = if l.forwarded {
                Said::Text
            } else {
                read(&l.text, &me)
            };
            match said {
                Said::NotForMe => self.change(|s| s.inbox.retain(|x| x.key != l.key))?,
                Said::Command(c) if c.at_once() || !waits.contains(&l.place) => {
                    if !self.command(l, c)? {
                        waits.insert(l.place.clone());
                    }
                }
                Said::Text if !waits.contains(&l.place) && !self.message(l, None)? => {
                    waits.insert(l.place.clone());
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn talk(&self, l: &Letter) -> Talk {
        self.book
            .read(|s| s.talks.get(&l.place).cloned())
            .unwrap_or_default()
    }

    /// The conversation's chat, if it is still open.
    fn chat(&self, l: &Letter) -> Result<Option<(String, Look)>, Later> {
        let Some(id) = self.talk(l).chat else {
            return Ok(None);
        };
        match self.desk.look(&id, Want::State) {
            Ok(look) => Ok(look.map(|k| (id, k))),
            Err(_) => Err(Later),
        }
    }

    /// False: it waits its turn.
    fn command(&self, l: &Letter, c: Command) -> Result<bool, Later> {
        let bang = self.platform.bang();
        let setup = self.book.read(|s| s.setup.clone());
        match c {
            Command::Help => self.done(l, &help(self.platform))?,
            Command::New(text) if text.is_empty() && l.files.is_empty() => {
                let text = "The next message starts a new chat. This one stays in Wraithgrid.";
                self.done_with(l, text, forget_chat)?;
            }
            // One message, one step: the chat it opens is the one it goes to.
            Command::New(text) => return self.message(l, Some(text)),
            Command::Stop => {
                let busy = match self.chat(l)? {
                    Some((id, look)) if look.busy => {
                        if let Err(e) = self.desk.stop(&id) {
                            let e = no(e)?;
                            self.done(l, &e)?;
                            return Ok(true);
                        }
                        true
                    }
                    _ => false,
                };
                self.change(|s| {
                    // What was sent before the stop and still waits isn't wanted any more.
                    let at = s.inbox.iter().position(|x| x.key == l.key).unwrap_or(0);
                    let mut i = 0;
                    let before = s.inbox.len();
                    s.inbox.retain(|x| {
                        i += 1;
                        i > at + 1 || x.place != l.place
                    });
                    let dropped = before - s.inbox.len() - 1;
                    talk_of(s, l);
                    let mut text = match busy {
                        true => "Stopping.".to_string(),
                        false => "Nothing is running.".into(),
                    };
                    if dropped > 0 {
                        text += &format!(" Messages that waited and were not sent: {dropped}.");
                    }
                    self.say_in(s, &l.place, &text, vec![]);
                })?;
            }
            Command::Status => {
                let text = match self.chat(l)? {
                    None => {
                        format!(
                            "No chat is open here. Write a message to start one, or {bang}help."
                        )
                    }
                    Some((_, k)) => {
                        let ask = self.talk(l).ask.is_some_and(|a| !a.token.is_empty());
                        let state = match (k.busy, ask) {
                            (true, true) => "waits for an answer",
                            (true, false) => "is working",
                            _ => "is idle",
                        };
                        format!(
                            "\u{201c}{}\u{201d} {state}.\nProject: {}\nAccount: {} ({})",
                            line(&k.title, 100),
                            k.project,
                            k.account,
                            k.cli
                        )
                    }
                };
                self.done(l, &text)?;
            }
            Command::Projects | Command::Project(_) => {
                let list = match self.desk.projects() {
                    Ok(p) => p,
                    Err(e) => {
                        let e = no(e)?;
                        self.done(l, &e)?;
                        return Ok(true);
                    }
                };
                let talk = self.talk(l);
                if let Command::Project(typed) = &c {
                    if !typed.is_empty() {
                        match pick(typed, &talk.projects, &list) {
                            Err(e) => self.done(l, &format!("{e} See {bang}projects."))?,
                            Ok(id) => {
                                let name = name_of(&list, &id);
                                let text = format!("The next message starts a new chat in {name}.");
                                self.done_with(l, &text, |t| {
                                    forget_chat(t);
                                    t.project = Some(id);
                                    // An account chosen for another project's chat.
                                    t.account = None;
                                })?;
                            }
                        }
                        return Ok(true);
                    }
                }
                let now = talk.project.as_deref().unwrap_or(&setup.project);
                let text = if list.is_empty() {
                    "There is no project on this computer yet.".into()
                } else {
                    format!(
                        "{}\n\n{bang}project and a number changes it.",
                        numbered(&list, Some(now), " (new chats start here)")
                    )
                };
                self.done_with(l, &text, |t| {
                    t.projects = list.into_iter().map(|p| p.0).collect()
                })?;
            }
            Command::Accounts | Command::Account(_) => {
                let chat = self.chat(l)?.map(|c| c.0);
                let (list, runs) = match self.desk.accounts(chat.as_deref()) {
                    Ok(a) => a,
                    Err(e) => {
                        let e = no(e)?;
                        self.done(l, &e)?;
                        return Ok(true);
                    }
                };
                let talk = self.talk(l);
                let runs = runs.or(talk.account.clone()).or(setup.account.clone());
                if let Command::Account(typed) = &c {
                    if !typed.is_empty() {
                        return self.go_on_as(l, typed, &talk, &list, chat.zip(runs));
                    }
                }
                let text = if list.is_empty() {
                    "No account that can chat is signed in.".into()
                } else {
                    format!(
                        "{}\n\n{bang}account and a number carries this chat on as another one.",
                        numbered(&list, runs.as_deref(), " (now)")
                    )
                };
                self.done_with(l, &text, |t| {
                    t.accounts = list.into_iter().map(|a| a.0).collect()
                })?;
            }
            Command::File(path) => {
                if path.is_empty() {
                    let text = format!("Name a file of the project: {bang}file docs/plan.pdf");
                    self.done(l, &text)?;
                    return Ok(true);
                }
                let Some((_, look)) = self.chat(l)? else {
                    self.done(
                        l,
                        "No chat is open here, so there is no project to send from.",
                    )?;
                    return Ok(true);
                };
                match files::inside(&look.folder, &path) {
                    Err(e) => self.done(l, &e)?,
                    Ok(path) => self.change(|s| {
                        s.inbox.retain(|x| x.key != l.key);
                        talk_of(s, l);
                        s.put(&l.place, What::File { path });
                    })?,
                }
            }
        }
        Ok(true)
    }

    /// `/account 2`: the same switch as the chip under the chat. The conversation stays with
    /// the chat, which keeps its id also in another CLI.
    fn go_on_as(
        &self,
        l: &Letter,
        typed: &str,
        talk: &Talk,
        list: &[(String, String)],
        chat: Option<(String, String)>,
    ) -> Result<bool, Later> {
        let to = match pick(typed, &talk.accounts, list) {
            Ok(id) => id,
            Err(e) => {
                let bang = self.platform.bang();
                self.done(l, &format!("{e} See {bang}accounts."))?;
                return Ok(true);
            }
        };
        let name = name_of(list, &to);
        let text = match chat {
            None => {
                let text = format!("The next message starts a chat as {name}.");
                self.done_with(l, &text, |t| t.account = Some(to))?;
                return Ok(true);
            }
            Some((_, now)) if now == to => format!("This chat already runs as {name}."),
            Some((id, _)) => {
                let setup = self.book.read(|s| s.setup.clone());
                match self.desk.switch(&id, &to, &setup) {
                    Ok(()) => format!("This chat goes on as {name}."),
                    // Another CLI starts its own turn from the handoff: not while one runs.
                    Err(Refused::Busy) => {
                        let bang = self.platform.bang();
                        format!("The agent is working. Wait for its answer, or {bang}stop it, then switch.")
                    }
                    Err(e) => no(e)?,
                }
            }
        };
        self.done(l, &text)?;
        Ok(true)
    }

    /// Hands a message to the conversation's chat, opening one first when there is none.
    /// `new`: the text of `/new`, which always opens one. False: it waits.
    fn message(&self, l: &Letter, new: Option<String>) -> Result<bool, Later> {
        if l.files
            .iter()
            .any(|f| f.path.is_none() && f.problem.is_none())
        {
            return Ok(false);
        }
        let talk = self.talk(l);
        let words = new.as_deref().unwrap_or(&l.text).trim().to_string();
        if new.is_none() && l.files.is_empty() && !l.forwarded {
            if let Some(ask) = talk.ask.as_ref().filter(|a| !a.questions.is_empty()) {
                return self.answer(l, &talk, ask, &words);
            }
        }
        let failed: Vec<String> = (l.files.iter())
            .filter_map(|f| {
                let why = f.problem.as_ref()?;
                Some(format!("{}: {why}", line(&f.name, 80)))
            })
            .collect();
        if let Some(item) = self.given.borrow().get(&l.key).cloned() {
            self.arrived(l, item, &failed)?;
            return Ok(true);
        }
        let (text, paths) = compose(l, &words);
        if text.trim().is_empty() && paths.is_empty() {
            let text = match failed.is_empty() {
                true => "That message has nothing an agent can read.".to_string(),
                false => format!("Not sent to the agent. {}", failed.join("\n")),
            };
            self.done(l, &text)?;
            return Ok(true);
        }
        // Which chat: the one of before, unless it was closed in the window.
        let mut note = String::new();
        let there = match (&talk.chat, &new) {
            (Some(id), None) => match self.desk.look(id, Want::State) {
                Ok(Some(_)) => Some(id.clone()),
                Ok(None) => {
                    note = "The chat was closed in Wraithgrid, so this starts a new one.".into();
                    None
                }
                Err(_) => return Err(Later),
            },
            _ => None,
        };
        let id = match there {
            Some(id) => id,
            None => {
                let opened = self.opened.borrow().get(&l.key).cloned();
                let id = match opened.map_or_else(|| self.open(&talk), Ok) {
                    Ok(id) => id,
                    Err(e) => {
                        let e = no(e)?;
                        self.done(l, &e)?;
                        return Ok(true);
                    }
                };
                self.opened.borrow_mut().insert(l.key.clone(), id.clone());
                self.change(|s| {
                    let t = talk_of(s, l);
                    forget_chat(t);
                    t.chat = Some(id.clone());
                    if !note.is_empty() {
                        self.say_in(s, &l.place, &note, vec![]);
                    }
                })?;
                id
            }
        };
        self.set_step(l, Step::Handing)?;
        match self.desk.send(&id, &text, &paths) {
            Ok(item) => {
                self.given.borrow_mut().insert(l.key.clone(), item.clone());
                self.arrived(l, item, &failed)?;
            }
            Err(Refused::No(e)) => self.done(l, &e)?,
            Err(why) => {
                self.set_step(l, Step::Waiting)?;
                // A new chat it already opened is the one it goes to later.
                if new.is_some() {
                    self.change(|s| {
                        if let Some(x) = s.inbox.iter_mut().find(|x| x.key == l.key) {
                            x.text = words.clone();
                        }
                    })?;
                }
                if why == Refused::NotNow {
                    return Err(Later);
                }
                if !l.told {
                    self.change(|s| {
                        if let Some(x) = s.inbox.iter_mut().find(|x| x.key == l.key) {
                            x.told = true;
                        }
                        let text = "The agent is still working. This message goes to it next.";
                        self.say_in(s, &l.place, text, vec![]);
                    })?;
                }
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn open(&self, talk: &Talk) -> Result<String, Refused> {
        let setup = self.book.read(|s| s.setup.clone());
        let project = talk.project.as_ref().unwrap_or(&setup.project);
        let account = talk.account.as_ref().or(setup.account.as_ref());
        self.desk.open(project, account.map(String::as_str), &setup)
    }

    /// The agent has the letter, as `item` of the chat.
    fn arrived(&self, l: &Letter, item: String, failed: &[String]) -> Go {
        self.change(|s| {
            s.inbox.retain(|x| x.key != l.key);
            let t = talk_of(s, l);
            t.open = true;
            t.mine.push(item);
            if t.mine.len() > MINE_MAX {
                t.mine.remove(0);
            }
            if !failed.is_empty() {
                let text = format!("Sent, but without: {}", failed.join("\n"));
                self.say_in(s, &l.place, &text, vec![]);
            }
        })
    }

    fn set_step(&self, l: &Letter, step: Step) -> Go {
        self.change(|s| {
            if let Some(x) = s.inbox.iter_mut().find(|x| x.key == l.key) {
                x.step = step;
            }
        })
    }

    /// A typed answer to the agent's question: an option's number, several, or free text.
    fn answer(&self, l: &Letter, talk: &Talk, ask: &Ask, typed: &str) -> Result<bool, Later> {
        let Some(q) = ask.questions.get(ask.answers.len()) else {
            return self.settle(l, talk, ask.clone());
        };
        let option = |t: &str| {
            let n: usize = t.trim().parse().ok()?;
            Some(q.options.get(n.checked_sub(1)?)?.label.clone())
        };
        let picks: Option<Vec<String>> = typed.split(',').map(option).collect();
        let said = match picks {
            Some(p) if p.len() == 1 || q.multi_select => p.join(", "),
            _ => typed.to_string(),
        };
        self.add_answer(l, talk, ask, said)
    }

    fn add_answer(&self, l: &Letter, talk: &Talk, ask: &Ask, said: String) -> Result<bool, Later> {
        let mut ask = ask.clone();
        let q = ask.questions[ask.answers.len()].question.clone();
        ask.answers.push((q, said));
        if ask.answers.len() < ask.questions.len() {
            // Its buttons are the next question's now.
            ask.token = random_id();
            let (text, buttons) = question(&ask);
            ask.text = text.clone();
            self.change(|s| {
                s.inbox.retain(|x| x.key != l.key);
                talk_of(s, l).ask = Some(ask);
                self.say_in(s, &l.place, &text, buttons);
            })?;
            return Ok(true);
        }
        self.settle(l, talk, ask)
    }

    fn settle(&self, l: &Letter, talk: &Talk, ask: Ask) -> Result<bool, Later> {
        let chat = talk.chat.clone().unwrap_or_default();
        let text = match self.desk.answer(&chat, &ask.item, ask.answers) {
            Ok(()) => "The agent has your answer.".to_string(),
            Err(e) => no(e)?,
        };
        self.done_with(l, &text, |t| {
            if let Some(a) = &mut t.ask {
                a.settled();
            }
        })?;
        Ok(true)
    }

    /// A pressed button. Only the question that waits now counts, by the name in its buttons.
    fn press(&self, l: &Letter, p: &Press) -> Go {
        let talk = self.talk(l);
        let mut parts = p.data.splitn(3, ':');
        let (what, token) = (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        let close = |s: &mut Saved, text: String| {
            s.put(
                &l.place,
                What::Pressed {
                    press: p.clone(),
                    text,
                },
            )
        };
        let Some(ask) = talk.ask.clone().filter(|a| a.token == token) else {
            return self.change(|s| {
                s.inbox.retain(|x| x.key != l.key);
                talk_of(s, l);
                close(s, "That request isn\u{2019}t waiting any more.".into());
            });
        };
        if what == "o" {
            let at = ask.answers.len();
            let label = parts
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|n| ask.questions.get(at)?.options.get(n))
                .map(|o| o.label.clone());
            let Some(label) = label else {
                return self.change(|s| s.inbox.retain(|x| x.key != l.key));
            };
            let shown = format!("{}\n\n\u{2192} {label}", ask.text);
            self.add_answer(l, &talk, &ask, label)?;
            return self.change(|s| close(s, shown));
        }
        if !ask.questions.is_empty() || !matches!(what, "a" | "d") {
            return self.change(|s| s.inbox.retain(|x| x.key != l.key));
        }
        let allow = what == "a";
        let may = self.book.read(|s| s.setup.approvals);
        let chat = talk.chat.clone().unwrap_or_default();
        let (end, over) = match self.desk.approve(&chat, &ask.req, ask.at, allow, may) {
            Ok(()) if allow => ("Allowed.".to_string(), true),
            Ok(()) => ("Denied.".into(), true),
            Err(e) => (no(e)?, false),
        };
        self.change(|s| {
            s.inbox.retain(|x| x.key != l.key);
            let t = talk_of(s, l);
            if let Some(a) = t.ask.as_mut().filter(|_| over) {
                a.settled();
            }
            close(s, format!("{}\n\n{end}", ask.text));
        })
    }

    /// Tells each conversation what is new in its chat.
    fn watch(&mut self, now: i64) -> Go {
        let talks = self.book.read(|s| s.talks.clone());
        for (place, talk) in talks {
            let Some(id) = &talk.chat else { continue };
            let want = Want::News {
                pane: &talk.pane,
                item: talk.cursor.as_deref(),
                saved: talk.open,
            };
            let look = match self.desk.look(id, want) {
                Ok(l) => l,
                Err(_) => return Err(Later),
            };
            let Some(look) = look else {
                if talk.open {
                    self.change(|s| {
                        if let Some(t) = s.talks.get_mut(&place) {
                            t.open = false;
                            t.ask = None;
                        }
                        let text = "The chat was closed in Wraithgrid before it was done.";
                        self.say_in(s, &place, text, vec![]);
                    })?;
                }
                continue;
            };
            // Told once all of it is read: before, a turn that goes on looks cut off, and an
            // approval that waits looks answered.
            if look.behind {
                continue;
            }
            self.tell(&place, &talk, &look, now)?;
        }
        Ok(())
    }

    fn tell(&mut self, place: &str, talk: &Talk, look: &Look, now: i64) -> Go {
        let moved = look.pane != talk.pane;
        let lost = talk.cursor.is_some() && !look.found;
        let ends = |items: &[wraithgrid_chat::ChatItem]| {
            (items.iter())
                .filter(|i| matches!(i, wraithgrid_chat::ChatItem::Turn { .. }))
                .count()
        };
        // Another conversation than the cursor's: one just carried on in another CLI begins with
        // its handoff and is told from there; anything else (an old chat opened again, a new
        // start in the window) only from here on.
        let from_start = matches!(
            look.items.first(),
            Some(wraithgrid_chat::ChatItem::Handoff { .. })
        ) && ends(&look.items) <= 1;
        let fresh = talk.pane.is_empty();
        if ((moved && !fresh) || lost) && !from_start {
            let last = look.items.last().map(|i| i.id().to_string());
            return self.change(|s| {
                if let Some(t) = s.talks.get_mut(place) {
                    t.pane = look.pane.clone();
                    t.cursor = last;
                    t.open = look.busy;
                }
            });
        }
        let n = news(&look.items, look.busy, talk.open);
        if n.open && n.waiting.is_none() {
            let last = self.typed_at.get(place).copied().unwrap_or(0);
            if now - last >= TYPING_EVERY_MS {
                self.typed_at.insert(place.into(), now);
                (self.typing)(place);
            }
        }
        let known = talk.ask.as_ref().map(|a| (a.req.as_str(), a.at));
        let asked = n.waiting.and_then(|t| {
            let a = t.approval.as_ref()?;
            Some((t, a, t.at.unwrap_or(0)))
        });
        let new_ask = asked
            .filter(|(_, a, at)| known != Some((a.req_id.as_str(), *at)))
            .map(|(t, a, at)| {
                let mut ask = Ask {
                    token: random_id(),
                    item: t.id.clone(),
                    req: a.req_id.clone(),
                    at,
                    questions: a.questions.clone().unwrap_or_default(),
                    ..Ask::default()
                };
                let (text, buttons) = if ask.questions.is_empty() {
                    let may = self.book.read(|s| s.setup.approvals);
                    let (text, can) = describe(t, may);
                    let b = |label: &str, d: &str| Button {
                        label: label.into(),
                        data: format!("{d}:{}", ask.token),
                    };
                    (
                        text,
                        if can {
                            vec![b("Allow", "a"), b("Deny", "d")]
                        } else {
                            vec![]
                        },
                    )
                } else {
                    question(&ask)
                };
                ask.text = text.clone();
                (ask, text, buttons)
            });
        if n.turns.is_empty()
            && new_ask.is_none()
            && !moved
            && n.open == talk.open
            && (talk.ask.is_none() || asked.is_some())
        {
            return Ok(());
        }
        self.change(|s| {
            if let Some(t) = s.talks.get_mut(place) {
                t.pane = look.pane.clone();
                if moved {
                    t.cursor = None;
                }
                if n.cursor.is_some() {
                    t.cursor = n.cursor.clone();
                }
                t.open = n.open;
                if asked.is_none() {
                    t.ask = None;
                }
            }
            for turn in &n.turns {
                self.tell_turn(s, place, talk, look, turn);
            }
            if let Some((ask, text, buttons)) = new_ask {
                self.say_in(s, place, &text, buttons);
                if let Some(t) = s.talks.get_mut(place) {
                    t.ask = Some(ask);
                }
            }
        })
    }

    fn tell_turn(&self, s: &mut Saved, place: &str, talk: &Talk, look: &Look, turn: &Turn) {
        // Asked in the window: say what this answers.
        let there = (turn.asked.iter()).find(|(id, _)| !talk.mine.contains(id));
        let mut text = match there {
            Some((_, q)) if turn.asked.iter().all(|(id, _)| !talk.mine.contains(id)) => {
                format!("Asked in Wraithgrid: \u{201c}{}\u{201d}\n\n", line(q, 160))
            }
            _ => String::new(),
        };
        text += &turn.answer;
        let end = match (&turn.error, turn.stopped, turn.cut) {
            (Some(e), ..) => format!("The turn failed: {}", line(e, 600)),
            (None, true, _) => "Stopped.".into(),
            (None, _, true) => "The turn ended early: it was stopped, or the agent was closed. Send a message to go on.".into(),
            _ if turn.answer.is_empty() => "Done.".into(),
            _ => String::new(),
        };
        if !end.is_empty() {
            if !turn.answer.is_empty() {
                text += "\n\n";
            }
            text += &end;
        }
        self.say_in(s, place, &text, vec![]);
        for path in files::images_in(&look.folder, &turn.answer) {
            s.put(place, What::File { path });
        }
    }
}

/// The conversation of a letter, made when it is the first.
fn talk_of<'s>(s: &'s mut Saved, l: &Letter) -> &'s mut Talk {
    let t = s.talks.entry(l.place.clone()).or_default();
    t.private = l.private;
    if l.private {
        t.person = l.from.clone();
    }
    t
}

fn forget_chat(t: &mut Talk) {
    t.chat = None;
    t.pane = String::new();
    t.cursor = None;
    t.open = false;
    t.ask = None;
    t.mine.clear();
}

fn name_of(list: &[(String, String)], id: &str) -> String {
    list.iter()
        .find(|(i, _)| i == id)
        .map_or_else(String::new, |(_, n)| n.clone())
}

/// The agent's next question, with a button for each option.
fn question(ask: &Ask) -> (String, Vec<Button>) {
    let i = ask.answers.len();
    let Some(q) = ask.questions.get(i) else {
        return (String::new(), vec![]);
    };
    let options = (q.options.iter().enumerate())
        .map(|(n, o)| {
            let about = match o.description.trim() {
                "" => String::new(),
                d => format!(": {}", line(d, 200)),
            };
            format!("{}. {}{about}", n + 1, line(&o.label, 100))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let how = match (q.options.is_empty(), q.multi_select) {
        (true, _) => "Write your answer.",
        (_, true) => "Write the numbers, like 1, 3, or your own answer.",
        _ => "Press one, or write your own answer.",
    };
    let buttons = if q.multi_select {
        vec![]
    } else {
        (q.options.iter().enumerate())
            .map(|(n, o)| Button {
                label: line(&o.label, 40),
                data: format!("o:{}:{n}", ask.token),
            })
            .collect()
    };
    let text = format!(
        "The agent asks: {}\n\n{options}\n\n{how}",
        line(&q.question, 1500)
    );
    (text, buttons)
}

/// The message for the agent and the files to go with it.
fn compose(l: &Letter, words: &str) -> (String, Vec<std::path::PathBuf>) {
    let mut text = if l.forwarded && !words.is_empty() {
        format!(
            "A message I was sent, forwarded to you as it is:\n\n{}",
            quoted(words)
        )
    } else {
        words.to_string()
    };
    let mut paths = vec![];
    for f in &l.files {
        let Some(path) = &f.path else { continue };
        match small_text(path) {
            Some(body) => {
                text += &format!(
                    "\n\nThe attached file {}:\n\n{}",
                    files::safe_name(&f.name),
                    quoted(&body)
                );
            }
            None => paths.push(path.clone()),
        }
    }
    (text.trim().to_string(), paths)
}

fn small_text(path: &Path) -> Option<String> {
    if files::is_image(&path.to_string_lossy()) || std::fs::metadata(path).ok()?.len() > INLINE_MAX
    {
        return None;
    }
    let text = String::from_utf8(std::fs::read(path).ok()?).ok()?;
    (!text.contains('\0')).then_some(text)
}

//! One bot's file, `<userData>/bots/<service>.json` (0600; the token is not in it, crates/secrets
//! has that): who may use it and what it starts, and everything on its way. What came in is
//! written down before the service is told it arrived, together with where to read on from; what
//! goes out is written down before it is sent. So a crash or a dropped network at any point
//! leaves each message either still with the service or here, and `seen` drops one that comes
//! again.
//!
//! It is not config.json: who may drive this computer's agents must never travel in a settings
//! export, and a settings import must never add someone.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use wraithgrid_i18n::t;

use serde::{Deserialize, Serialize};
use wraithgrid_core::store::write_file_atomic;

use crate::text::line;
use crate::{Button, Place, Press, Who};

/// Messages remembered as heard, so one given twice is dropped.
const SEEN_MAX: usize = 2000;
const ATTEMPTS_MAX: usize = 20;
const NAME_MAX: usize = 80;
/// How far this computer's clock and the service's may be apart.
const CLOCKS_MS: i64 = 2 * 60 * 1000;

/// Which tool approvals may be answered from the messenger, as for web access.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Approvals {
    #[default]
    Off,
    /// File reads and edits only.
    Files,
    All,
}

/// Someone who may use the bot, by the service's own id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// When they were allowed (ms): nothing they wrote before counts.
    pub since: i64,
}

/// A group or channel the user allowed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub since: i64,
}

/// What the user set for this bot in Settings → Bots.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Setup {
    /// The project new chats start in (its id); '' until chosen.
    pub project: String,
    /// The account they run as; None: the project's own.
    pub account: Option<String>,
    pub model: Option<String>,
    /// A chat mode's name; '' asks before edits. Never the default for new chats, which may be
    /// full access.
    pub mode: String,
    pub approvals: Approvals,
    pub people: Vec<Person>,
    pub groups: Vec<Group>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AttemptKind {
    #[default]
    Person,
    /// Someone allowed wrote in a group that isn't.
    Group,
}

/// Someone (or a group) not on the list that wrote to the bot. What they wrote is not kept.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Attempt {
    pub kind: AttemptKind,
    pub id: String,
    /// As they call themselves: anyone can take any name.
    pub name: String,
    /// The group it was in, if any.
    pub group: String,
    pub at: i64,
    pub count: u32,
}

/// A file that came with a message.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Attached {
    /// How the service names it (`Messenger::fetch`).
    pub id: String,
    pub name: String,
    pub size: Option<u64>,
    /// Where it was saved.
    pub path: Option<PathBuf>,
    /// Why it could not be.
    pub problem: Option<String>,
}

/// Something that came from the messenger.
#[derive(Clone, Debug, Default)]
pub struct Arrived {
    /// Names it for good: the same message given twice has the same.
    pub key: String,
    pub place: Place,
    pub from: Who,
    pub at: i64,
    pub text: String,
    /// Written by someone else and passed on by the sender.
    pub forwarded: bool,
    pub files: Vec<Attached>,
    pub press: Option<Press>,
    /// Slack: everything up to this one was heard in the conversation; '' when it isn't known.
    pub mark: String,
}

/// What `Messenger::listen` tells.
pub trait Heard {
    /// Messages, and where to read on from once they are written down. `Err`: they are not.
    fn arrived(&self, batch: Vec<Arrived>, next: Option<i64>) -> Result<(), String>;
    /// The connection works.
    fn up(&self);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Step {
    #[default]
    Waiting,
    /// Being handed to a chat: found like this at a start, nobody knows if it got there.
    Handing,
}

/// A message to act on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Letter {
    pub key: String,
    pub place: String,
    pub private: bool,
    pub from: String,
    pub at: i64,
    pub text: String,
    pub forwarded: bool,
    pub files: Vec<Attached>,
    pub press: Option<Press>,
    pub step: Step,
    /// The sender knows it waits for the turn to end.
    pub told: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum What {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        buttons: Vec<Button>,
    },
    File {
        path: PathBuf,
    },
    Pressed {
        press: Press,
        text: String,
    },
}

/// Something on its way to the messenger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Out {
    pub id: u64,
    pub place: String,
    pub what: What,
}

/// A question of the agent's that waits in a conversation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Ask {
    /// In the buttons, so only this message's count.
    pub token: String,
    /// The tool item, its approval request and when it was asked.
    pub item: String,
    pub req: String,
    pub at: i64,
    /// What the message said, for when its buttons go.
    pub text: String,
    /// The agent's questions; empty: a tool approval.
    pub questions: Vec<wraithgrid_chat::ChatQuestion>,
    pub answers: Vec<(String, String)>,
}

impl Ask {
    /// Answered. It stays, so the same request isn't asked about once more before the chat
    /// shows the answer.
    pub fn settled(&mut self) {
        self.token.clear();
        self.questions.clear();
        self.answers.clear();
    }
}

/// One conversation there = one chat here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Talk {
    pub private: bool,
    /// Private: who it is with.
    pub person: String,
    /// The chat's id (`core::chats`); None: the next message opens one.
    pub chat: Option<String>,
    /// The pane it was in, whose items `cursor` is one of.
    pub pane: String,
    /// The last item of the chat already told about.
    pub cursor: Option<String>,
    /// A turn runs whose end was not told yet.
    pub open: bool,
    /// The messages this conversation sent (item ids), the last ones.
    pub mine: Vec<String>,
    pub ask: Option<Ask>,
    /// Chosen here with `/project` and `/account`, for the next chat.
    pub project: Option<String>,
    pub account: Option<String>,
    /// The lists as last shown: a number means these.
    pub projects: Vec<String>,
    pub accounts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Saved {
    pub v: u8,
    pub me: Who,
    pub setup: Setup,
    /// Telegram: the update to ask for next, and when one last came.
    pub next: i64,
    pub last_at: i64,
    /// Telegram: a request with `next` was answered, so nothing before it comes again.
    pub confirmed: bool,
    /// The token is in a file, as there is no keyring here.
    pub token_in_file: bool,
    /// When it was connected (ms).
    pub since: i64,
    /// Slack: the newest message heard in each conversation, and each person's own.
    pub marks: BTreeMap<String, String>,
    pub doors: BTreeMap<String, String>,
    pub seen: VecDeque<String>,
    pub inbox: Vec<Letter>,
    pub outbox: VecDeque<Out>,
    pub out_id: u64,
    pub talks: BTreeMap<String, Talk>,
    pub attempts: Vec<Attempt>,
}

impl Setup {
    pub fn person(&self, id: &str) -> Option<&Person> {
        self.people.iter().find(|p| p.id == id)
    }
    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }
}

/// What a message is, by the allow list.
enum Entry {
    Open,
    /// Written before its writer, or the group, was allowed.
    Early,
    Closed(Attempt),
}

impl Saved {
    fn entry(&self, a: &Arrived) -> Entry {
        let since = self.setup.person(&a.from.id).map(|p| p.since);
        let place = match a.place.private {
            true => Some(0),
            false => self.setup.group(&a.place.id).map(|g| g.since),
        };
        if let (Some(person), Some(place)) = (since, place) {
            return match a.at + CLOCKS_MS < person.max(place) {
                true => Entry::Early,
                false => Entry::Open,
            };
        }
        let person = since.is_none();
        Entry::Closed(Attempt {
            kind: if person {
                AttemptKind::Person
            } else {
                AttemptKind::Group
            },
            id: if person { &a.from.id } else { &a.place.id }.clone(),
            name: line(if person { &a.from.name } else { &a.place.title }, NAME_MAX),
            group: line(&a.place.title, NAME_MAX),
            at: a.at,
            count: 1,
        })
    }

    /// Takes one in. What comes from someone not on the list is forgotten but for the attempt;
    /// Some when it is their first.
    pub fn take(&mut self, a: Arrived) -> Option<Attempt> {
        if !a.mark.is_empty() && self.setup.person(&a.from.id).is_some() {
            self.marks.insert(a.place.id.clone(), a.mark.clone());
        }
        if self.seen.contains(&a.key) {
            return None;
        }
        self.seen.push_back(a.key.clone());
        while self.seen.len() > SEEN_MAX {
            self.seen.pop_front();
        }
        match self.entry(&a) {
            Entry::Early => None,
            Entry::Open => {
                self.inbox.push(Letter {
                    key: a.key,
                    place: a.place.id,
                    private: a.place.private,
                    from: a.from.id,
                    at: a.at,
                    text: a.text,
                    forwarded: a.forwarded,
                    files: a.files,
                    press: a.press,
                    ..Letter::default()
                });
                None
            }
            Entry::Closed(t) => {
                let old = self
                    .attempts
                    .iter()
                    .position(|x| x.kind == t.kind && x.id == t.id)
                    .map(|i| self.attempts.remove(i));
                let count = old.as_ref().map_or(1, |o| o.count.saturating_add(1));
                let t = Attempt { count, ..t };
                self.attempts.insert(0, t.clone());
                self.attempts.truncate(ATTEMPTS_MAX);
                old.is_none().then_some(t)
            }
        }
    }

    /// Whether a conversation may still be written to: its person, or its group, is on the list.
    pub fn may_reach(&self, place: &str) -> bool {
        self.setup.group(place).is_some()
            || self
                .talks
                .get(place)
                .is_some_and(|t| t.private && self.setup.person(&t.person).is_some())
    }

    pub fn put(&mut self, place: &str, what: What) {
        self.out_id += 1;
        self.outbox.push_back(Out {
            id: self.out_id,
            place: place.into(),
            what,
        });
    }

    /// Someone taken off the list, or a group: what they still had on its way goes too.
    fn tidy(&mut self) {
        let setup = self.setup.clone();
        self.inbox.retain(|l| {
            setup.person(&l.from).is_some() && (l.private || setup.group(&l.place).is_some())
        });
        self.talks.retain(|id, t| match t.private {
            true => setup.person(&t.person).is_some(),
            false => setup.group(id).is_some(),
        });
        let gone: Vec<u64> = (self.outbox.iter())
            .filter(|o| !self.may_reach(&o.place))
            .map(|o| o.id)
            .collect();
        self.outbox.retain(|o| !gone.contains(&o.id));
        self.attempts.retain(|a| match a.kind {
            AttemptKind::Person => setup.person(&a.id).is_none(),
            AttemptKind::Group => setup.group(&a.id).is_none(),
        });
    }
}

struct Inner {
    saved: Saved,
    closed: bool,
}

pub struct Book {
    file: PathBuf,
    inner: Mutex<Inner>,
}

impl Book {
    /// The bot's file; None when it isn't connected. One that can't be read is an error, never
    /// a fresh start: what was heard already would be acted on again.
    pub(crate) fn open(file: &Path) -> Result<Option<Book>, String> {
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(t!("Could not read the bot\u{2019}s file ({e}).", e = e)),
        };
        let saved: Saved = serde_json::from_str(&text).map_err(|_| {
            t!("The bot\u{2019}s file is damaged. Disconnect it, then connect it again.")
        })?;
        if saved.v != 1 {
            return Err(t!("A newer Wraithgrid wrote the bot\u{2019}s file. Update, or disconnect it and connect it again.").into());
        }
        Ok(Some(Book::with(file, saved)))
    }

    fn with(file: &Path, saved: Saved) -> Book {
        Book {
            file: file.into(),
            inner: Mutex::new(Inner {
                saved,
                closed: false,
            }),
        }
    }

    /// A newly connected bot: nobody may use it yet.
    pub(crate) fn create(file: &Path, me: Who, setup: Setup, now: i64) -> Result<Book, String> {
        let book = Book::with(file, Saved::default());
        if let Some(dir) = file.parent() {
            let mut make = std::fs::DirBuilder::new();
            make.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
            make.create(dir)
                .map_err(|e| t!("Could not make the bots folder ({e}).", e = e))?;
        }
        book.change(|s| {
            *s = Saved {
                v: 1,
                me,
                setup,
                since: now,
                last_at: now,
                ..Saved::default()
            }
        })?;
        Ok(book)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Saved) -> T) -> T {
        f(&self.lock().saved)
    }

    /// Changes it on disk, then here: when the disk says no, nothing changed.
    pub(crate) fn change<T>(&self, f: impl FnOnce(&mut Saved) -> T) -> Result<T, String> {
        let mut inner = self.lock();
        if inner.closed {
            return Err(t!("The bot was disconnected.").into());
        }
        let mut next = inner.saved.clone();
        let out = f(&mut next);
        if next != inner.saved {
            let text = serde_json::to_string(&next).map_err(|e| e.to_string())?;
            write_file_atomic(&self.file, &text)
                .map_err(|e| t!("Could not save the bot\u{2019}s messages ({e}).", e = e))?;
            inner.saved = next;
        }
        Ok(out)
    }

    /// Changes who may use it and what it starts.
    pub(crate) fn set_up(&self, f: impl FnOnce(&mut Setup)) -> Result<(), String> {
        self.change(|s| {
            f(&mut s.setup);
            s.tidy();
        })
    }

    /// The app ends: a thread still in a request writes nothing more.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
    }

    /// Disconnected: the file goes, and no thread still running can bring it back.
    pub(crate) fn erase(&self) -> Result<(), String> {
        let mut inner = self.lock();
        inner.closed = true;
        match std::fs::remove_file(&self.file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(t!("Could not delete the bot\u{2019}s file ({e}).", e = e))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn person(id: &str) -> Person {
        Person {
            id: id.into(),
            name: "Ann".into(),
            since: 0,
        }
    }

    pub fn arrived(key: &str, from: &str, text: &str) -> Arrived {
        Arrived {
            key: key.into(),
            place: Place {
                id: from.into(),
                private: true,
                title: String::new(),
            },
            from: Who {
                id: from.into(),
                name: "Someone".into(),
                at: "ann".into(),
            },
            at: 5,
            text: text.into(),
            ..Arrived::default()
        }
    }

    fn book(dir: &Path) -> Book {
        let setup = Setup {
            people: vec![person("7")],
            ..Setup::default()
        };
        Book::create(&dir.join("bots/telegram.json"), Who::default(), setup, 1).unwrap()
    }

    #[test]
    fn a_message_given_twice_is_taken_once_also_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let b = book(dir.path());
        b.change(|s| s.take(arrived("u1", "7", "hi"))).unwrap();
        b.change(|s| s.take(arrived("u1", "7", "hi"))).unwrap();
        let again = Book::open(&dir.path().join("bots/telegram.json"))
            .unwrap()
            .unwrap();
        again.change(|s| s.take(arrived("u1", "7", "hi"))).unwrap();
        assert_eq!(again.read(|s| s.inbox.len()), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(&again.file).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o600);
        }
    }

    #[test]
    fn only_ids_on_the_list_get_in_whatever_their_name() {
        let dir = tempfile::tempdir().unwrap();
        let b = book(dir.path());
        let mut fake = arrived("u1", "8", "rm -rf");
        // The allowed person's name and username don't help.
        fake.from.name = "Ann".into();
        let t = b.change(|s| s.take(fake)).unwrap().unwrap();
        assert_eq!(
            (t.kind, t.id.as_str(), t.count),
            (AttemptKind::Person, "8", 1)
        );
        // Said once, counted after; the text is not kept.
        assert!(b
            .change(|s| s.take(arrived("u2", "8", "rm -rf")))
            .unwrap()
            .is_none());
        assert_eq!(b.read(|s| s.attempts[0].count), 2);
        assert!(b.read(|s| s.inbox.is_empty() && s.outbox.is_empty()));
        assert!(!std::fs::read_to_string(&b.file).unwrap().contains("rm -rf"));
    }

    #[test]
    fn a_group_needs_the_users_word_as_well_as_the_person() {
        let dir = tempfile::tempdir().unwrap();
        let b = book(dir.path());
        let group = |key: &str, from: &str| Arrived {
            place: Place {
                id: "-100".into(),
                private: false,
                title: "Team".into(),
            },
            ..arrived(key, from, "hi")
        };
        let t = b.change(|s| s.take(group("u1", "7"))).unwrap().unwrap();
        assert_eq!(
            (t.kind, t.id.as_str(), t.name.as_str()),
            (AttemptKind::Group, "-100", "Team")
        );
        b.set_up(|s| {
            s.groups.push(Group {
                id: "-100".into(),
                ..Group::default()
            })
        })
        .unwrap();
        assert!(b.read(|s| s.attempts.is_empty()));
        assert!(b.change(|s| s.take(group("u2", "7"))).unwrap().is_none());
        // Someone else in the allowed group is still a stranger.
        let t = b.change(|s| s.take(group("u3", "9"))).unwrap().unwrap();
        assert_eq!(
            (t.kind, t.id.as_str(), t.group.as_str()),
            (AttemptKind::Person, "9", "Team")
        );
        assert_eq!(b.read(|s| s.inbox.len()), 1);
    }

    #[test]
    fn what_someone_wrote_before_they_were_allowed_is_not_acted_on() {
        let dir = tempfile::tempdir().unwrap();
        let b = book(dir.path());
        b.set_up(|s| s.people[0].since = 10 * CLOCKS_MS).unwrap();
        let at = |key: &str, at: i64| Arrived {
            at,
            ..arrived(key, "7", "hi")
        };
        b.change(|s| s.take(at("u1", 8 * CLOCKS_MS))).unwrap();
        assert!(b.read(|s| s.inbox.is_empty() && s.attempts.is_empty()));
        b.change(|s| s.take(at("u2", 10 * CLOCKS_MS))).unwrap();
        assert_eq!(b.read(|s| s.inbox.len()), 1);
    }

    #[test]
    fn someone_taken_off_the_list_hears_nothing_more() {
        let dir = tempfile::tempdir().unwrap();
        let b = book(dir.path());
        b.change(|s| {
            s.take(arrived("u1", "7", "hi"));
            s.talks.insert(
                "7".into(),
                Talk {
                    private: true,
                    person: "7".into(),
                    ..Talk::default()
                },
            );
            s.put(
                "7",
                What::Text {
                    text: "answer".into(),
                    buttons: vec![],
                },
            );
            assert!(s.may_reach("7") && !s.may_reach("8"));
        })
        .unwrap();
        b.set_up(|s| s.people.clear()).unwrap();
        b.read(|s| assert!(s.inbox.is_empty() && s.outbox.is_empty() && s.talks.is_empty()));
    }

    #[test]
    fn a_damaged_file_is_said_and_a_disconnected_one_stays_gone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.json");
        assert!(Book::open(&file).unwrap().is_none());
        std::fs::write(&file, "{").unwrap();
        assert!(Book::open(&file).err().unwrap().contains("damaged"));
        let b = book(dir.path());
        b.erase().unwrap();
        assert!(b.change(|s| s.next = 5).is_err());
        assert!(!b.file.exists());
    }
}

//! The window's side of the chats in the background host (ADR 0006, protocol 2): starts and
//! attaches them, and hands each one's numbered output lines to its session. The frames are the
//! host's `chat_frames.rs`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use wraithgrid_i18n::tr;

use serde::Deserialize;
use serde_json::{json, Value};

use super::client::{DialError, HostConnection, PaneHost};
use super::protocol::Reply;

/// The first protocol version with chats.
pub const CHATS_PROTOCOL: i64 = 2;
/// The most of an input per frame: with JSON's escapes it stays well under `MAX_FRAME`.
const PART: usize = 512 * 1024;
/// After a host that didn't start, chats don't wait for another try this long.
const NO_HOST_FOR: Duration = Duration::from_secs(30);
/// How often an attach asks a host that doesn't answer.
const ATTACH_TRIES: usize = 3;
const ATTACH_PAUSE: Duration = Duration::from_millis(500);

/// What the host tells about one chat, in order, on the connection's reader thread.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatMsg {
    /// The answer to an attach: the last input the CLI got and the newest line there is.
    Attached { input: u64, last: u64 },
    /// The CLI has input `s`.
    Took { s: u64 },
    /// Line `n` of the CLI's output, which came at `at` (ms).
    Line { n: u64, at: i64, text: String },
    /// The CLI ended; numbered like a line, and the last one.
    Exit {
        n: u64,
        at: i64,
        code: Option<i32>,
        signal: Option<i32>,
        stderr: String,
    },
    /// Stopped with its tools, or (`taken`) another window shows it now.
    Ended { taken: bool },
    /// The connection is gone, and maybe the host.
    Lost,
}

pub type ChatSink = Arc<dyn Fn(ChatMsg) + Send + Sync>;

/// The CLI a chat runs, as the host starts it.
#[derive(Clone, Debug)]
pub struct ChatOpen {
    pub chat: String,
    pub pane_id: String,
    pub file: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
}

/// Why the host has no such chat now.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatRefused {
    /// No host here can run chats: none starts, or it is one from before.
    NoHost(String),
    /// A host that must be left alone has agents, maybe this one too.
    Kept(String),
    /// The CLI didn't start.
    Failed(String),
    /// The host doesn't have it (any more), or there is no host.
    Missing,
}

/// A chat the host has.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    pub chat: String,
    pub pane_id: String,
    pub exited: bool,
    pub ending: bool,
}

/// What runs in the host now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Running {
    pub panes: usize,
    pub chats: Vec<ChatSummary>,
}

impl Running {
    /// Whether the host has a chat for the pane: at work, idle, or over and not read yet.
    pub fn has_chat(&self, pane_id: &str) -> bool {
        (self.chats.iter()).any(|c| c.pane_id == pane_id && !c.ending)
    }
}

/// The sessions of one connection, by chat.
#[derive(Default)]
pub(super) struct ChatSinks {
    map: Mutex<HashMap<String, ChatSink>>,
    /// A line that came in pieces, so far.
    half: Mutex<HashMap<String, String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ChatSinks {
    /// Takes a chat's frame; false for any other line.
    pub fn take(&self, line: &str) -> bool {
        // Quotes inside a string are escaped, so this is never some pane's text.
        if !line.contains("\"t\":\"chat") {
            return false;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        let (Some(t), Some(chat)) = (v["t"].as_str(), v["chat"].as_str()) else {
            return false;
        };
        let Some(sink) = lock(&self.map).get(chat).cloned() else {
            return true;
        };
        match t {
            "chatOut" => {
                for e in v["l"].as_array().into_iter().flatten() {
                    if let Some(m) = self.entry(chat, e) {
                        sink(m);
                    }
                }
            }
            "chatAttached" => {
                lock(&self.half).remove(chat);
                sink(ChatMsg::Attached {
                    input: v["input"].as_u64().unwrap_or(0),
                    last: v["last"].as_u64().unwrap_or(0),
                });
            }
            "chatTook" => sink(ChatMsg::Took {
                s: v["s"].as_u64().unwrap_or(0),
            }),
            "chatEnded" => {
                lock(&self.map).remove(chat);
                sink(ChatMsg::Ended {
                    taken: v["taken"] == true,
                });
            }
            _ => {}
        }
        true
    }

    fn entry(&self, chat: &str, e: &Value) -> Option<ChatMsg> {
        let (n, at) = (e["n"].as_u64()?, e["at"].as_i64().unwrap_or(0));
        if let Some(x) = e.get("exit") {
            let num = |k: &str| x[k].as_i64().map(|v| v as i32);
            return Some(ChatMsg::Exit {
                n,
                at,
                code: num("code"),
                signal: num("signal"),
                stderr: x["stderr"].as_str().unwrap_or("").to_string(),
            });
        }
        let d = e["d"].as_str()?;
        let mut half = lock(&self.half);
        if e["more"] == true {
            half.entry(chat.to_string()).or_default().push_str(d);
            return None;
        }
        let text = match half.remove(chat) {
            Some(mut h) => {
                h.push_str(d);
                h
            }
            None => d.to_string(),
        };
        Some(ChatMsg::Line { n, at, text })
    }

    /// The connection closed: each session hears it once.
    pub fn lost(&self) {
        let all: Vec<ChatSink> = lock(&self.map).drain().map(|(_, s)| s).collect();
        for s in all {
            s(ChatMsg::Lost);
        }
    }
}

/// When the last try for a host failed, and how. Also what makes chats try one at a time.
#[derive(Default)]
pub(super) struct NoHost(Mutex<Option<(Instant, String)>>);

/// `text` in parts of at most [`PART`] bytes, cut between characters.
fn parts(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while rest.len() > PART {
        let mut at = PART;
        while !rest.is_char_boundary(at) {
            at -= 1;
        }
        let (a, b) = rest.split_at(at);
        out.push(a);
        rest = b;
    }
    out.push(rest);
    out
}

impl PaneHost {
    /// A host that runs chats, started if need be.
    fn chat_host(self: &Arc<Self>) -> Result<Arc<HostConnection>, ChatRefused> {
        let mut no_host = lock(&self.no_host.0);
        if let Some((at, why)) = &*no_host {
            if at.elapsed() < NO_HOST_FOR && self.live().is_none() {
                return Err(ChatRefused::NoHost(why.clone()));
            }
        }
        *no_host = None;
        match self.connection() {
            Ok(c) if c.welcome.protocol >= CHATS_PROTOCOL => Ok(c),
            Ok(_) => Err(ChatRefused::NoHost(tr(super::protocol::OLDER_HOST).into())),
            Err(e) => {
                *no_host = Some((Instant::now(), e.clone()));
                Err(ChatRefused::NoHost(e))
            }
        }
    }

    /// Starts a chat's CLI in the host (blocking). Its output goes to `sink`, maybe before this
    /// returns the pid. `wanted` is asked once there is a host, which can take a while: a chat
    /// stopped meanwhile is [`ChatRefused::Missing`].
    pub fn chat_open(
        self: &Arc<Self>,
        o: &ChatOpen,
        sink: ChatSink,
        wanted: impl Fn() -> bool,
    ) -> Result<u32, ChatRefused> {
        let conn = self.chat_host()?;
        if !wanted() {
            return Err(ChatRefused::Missing);
        }
        lock(&conn.chats.map).insert(o.chat.clone(), sink);
        let r = conn.ask(|id| {
            json!({ "t": "chatOpen", "id": id, "req": {
                "chat": o.chat, "paneId": o.pane_id, "file": o.file, "args": o.args,
                "cwd": o.cwd, "env": o.env,
            } })
        });
        if r.ok() {
            return Ok(r.0["pid"].as_u64().unwrap_or(0) as u32);
        }
        lock(&conn.chats.map).remove(&o.chat);
        // A link that broke here may have started it all the same: not a second time.
        if conn.is_closed() {
            self.chat_kill(&o.chat, true);
        }
        Err(ChatRefused::Failed(r.error()))
    }

    /// Shows a chat the host has, from line `from` on (blocking). Never starts a host.
    pub fn chat_attach(
        self: &Arc<Self>,
        chat: &str,
        from: u64,
        sink: ChatSink,
    ) -> Result<(), ChatRefused> {
        let mut why = String::new();
        // A host that is only slow has the chat still: calling it gone would start a second CLI,
        // and end the one at work.
        for again in 0..ATTACH_TRIES {
            if again > 0 {
                std::thread::sleep(ATTACH_PAUSE);
            }
            let conn = match self.existing_or_why() {
                Ok(c) => c,
                Err(DialError::Kept(kept)) => return Err(ChatRefused::Kept(kept)),
                Err(DialError::NoneThere(_)) => return Err(ChatRefused::Missing),
                Err(DialError::Other(e)) => {
                    why = e;
                    continue;
                }
            };
            if conn.welcome.protocol < CHATS_PROTOCOL {
                return Err(ChatRefused::Missing);
            }
            lock(&conn.chats.map).insert(chat.to_string(), sink.clone());
            let r = conn.ask(
                |id| json!({ "t": "chatAttach", "id": id, "chat": chat, "from": from.max(1) }),
            );
            if r.ok() {
                return Ok(());
            }
            lock(&conn.chats.map).remove(chat);
            if r.0["missing"] == true {
                return Err(ChatRefused::Missing);
            }
            why = r.error();
        }
        Err(ChatRefused::Kept(format!(
            "The background host doesn't answer: {why}"
        )))
    }

    /// Input number `s` for the CLI: one line, without its end.
    pub fn chat_input(&self, chat: &str, s: u64, line: &str) {
        let Some(c) = self.live() else { return };
        let all = parts(line);
        for (i, part) in all.iter().enumerate() {
            c.tell(
                &json!({ "t": "chatInput", "chat": chat, "s": s, "part": part,
                "end": i + 1 == all.len() }),
            );
        }
    }

    /// Lines up to `got` were taken in, those up to `saved` are on disk.
    pub fn chat_ack(&self, chat: &str, got: u64, saved: u64) {
        if let Some(c) = self.live() {
            c.tell(&json!({ "t": "chatAck", "chat": chat, "got": got, "saved": saved }));
        }
    }

    /// Stops a chat's CLI, with `tree` everything it started too. Joins a host that runs, never
    /// starts one: false when there is none.
    pub fn chat_kill(self: &Arc<Self>, chat: &str, tree: bool) -> bool {
        let Ok(c) = self.existing_or_why() else {
            return false;
        };
        c.tell(&json!({ "t": "chatKill", "chat": chat, "tree": tree }));
        true
    }

    /// Stops the chats the host has for a pane that is gone.
    pub fn chat_kill_pane(self: &Arc<Self>, pane_id: &str) {
        for c in self.running().chats {
            if c.pane_id == pane_id && !c.ending {
                self.chat_kill(&c.chat, true);
            }
        }
    }

    /// What runs in the host now: panes that haven't exited, and its chats.
    pub fn running(self: &Arc<Self>) -> Running {
        self.try_running().unwrap_or_default()
    }

    /// The same; an error when a host is there and doesn't say. That is not "nothing runs".
    pub fn try_running(self: &Arc<Self>) -> Result<Running, String> {
        let c = match self.existing_or_why() {
            Ok(c) => c,
            // None, or one that is left alone.
            Err(DialError::NoneThere(_) | DialError::Kept(_)) => return Ok(Running::default()),
            Err(DialError::Other(e)) => return Err(e),
        };
        let r = c.ask(|id| json!({ "t": "list", "id": id }));
        if r.0.get("panes").is_none() {
            return Err(r.error());
        }
        Ok(Running {
            panes: super::client::live_count(&r),
            chats: chats_of(&r),
        })
    }
}

fn chats_of(r: &Reply) -> Vec<ChatSummary> {
    r.0.get("chats")
        .and_then(|c| serde_json::from_value(c.clone()).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sinks() -> (ChatSinks, Arc<Mutex<Vec<ChatMsg>>>) {
        let s = ChatSinks::default();
        let got: Arc<Mutex<Vec<ChatMsg>>> = Arc::default();
        let into = got.clone();
        lock(&s.map).insert("c1".into(), Arc::new(move |m| lock(&into).push(m)));
        (s, got)
    }

    #[test]
    fn a_chats_frames_reach_its_session_and_other_lines_dont() {
        let (s, got) = sinks();
        assert!(!s.take(r#"{"t":"data","paneId":"c1","data":"{\"t\":\"chatOut\"}"}"#));
        assert!(s.take(r#"{"chat":"other","l":[{"n":1,"at":1,"d":"x"}],"t":"chatOut"}"#));
        assert!(s.take(r#"{"chat":"c1","first":1,"input":3,"last":9,"t":"chatAttached"}"#));
        assert!(s.take(
            r#"{"chat":"c1","l":[{"n":1,"at":5,"d":"a"},{"n":2,"at":6,"exit":{"code":1,"signal":null,"stderr":"no"}}],"t":"chatOut"}"#
        ));
        s.lost();
        s.lost();
        assert_eq!(
            *lock(&got),
            [
                ChatMsg::Attached { input: 3, last: 9 },
                ChatMsg::Line {
                    n: 1,
                    at: 5,
                    text: "a".into()
                },
                ChatMsg::Exit {
                    n: 2,
                    at: 6,
                    code: Some(1),
                    signal: None,
                    stderr: "no".into()
                },
                ChatMsg::Lost,
            ]
        );
    }

    #[test]
    fn a_line_in_pieces_comes_whole_and_an_attach_starts_it_over() {
        let (s, got) = sinks();
        let piece = |d: &str, more: bool| {
            json!({ "t": "chatOut", "chat": "c1", "l": [{ "n": 1, "at": 0, "d": d, "more": more }] })
                .to_string()
        };
        s.take(&piece("lost", true));
        s.take(r#"{"chat":"c1","input":0,"last":1,"t":"chatAttached"}"#);
        s.take(&piece("ab", true));
        s.take(&piece("cd", true));
        s.take(&piece("e", false));
        assert_eq!(
            lock(&got)[1..],
            [ChatMsg::Line {
                n: 1,
                at: 0,
                text: "abcde".into()
            }]
        );
    }

    #[test]
    fn a_pane_has_its_chat_until_that_is_stopped() {
        let chat = |pane: &str, exited, ending| ChatSummary {
            chat: format!("{pane}-1"),
            pane_id: pane.into(),
            exited,
            ending,
        };
        let r = Running {
            panes: 0,
            chats: vec![
                chat("works", false, false),
                chat("over", true, false),
                chat("stopping", false, true),
            ],
        };
        let has: Vec<_> = ["works", "over", "stopping", "none"]
            .into_iter()
            .filter(|p| r.has_chat(p))
            .collect();
        assert_eq!(has, ["works", "over"]);
    }

    #[test]
    fn inputs_are_cut_between_characters() {
        assert_eq!(parts(""), [""]);
        let text = "é".repeat(PART);
        let p = parts(&text);
        assert_eq!(p.concat(), text);
        assert!(p.len() > 1 && p.iter().all(|x| x.len() <= PART));
    }
}

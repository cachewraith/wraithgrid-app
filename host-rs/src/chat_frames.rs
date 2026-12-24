//! The chat frames of protocol 2 (ADR 0006): what a window asks about chats, checked on arrival
//! like the pane frames of protocol.rs, and what it is told.

use serde_json::{json, Map, Value};

use crate::chat_log::{Body, Entry};
use crate::protocol::{chunk_replay, REPLAY_CHUNK};

/// The first protocol version with chats.
pub const CHATS_PROTOCOL: i64 = 2;

pub struct OpenChat {
    pub chat: String,
    pub pane_id: String,
    pub file: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Vec<(String, String)>,
    /// The window's own words about how it was started, given back on attach.
    pub note: Value,
}

pub enum ChatFrame {
    Open {
        id: u64,
        req: Box<OpenChat>,
    },
    /// Lines after `from - 1` and notes of inputs after `input`, then live ones.
    Attach {
        id: u64,
        chat: String,
        from: u64,
        input: u64,
    },
    /// A part of input `s`; with `end` it is whole. `note` alone writes nothing.
    Input {
        chat: String,
        s: u64,
        after: u64,
        note: Option<Value>,
        part: String,
        end: bool,
    },
    /// Lines up to `got` were taken in; up to `saved` (and inputs up to `input`) are on disk.
    Ack {
        chat: String,
        got: u64,
        saved: u64,
        input: u64,
    },
    Kill {
        chat: String,
        tree: bool,
    },
}

fn token(o: &Map<String, Value>, k: &str) -> Option<String> {
    let s = o.get(k)?.as_str()?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    ((1..=64).contains(&s.len()) && s.bytes().all(plain)).then(|| s.to_string())
}

fn text(o: &Map<String, Value>, k: &str, max: usize) -> Option<String> {
    let s = o.get(k)?.as_str()?;
    (!s.is_empty() && s.len() <= max && !s.contains('\0')).then(|| s.to_string())
}

fn num(o: &Map<String, Value>, k: &str) -> Option<u64> {
    o.get(k)?.as_u64()
}

fn open(o: &Map<String, Value>) -> Option<OpenChat> {
    let list = o.get("args")?.as_array().filter(|a| a.len() <= 512)?;
    Some(OpenChat {
        chat: token(o, "chat")?,
        pane_id: token(o, "paneId")?,
        file: text(o, "file", 4096)?,
        args: list
            .iter()
            .map(|a| a.as_str().map(str::to_string))
            .collect::<Option<_>>()?,
        cwd: text(o, "cwd", 4096)?,
        env: o
            .get("env")?
            .as_object()?
            .iter()
            .map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
            .collect::<Option<_>>()?,
        note: o.get("note").cloned().unwrap_or(Value::Null),
    })
}

pub fn is_chat_frame(v: &Value) -> bool {
    v.get("t")
        .and_then(Value::as_str)
        .is_some_and(|t| t.starts_with("chat"))
}

/// A chat frame, or None when it isn't a proper one (the client is then dropped).
pub fn parse(v: &Value) -> Option<ChatFrame> {
    let o = v.as_object()?;
    Some(match o.get("t")?.as_str()? {
        "chatOpen" => ChatFrame::Open {
            id: num(o, "id")?,
            req: Box::new(open(o.get("req")?.as_object()?)?),
        },
        "chatAttach" => ChatFrame::Attach {
            id: num(o, "id")?,
            chat: token(o, "chat")?,
            from: num(o, "from")?,
            input: num(o, "input")?,
        },
        "chatInput" => ChatFrame::Input {
            chat: token(o, "chat")?,
            s: num(o, "s")?,
            after: num(o, "after")?,
            note: o.get("note").filter(|n| !n.is_null()).cloned(),
            part: o.get("part")?.as_str()?.to_string(),
            end: o.get("end")?.as_bool()?,
        },
        "chatAck" => ChatFrame::Ack {
            chat: token(o, "chat")?,
            got: num(o, "got")?,
            saved: num(o, "saved")?,
            input: num(o, "input")?,
        },
        "chatKill" => ChatFrame::Kill {
            chat: token(o, "chat")?,
            tree: o.get("tree")?.as_bool()?,
        },
        _ => return None,
    })
}

/// Entries as frames, none past `MAX_FRAME`: small ones together, a long line in pieces
/// (`more`: it goes on in the next frame).
pub fn entries(chat: &str, list: &[Entry]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut batch: Vec<Value> = Vec::new();
    let mut size = 0;
    let frame = |l: Vec<Value>| json!({ "t": "chatOut", "chat": chat, "l": l });
    for e in list {
        let whole = match &e.body {
            Body::Exit(t) => {
                let exit: Value = serde_json::from_str(t).unwrap_or(Value::Null);
                json!({ "n": e.n, "at": e.at, "exit": exit })
            }
            Body::Line(t) if t.len() <= REPLAY_CHUNK => json!({ "n": e.n, "at": e.at, "d": &**t }),
            Body::Line(t) => {
                if !batch.is_empty() {
                    out.push(frame(std::mem::take(&mut batch)));
                    size = 0;
                }
                let parts = chunk_replay(t, REPLAY_CHUNK);
                for (i, p) in parts.iter().enumerate() {
                    let more = i + 1 < parts.len();
                    out.push(frame(vec![
                        json!({ "n": e.n, "at": e.at, "d": p, "more": more }),
                    ]));
                }
                continue;
            }
        };
        if size + e.size() > REPLAY_CHUNK && !batch.is_empty() {
            out.push(frame(std::mem::take(&mut batch)));
            size = 0;
        }
        size += e.size();
        batch.push(whole);
    }
    if !batch.is_empty() {
        out.push(frame(batch));
    }
    out
}

/// An input's note since the window's save point.
pub fn note(chat: &str, s: u64, after: u64, note: &Value) -> Value {
    json!({ "t": "chatNote", "chat": chat, "s": s, "after": after, "note": note })
}

/// Attached: how it was started, the last input it got and the newest line there is. `first` past
/// the line asked for means some are gone.
pub fn attached(chat: &str, note: &Value, input: u64, first: u64, last: u64) -> Value {
    json!({ "t": "chatAttached", "chat": chat, "note": note, "input": input, "first": first, "last": last })
}

/// Over for this window: its processes ended after a kill, or (`taken`) another window has it.
pub fn ended(chat: &str, taken: bool) -> Value {
    json!({ "t": "chatEnded", "chat": chat, "taken": taken })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: u64, text: &str) -> Entry {
        Entry {
            n,
            at: 5,
            body: Body::Line(text.into()),
        }
    }

    #[test]
    fn checks_what_a_window_asks() {
        let ok = json!({ "t": "chatOpen", "id": 1, "req": { "chat": "c1", "paneId": "p1",
            "file": "/bin/sh", "args": ["-c", "true"], "cwd": "/", "env": { "A": "1" } } });
        assert!(matches!(parse(&ok), Some(ChatFrame::Open { id: 1, .. })));
        for (at, bad) in [
            ("/req/chat", json!("../x")),
            ("/req/paneId", json!("")),
            ("/req/file", json!("")),
            ("/req/args", json!("-c true")),
            ("/req/env", json!({ "A": 1 })),
        ] {
            let mut v = ok.clone();
            *v.pointer_mut(at).unwrap() = bad;
            assert!(parse(&v).is_none(), "{at}");
        }
        assert!(parse(&json!({ "t": "chatKill", "chat": "c1" })).is_none());
        assert!(parse(&json!({ "t": "chatNope" })).is_none());
        assert!(is_chat_frame(&json!({ "t": "chatNope" })));
        assert!(!is_chat_frame(&json!({ "t": "list" })));
    }

    #[test]
    fn small_lines_go_together_and_a_long_one_in_pieces() {
        let long = "z".repeat(REPLAY_CHUNK * 2 + 10);
        let f = entries(
            "c",
            &[line(1, "a"), line(2, "b"), line(3, &long), line(4, "c")],
        );
        assert_eq!(f.len(), 5);
        assert_eq!(f[0]["l"].as_array().unwrap().len(), 2);
        let back: String = f[1..4]
            .iter()
            .map(|p| p["l"][0]["d"].as_str().unwrap())
            .collect();
        assert_eq!(back, long);
        assert_eq!(f[1]["l"][0]["more"], true);
        assert_eq!(f[3]["l"][0]["more"], false);
        assert_eq!(f[4]["l"][0]["n"], 4);
        assert!(entries("c", &[]).is_empty());
    }
}

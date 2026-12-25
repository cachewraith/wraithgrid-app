//! The Slack bot against a fake Slack on this computer: its Web API over HTTP and Socket Mode
//! over a WebSocket. A message starts a turn and its answer arrives; an event that was never
//! acknowledged, or came while nobody listened, is neither lost nor acted on twice.

mod common;

use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{serve, until, window, Req, Window};
use serde_json::{json, Value};
use tungstenite::Message;
use wraithgrid_bots::*;
use wraithgrid_secrets::{Secret, Store};

const BOT: &str = "xoxb-SECRET-BOT";
const APP: &str = "xapp-SECRET-APP";

#[derive(Default)]
struct Server {
    /// What was written in the conversation, oldest first.
    history: Vec<Value>,
    /// Answers in threads, which the conversation itself doesn't list.
    replies: Vec<Value>,
    /// Envelopes to hand over, and which were acknowledged.
    push: Vec<Value>,
    acked: Vec<String>,
    connections: usize,
    /// Frames sent as they are, once each.
    raw: Vec<Value>,
    sent: Vec<Value>,
    updated: Vec<Value>,
    uploaded: Vec<Vec<u8>>,
    n: usize,
}

struct Fake {
    base: String,
    down: Arc<AtomicBool>,
    s: Arc<Mutex<Server>>,
    /// Hands events over but loses every acknowledgement and the connection.
    deaf: Arc<AtomicBool>,
}

fn socket(s: Arc<Mutex<Server>>, down: Arc<AtomicBool>, deaf: Arc<AtomicBool>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("ws://{}/link", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let (s, down, deaf) = (s.clone(), down.clone(), deaf.clone());
            std::thread::spawn(move || {
                let Ok(mut ws) = tungstenite::accept(c) else {
                    return;
                };
                s.lock().unwrap().connections += 1;
                let hello = json!({ "type": "hello" }).to_string();
                if ws.send(Message::text(hello)).is_err() {
                    return;
                }
                let _ = (ws.get_ref()).set_read_timeout(Some(Duration::from_millis(20)));
                let mut given: Vec<String> = vec![];
                while !down.load(Ordering::SeqCst) {
                    let (raw, next) = {
                        let mut s = s.lock().unwrap();
                        let raw = std::mem::take(&mut s.raw);
                        let id = |e: &Value| e["envelope_id"].as_str().unwrap().to_string();
                        let next: Vec<Value> = (s.push.iter())
                            .filter(|e| !given.contains(&id(e)) && !s.acked.contains(&id(e)))
                            .cloned()
                            .collect();
                        given.extend(next.iter().map(id));
                        (raw, next)
                    };
                    for e in raw.iter().chain(&next) {
                        if ws.send(Message::text(e.to_string())).is_err() {
                            return;
                        }
                    }
                    if let Ok(Message::Text(t)) = ws.read() {
                        if deaf.load(Ordering::SeqCst) {
                            return;
                        }
                        let v: Value = serde_json::from_str(&t).unwrap();
                        let id = v["envelope_id"].as_str().unwrap().to_string();
                        s.lock().unwrap().acked.push(id);
                    }
                }
            });
        }
    });
    at
}

fn fake() -> Fake {
    let s: Arc<Mutex<Server>> = Arc::default();
    let deaf: Arc<AtomicBool> = Arc::default();
    let ws: Arc<Mutex<(String, String)>> = Arc::default();
    let (st, at) = (s.clone(), ws.clone());
    let (base, down) = serve(move |r| answer(r, &st, &at.lock().unwrap()));
    *ws.lock().unwrap() = (base.clone(), socket(s.clone(), down.clone(), deaf.clone()));
    Fake {
        base: format!("{base}/api"),
        down,
        s,
        deaf,
    }
}

fn answer(r: &Req, st: &Mutex<Server>, (base, ws): &(String, String)) -> Option<(u16, Vec<u8>)> {
    let ok = |mut v: Value| {
        v["ok"] = true.into();
        Some((200, v.to_string().into_bytes()))
    };
    let no = |e: &str| {
        let v = json!({ "ok": false, "error": e });
        Some((200, v.to_string().into_bytes()))
    };
    let bearer = |t: &str| (r.headers.to_lowercase()).contains(&t.to_lowercase());
    if r.path == "/upload" {
        assert!(!bearer("SECRET"));
        st.lock().unwrap().uploaded.push(r.body.clone());
        return Some((200, b"OK".to_vec()));
    }
    if let Some(f) = r.path.strip_prefix("/files/") {
        assert!(bearer(BOT));
        return Some((200, format!("bytes of {f}").into_bytes()));
    }
    let method = r.path.strip_prefix("/api/")?;
    if !bearer(if method == "apps.connections.open" {
        APP
    } else {
        BOT
    }) {
        return no("invalid_auth");
    }
    let v: Value = serde_json::from_slice(&r.body).unwrap_or_default();
    let form: Vec<(String, String)> = url::form_urlencoded::parse(&r.body).into_owned().collect();
    let field = |k: &str| {
        let f = form.iter().find(|(x, _)| x == k);
        f.map_or(String::new(), |f| f.1.clone())
    };
    let mut s = st.lock().unwrap();
    match method {
        "auth.test" => ok(json!({ "user_id": "U0BOT000", "user": "wraithgrid", "team": "Acme" })),
        "apps.connections.open" => ok(json!({ "url": ws })),
        "conversations.open" => ok(json!({ "channel": { "id": "D1" } })),
        "conversations.history" => {
            // Newest first, two a page.
            let all: Vec<Value> = s.history.iter().rev().cloned().collect();
            let from: usize = field("cursor").parse().unwrap_or(0);
            let page: Vec<Value> = all.iter().skip(from).take(2).cloned().collect();
            let more = all.len() > from + 2;
            let next = if more {
                (from + 2).to_string()
            } else {
                String::new()
            };
            ok(
                json!({ "messages": page, "has_more": more, "response_metadata": { "next_cursor": next } }),
            )
        }
        "conversations.replies" => {
            // The message it hangs on comes first.
            let mut all: Vec<Value> = (s.history.iter())
                .filter(|m| m["ts"].as_str() == Some(&field("ts")))
                .cloned()
                .collect();
            let newer = |m: &&Value| m["ts"].as_str().unwrap() > field("oldest").as_str();
            all.extend(s.replies.iter().filter(newer).cloned());
            ok(json!({ "messages": all }))
        }
        "chat.postMessage" => {
            s.sent.push(v);
            ok(json!({ "ts": "1.1" }))
        }
        "chat.update" => {
            s.updated.push(v);
            ok(json!({}))
        }
        "files.getUploadURLExternal" => {
            ok(json!({ "upload_url": format!("{base}/upload"), "file_id": "F1" }))
        }
        "files.completeUploadExternal" => ok(json!({})),
        _ => no("unknown_method"),
    }
}

impl Fake {
    /// Written in the conversation; `event`: and handed over as an event.
    fn writes(&self, from: &str, more: Value, event: bool) {
        let mut s = self.s.lock().unwrap();
        s.n += 1;
        let ts = format!("4000000000.{:06}", s.n);
        let mut m = json!({ "type": "message", "user": from, "ts": ts });
        for (k, v) in more.as_object().unwrap() {
            m[k] = v.clone();
        }
        s.history.push(m.clone());
        if event {
            m["channel"] = if from == "U0ANN000" { "D1" } else { "D2" }.into();
            m["channel_type"] = "im".into();
            let id = format!("e{}", s.n);
            s.push.push(
                json!({ "envelope_id": id, "type": "events_api", "payload": { "event": m } }),
            );
        }
    }
    fn says(&self, text: &str) {
        self.writes("U0ANN000", json!({ "text": text }), true);
    }
    fn press(&self, value: &str) {
        let mut s = self.s.lock().unwrap();
        s.n += 1;
        let id = format!("e{}", s.n);
        s.push.push(
            json!({ "envelope_id": id, "type": "interactive", "payload": {
                "type": "block_actions", "user": { "id": "U0ANN000", "name": "ann" },
                "channel": { "id": "D1" }, "container": { "message_ts": "1.1" },
                "actions": [{ "action_id": "b0", "value": value, "action_ts": id }],
            }}),
        );
    }
    fn texts(&self) -> Vec<String> {
        let s = self.s.lock().unwrap();
        let text = |m: &Value| {
            assert_eq!(m["channel"], "D1");
            let t = m["markdown_text"].as_str().or(m["text"].as_str());
            t.unwrap().to_string()
        };
        s.sent.iter().map(text).collect()
    }
    fn heard(&self, part: &str) -> usize {
        self.texts().iter().filter(|t| t.contains(part)).count()
    }
    fn all_acked(&self) -> bool {
        let s = self.s.lock().unwrap();
        s.push.len() == s.acked.len()
    }
}

fn bots(dir: &Path, base: &str) -> Bots {
    let (home, base) = (dir.to_path_buf(), base.to_string());
    Bots::with(
        dir,
        Box::new(move || Store::with(&home, None)),
        Box::new(move |_, t| {
            let app = t.app.clone().unwrap();
            Arc::new(Slack::new(t.bot.clone(), app, &base, Arc::new(ureq_http)))
        }),
    )
}

fn tokens(app: &str) -> Tokens {
    Tokens {
        bot: Secret::parse(BOT).unwrap(),
        app: Some(Secret::parse(app).unwrap()),
    }
}

/// Connected, for Ann, in project App.
fn connected(dir: &Path, f: &Fake, w: &Arc<Window>) -> Bots {
    let b = bots(dir, &f.base);
    b.start(w.clone());
    let setup = Setup {
        project: "w1".into(),
        people: vec![Person {
            id: "U0ANN000".into(),
            name: "Ann".into(),
            since: now_ms(),
        }],
        ..Setup::default()
    };
    b.connect(Platform::Slack, tokens(APP), setup).unwrap();
    until("connected", || {
        b.view(Platform::Slack).unwrap().up.then_some(())
    });
    b
}

fn prompts(w: &Window) -> Vec<String> {
    let w = w.w.lock().unwrap();
    w.got.iter().map(|g| g.1.clone()).collect()
}

fn settle() {
    std::thread::sleep(Duration::from_millis(1500));
}

#[test]
fn a_message_starts_a_turn_and_its_answer_arrives() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = connected(dir.path(), &f, &w);
    // A stranger is not answered.
    f.writes("U0EVE000", json!({ "text": "hello?" }), true);
    f.says("fix &lt;Login&gt;");
    until("the answer", || {
        (f.heard("Answer to: fix <Login>") == 1).then_some(())
    });
    until("the stranger", || {
        let v = b.view(Platform::Slack).unwrap();
        v.attempts.iter().any(|a| a.id == "U0EVE000").then_some(())
    });
    until("acknowledged", || f.all_acked().then_some(()));
    assert_eq!((prompts(&w).len(), f.texts().len()), (1, 1));
    let m = f.s.lock().unwrap().sent[0].clone();
    assert_eq!(
        (&m["unfurl_links"], &m["unfurl_media"]),
        (&json!(false), &json!(false))
    );
    // Another account of another CLI: the conversation stays with the chat.
    f.says("!account cody");
    until("switched", || {
        (f.heard("goes on as Cody") == 1).then_some(())
    });
    f.says("and now");
    until("the next", || {
        (f.heard("Answer to: and now") == 1).then_some(())
    });
    let who: Vec<String> =
        w.w.lock()
            .unwrap()
            .got
            .iter()
            .map(|g| g.0.clone())
            .collect();
    assert_eq!(who, ["a1", "a3"]);
    let book = std::fs::read_to_string(dir.path().join("bots/slack.json")).unwrap();
    assert!(!book.contains("SECRET"));
    b.disconnect(Platform::Slack).unwrap();
    for gone in ["bots/slack.json", "secrets/slack-bot", "secrets/slack-app"] {
        assert!(!dir.path().join(gone).exists(), "{gone}");
    }
}

#[test]
fn a_network_that_drops_loses_nothing_and_repeats_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let _b = connected(dir.path(), &f, &w);
    // Its acknowledgement never got to Slack, which hands it over again; it is in the
    // conversation too.
    f.deaf.store(true, Ordering::SeqCst);
    f.says("one");
    until("handed over again", || {
        (f.s.lock().unwrap().connections >= 3).then_some(())
    });
    f.deaf.store(false, Ordering::SeqCst);
    until("one", || (f.heard("Answer to: one") == 1).then_some(()));
    // Gone long enough that Slack gave up on the events: they are only in the conversation.
    f.down.store(true, Ordering::SeqCst);
    for text in ["two", "three", "four"] {
        f.writes("U0ANN000", json!({ "text": text }), false);
    }
    f.writes(
        "U0BOT000",
        json!({ "text": "mine", "bot_id": "B1", "reply_count": 1 }),
        false,
    );
    // And one in a thread under that.
    f.writes(
        "U0ANN000",
        json!({ "text": "five", "thread_ts": "x" }),
        false,
    );
    {
        let mut s = f.s.lock().unwrap();
        let reply = s.history.pop().unwrap();
        s.replies.push(reply);
    }
    settle();
    f.down.store(false, Ordering::SeqCst);
    until("the rest", || {
        (f.heard("Answer to: five") == 1).then_some(())
    });
    f.says("six");
    until("six", || (f.heard("Answer to: six") == 1).then_some(()));
    settle();
    let all = ["one", "two", "three", "four", "five", "six"];
    assert_eq!(prompts(&w), all);
    assert_eq!(f.texts(), all.map(|t| format!("Answer to: {t}")));
}

#[test]
fn a_restart_and_a_new_connection_lose_nothing_and_repeat_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = connected(dir.path(), &f, &w);
    f.says("one");
    until("one", || (f.heard("Answer to: one") == 1).then_some(()));
    // Slack asks for a new connection, as it does every few hours.
    let before = f.s.lock().unwrap().connections;
    f.s.lock().unwrap().raw = vec![json!({ "type": "disconnect", "reason": "refresh_requested" })];
    until("a new connection", || {
        (f.s.lock().unwrap().connections > before).then_some(())
    });
    f.says("two");
    until("two", || (f.heard("Answer to: two") == 1).then_some(()));
    drop(b);
    // Slack still notices the old connection is gone, then has events for nobody.
    settle();
    f.writes("U0ANN000", json!({ "text": "three" }), false);
    let b = bots(dir.path(), &f.base);
    b.start(w.clone());
    until("three", || (f.heard("Answer to: three") == 1).then_some(()));
    settle();
    assert_eq!(prompts(&w), ["one", "two", "three"]);
    assert_eq!(f.texts().len(), 3);
    drop(b);
}

#[test]
fn buttons_and_files_work() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("plan.txt"), b"the plan").unwrap();
    let (f, w) = (fake(), window(&project.to_string_lossy()));
    let b = connected(dir.path(), &f, &w);
    b.set_up(Platform::Slack, |s| s.approvals = Approvals::All)
        .unwrap();
    w.w.lock().unwrap().answers = false;
    let here = f.base.trim_end_matches("/api").to_string();
    f.writes(
        "U0ANN000",
        json!({ "text": "look", "subtype": "file_share", "files": [
            { "id": "F1", "name": "x.png", "size": 9, "url_private_download": format!("{here}/files/x.png") },
            { "id": "F2", "name": "doc", "is_external": true, "url_private_download": "https://evil.test/x" },
        ]}),
        true,
    );
    until("the agent", || (prompts(&w).len() == 1).then_some(()));
    let path = w.w.lock().unwrap().got[0].2.clone();
    assert_eq!(path.len(), 1);
    assert_eq!(std::fs::read(&path[0]).unwrap(), b"bytes of x.png");
    until("the other file", || {
        (f.heard("but without: doc") == 1).then_some(())
    });
    w.w.lock().unwrap().only().ask("rm *.o <now>");
    let ask = until("buttons", || {
        let s = f.s.lock().unwrap();
        s.sent.iter().find(|m| m["blocks"].is_array()).cloned()
    });
    // Shown as it is, not marked up.
    assert_eq!(ask["blocks"][0]["text"]["type"], "plain_text");
    assert!(ask["blocks"][0]["text"]["text"]
        .as_str()
        .unwrap()
        .contains("rm *.o <now>"));
    f.press(ask["blocks"][1]["elements"][0]["value"].as_str().unwrap());
    until("ran", || (f.heard("Ran it.") == 1).then_some(()));
    until("no buttons left", || {
        let s = f.s.lock().unwrap();
        let u = s.updated.first()?;
        assert_eq!(
            (&u["ts"], u["blocks"].as_array().unwrap().len()),
            (&json!("1.1"), 1)
        );
        Some(())
    });
    f.says("!file plan.txt");
    until("a file back", || {
        (f.s.lock().unwrap().uploaded.first()? == b"the plan").then_some(())
    });
}

#[test]
fn a_wrong_token_is_said_without_it_and_kept_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = bots(dir.path(), &f.base);
    b.start(w);
    let go = |t| b.connect(Platform::Slack, t, Setup::default()).unwrap_err();
    let e = go(tokens("xapp-WRONG"));
    assert!(
        e.contains("accept the token") && !e.contains("WRONG"),
        "{e}"
    );
    let e = go(tokens("xoxb-WRONG"));
    assert!(e.contains("xapp-") && !e.contains("WRONG"), "{e}");
    assert!(!dir.path().join("secrets").exists() && !b.any());
}

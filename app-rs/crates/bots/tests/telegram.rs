//! The Telegram bot against a fake server on this computer that keeps updates and their
//! confirmation as the real one does: a message starts a turn and its answer arrives; a network
//! that drops, or an app that stops, at any point loses nothing and repeats nothing.

mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{serve, until, window, Window};
use serde_json::{json, Value};
use wraithgrid_bots::*;
use wraithgrid_core::chats;
use wraithgrid_secrets::{Secret, Store};

const TOKEN: &str = "123456:SECRET-TOKEN";

#[derive(Default)]
struct Server {
    updates: Vec<Value>,
    next: i64,
    /// (chat, text) of each message that arrived.
    sent: Vec<(String, String)>,
    /// Buttons' data of the last message that had any.
    buttons: Vec<String>,
    files: Vec<(String, Vec<u8>)>,
    edits: Vec<String>,
}

struct Fake {
    base: String,
    down: Arc<AtomicBool>,
    s: Arc<Mutex<Server>>,
    /// Takes this many `getUpdates` and closes the connection instead of answering.
    lose: Arc<AtomicUsize>,
}

fn fake() -> Fake {
    let s: Arc<Mutex<Server>> = Arc::default();
    let lose: Arc<AtomicUsize> = Arc::default();
    let (st, ls) = (s.clone(), lose.clone());
    let (base, down) = serve(move |r| {
        let ok = |v: Value| {
            Some((
                200,
                json!({ "ok": true, "result": v }).to_string().into_bytes(),
            ))
        };
        if let Some(f) = r.path.strip_prefix(&format!("/file/bot{TOKEN}/")) {
            return Some((200, format!("bytes of {f}").into_bytes()));
        }
        let Some(method) = r.path.strip_prefix(&format!("/bot{TOKEN}/")) else {
            let no = json!({ "ok": false, "error_code": 401, "description": "Unauthorized" });
            return Some((401, no.to_string().into_bytes()));
        };
        let v: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        let chat = |v: &Value| v["chat_id"].as_str().unwrap_or_default().to_string();
        match method {
            "getMe" => {
                ok(json!({ "id": 1, "is_bot": true, "first_name": "My bot", "username": "my_bot" }))
            }
            "getWebhookInfo" => ok(json!({ "url": "" })),
            "getFile" => {
                ok(json!({ "file_path": format!("docs/{}", v["file_id"].as_str().unwrap()) }))
            }
            "getUpdates" => {
                let end = Instant::now() + Duration::from_millis(200);
                loop {
                    let mut s = st.lock().unwrap();
                    if let Some(o) = v["offset"].as_i64() {
                        s.updates.retain(|u| u["update_id"].as_i64().unwrap() >= o);
                    }
                    if !s.updates.is_empty() {
                        if ls.load(Ordering::SeqCst) > 0 {
                            ls.fetch_sub(1, Ordering::SeqCst);
                            return None;
                        }
                        return ok(json!(s.updates));
                    }
                    drop(s);
                    if Instant::now() > end {
                        return ok(json!([]));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            "sendMessage" => {
                let mut s = st.lock().unwrap();
                s.sent.push((chat(&v), v["text"].as_str().unwrap().into()));
                if let Some(rows) = v["reply_markup"]["inline_keyboard"].as_array() {
                    s.buttons = (rows.iter())
                        .map(|r| r[0]["callback_data"].as_str().unwrap().to_string())
                        .collect();
                }
                ok(json!({}))
            }
            "editMessageText" => {
                st.lock()
                    .unwrap()
                    .edits
                    .push(v["text"].as_str().unwrap().into());
                ok(json!({}))
            }
            "sendDocument" | "sendPhoto" => {
                let what = method.to_string();
                st.lock().unwrap().files.push((what, r.body.clone()));
                ok(json!({}))
            }
            _ => ok(json!(true)),
        }
    });
    Fake {
        base,
        down,
        s,
        lose,
    }
}

impl Fake {
    fn push(&self, from: i64, more: Value) {
        let mut s = self.s.lock().unwrap();
        s.next += 1;
        let mut m = json!({
            "message_id": s.next, "date": 1_700_000_000,
            "from": { "id": from, "is_bot": false, "first_name": "Ann" },
            "chat": { "id": from, "type": "private" },
        });
        for (k, v) in more.as_object().unwrap() {
            m[k] = v.clone();
        }
        let u = json!({ "update_id": 100 + s.next, "message": m });
        s.updates.push(u);
    }
    fn says(&self, from: i64, text: &str) {
        self.push(from, json!({ "text": text }));
    }
    fn press(&self, from: i64, data: &str) {
        let mut s = self.s.lock().unwrap();
        s.next += 1;
        let u = json!({ "update_id": 100 + s.next, "callback_query": {
            "id": "q", "from": { "id": from, "first_name": "Ann" }, "data": data,
            "message": { "message_id": 5, "chat": { "id": from, "type": "private" } },
        }});
        s.updates.push(u);
    }
    fn texts(&self) -> Vec<String> {
        let s = self.s.lock().unwrap();
        s.sent.iter().map(|(_, t)| t.clone()).collect()
    }
    fn heard(&self, part: &str) -> usize {
        self.texts().iter().filter(|t| t.contains(part)).count()
    }
}

fn bots(dir: &Path, base: &str) -> Bots {
    let (home, base) = (dir.to_path_buf(), base.to_string());
    Bots::with(
        dir,
        Box::new(move || Store::with(&home, None)),
        Box::new(move |_, t| Arc::new(Telegram::new(t.bot.clone(), &base, Arc::new(ureq_http)))),
    )
}

/// As `bots`, but no file ever gets out in time.
fn slow_bots(dir: &Path, base: &str) -> Bots {
    let (home, base) = (dir.to_path_buf(), base.to_string());
    let http: Http = Arc::new(|r| match r.url.ends_with("/sendDocument") {
        true => Err(NoAnswer::Slow),
        false => ureq_http(r),
    });
    Bots::with(
        dir,
        Box::new(move || Store::with(&home, None)),
        Box::new(move |_, t| Arc::new(Telegram::new(t.bot.clone(), &base, http.clone()))),
    )
}

fn tokens() -> Tokens {
    Tokens {
        bot: Secret::parse(TOKEN).unwrap(),
        app: None,
    }
}

fn start(b: &Bots, w: &Arc<Window>) {
    b.start(w.clone());
}

/// Connected, for user 7, in project App.
fn connected(dir: &Path, f: &Fake, w: &Arc<Window>) -> Bots {
    connect(bots(dir, &f.base), w)
}

fn connect(b: Bots, w: &Arc<Window>) -> Bots {
    start(&b, w);
    let setup = Setup {
        project: "w1".into(),
        ..Setup::default()
    };
    b.connect(Platform::Telegram, tokens(), setup).unwrap();
    allow(&b);
    b
}

fn allow(b: &Bots) {
    b.set_up(Platform::Telegram, |s| {
        s.people.push(Person {
            id: "7".into(),
            name: "Ann".into(),
            since: 0,
        })
    })
    .unwrap();
}

fn prompts(w: &Window) -> Vec<String> {
    let w = w.w.lock().unwrap();
    w.got.iter().map(|g| g.1.clone()).collect()
}

/// Long enough for anything wrong to have happened too.
fn settle() {
    std::thread::sleep(Duration::from_millis(1500));
}

#[test]
fn a_message_starts_a_turn_and_its_answer_arrives() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = connected(dir.path(), &f, &w);
    f.says(7, "fix the login");
    until("the answer", || {
        (f.heard("Answer to: fix the login") == 1).then_some(())
    });
    f.says(7, "and the logout");
    until("the next", || {
        (f.heard("Answer to: and the logout") == 1).then_some(())
    });
    // One conversation, one chat, in the project and mode of Settings.
    let world = w.w.lock().unwrap();
    assert_eq!((world.chats.len(), world.got[0].0.as_str()), (1, "a1"));
    assert_eq!(world.setup[0].mode, "");
    drop(world);
    // The token is only in its own file.
    let book = std::fs::read_to_string(dir.path().join("bots/telegram.json")).unwrap();
    assert!(!book.contains("SECRET"));
    assert!(b.view(Platform::Telegram).unwrap().up);
    b.disconnect(Platform::Telegram).unwrap();
    assert!(b.view(Platform::Telegram).is_none() && !b.any());
    assert!(!dir.path().join("bots/telegram.json").exists());
    assert!(!dir.path().join("secrets/telegram-bot").exists());
}

#[test]
fn a_stranger_gets_no_answer_and_the_user_sees_them() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = connected(dir.path(), &f, &w);
    f.says(8, "hello?");
    f.says(8, "/status");
    f.press(8, "a:whatever");
    until("the attempt", || {
        let v = b.view(Platform::Telegram).unwrap();
        (v.attempts.first()?.count == 3).then_some(())
    });
    settle();
    assert!(f.texts().is_empty() && prompts(&w).is_empty());
    let seen = w.w.lock().unwrap().strangers.clone();
    assert_eq!(
        (seen.len(), seen[0].id.as_str(), seen[0].name.as_str()),
        (1, "8", "Ann")
    );
}

#[test]
fn a_network_that_drops_loses_nothing_and_repeats_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let _b = connected(dir.path(), &f, &w);
    // The server gave the message, but the answer never got here: it comes again.
    f.lose.store(2, Ordering::SeqCst);
    f.says(7, "one");
    until("one", || (f.heard("Answer to: one") == 1).then_some(()));
    // Gone while the agent works: the answer waits here, new messages wait there.
    w.w.lock().unwrap().answers = false;
    f.says(7, "two");
    until("two at the agent", || {
        (prompts(&w).len() == 2).then_some(())
    });
    f.down.store(true, Ordering::SeqCst);
    w.w.lock().unwrap().only().end("Answer to: two");
    w.w.lock().unwrap().answers = true;
    f.says(7, "three");
    settle();
    assert_eq!(f.heard("two"), 0);
    f.down.store(false, Ordering::SeqCst);
    until("the rest", || {
        (f.heard("Answer to: three") == 1).then_some(())
    });
    settle();
    assert_eq!(prompts(&w), ["one", "two", "three"]);
    assert_eq!(
        f.texts(),
        ["Answer to: one", "Answer to: two", "Answer to: three"]
    );
}

#[test]
fn a_restart_at_any_point_loses_nothing_and_repeats_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = connected(dir.path(), &f, &w);
    // Heard, but the window can't take it yet: the app stops.
    w.w.lock().unwrap().away = true;
    f.says(7, "one");
    until("written down", || {
        let t = std::fs::read_to_string(dir.path().join("bots/telegram.json")).ok()?;
        t.contains("\"one\"").then_some(())
    });
    drop(b);
    w.w.lock().unwrap().away = false;
    w.w.lock().unwrap().answers = false;
    let b = bots(dir.path(), &f.base);
    start(&b, &w);
    until("one at the agent", || {
        (prompts(&w).len() == 1).then_some(())
    });
    // The app stops with the turn running; its answer is in the saved chat at the next start.
    drop(b);
    w.w.lock().unwrap().only().end("Answer to: one");
    f.says(7, "two");
    let b = bots(dir.path(), &f.base);
    w.w.lock().unwrap().answers = true;
    start(&b, &w);
    until("both", || (f.heard("Answer to: two") == 1).then_some(()));
    // Stopped between a message's arrival and this, it can't know, and sends that one again.
    until("written down as sent", || {
        let t = std::fs::read_to_string(dir.path().join("bots/telegram.json")).ok()?;
        let v: Value = serde_json::from_str(&t).ok()?;
        v["outbox"].as_array()?.is_empty().then_some(())
    });
    // Once more, with nothing new.
    drop(b);
    let b = bots(dir.path(), &f.base);
    start(&b, &w);
    settle();
    assert_eq!(prompts(&w), ["one", "two"]);
    assert_eq!(f.texts(), ["Answer to: one", "Answer to: two"]);
    drop(b);
}

#[test]
fn stopped_while_handing_over_the_sender_is_told_and_the_agent_is_not_asked_twice() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    // What is on disk at the moment the agent gets the message, as a power cut would leave it.
    let at = dir.path().join("at-that-moment");
    let (from, to) = (dir.path().join("bots/telegram.json"), at.clone());
    *w.on_send.lock().unwrap() = Some(Box::new(move || {
        let _ = std::fs::copy(&from, &to);
    }));
    let b = connected(dir.path(), &f, &w);
    f.says(7, "deploy it");
    until("the answer", || (f.heard("Answer to") == 1).then_some(()));
    drop(b);
    *w.on_send.lock().unwrap() = None;
    std::fs::copy(&at, dir.path().join("bots/telegram.json")).unwrap();
    let b = bots(dir.path(), &f.base);
    start(&b, &w);
    until("the notice", || {
        (f.heard("It may not have arrived") == 1).then_some(())
    });
    settle();
    assert_eq!(prompts(&w), ["deploy it"]);
    drop(b);
}

#[test]
fn the_conversation_stays_with_the_chat_when_it_switches_account() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let _b = connected(dir.path(), &f, &w);
    f.says(7, "one");
    until("one", || (f.heard("Answer to: one") == 1).then_some(()));
    f.says(7, "/accounts");
    until("the list", || {
        (f.heard("1. Work (now)\n2. Home\n3. Cody") == 1).then_some(())
    });
    // Another account of the same CLI, then another CLI, which gives the chat a new pane.
    f.says(7, "/account 2");
    until("Home", || (f.heard("goes on as Home") == 1).then_some(()));
    f.says(7, "two");
    until("two", || (f.heard("Answer to: two") == 1).then_some(()));
    f.says(7, "/account cody");
    until("Cody", || (f.heard("goes on as Cody") == 1).then_some(()));
    until("the handoff's answer", || {
        (f.heard("I have read") == 1).then_some(())
    });
    f.says(7, "three");
    until("three", || (f.heard("Answer to: three") == 1).then_some(()));
    let world = w.w.lock().unwrap();
    let who: Vec<&str> = world.got.iter().map(|g| g.0.as_str()).collect();
    assert_eq!(who, ["a1", "a2", "a3"]);
    // Still the one chat, by the id it began with.
    let panes: Vec<_> = world
        .config
        .workspaces
        .iter()
        .flat_map(|x| &x.panes)
        .collect();
    assert_eq!(panes.len(), 1);
    assert_eq!(chats::shown_id(&world.config, panes[0]), "p1");
    assert_ne!(panes[0].id, "p1");
}

#[test]
fn approving_from_there_is_off_until_the_user_turns_it_on() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = connected(dir.path(), &f, &w);
    w.w.lock().unwrap().answers = false;
    f.says(7, "clean up");
    until("the agent", || (prompts(&w).len() == 1).then_some(()));
    w.w.lock().unwrap().only().ask("rm -rf build");
    until("told", || (f.heard("rm -rf build") == 1).then_some(()));
    assert!(f.s.lock().unwrap().buttons.is_empty());
    assert_eq!(f.heard("Answer it in Wraithgrid"), 1);
    // Answered in the window; then on, and asked again.
    w.w.lock().unwrap().only().end("Left it.");
    until("done", || (f.heard("Left it.") == 1).then_some(()));
    b.set_up(Platform::Telegram, |s| s.approvals = Approvals::All)
        .unwrap();
    f.says(7, "again");
    until("the agent again", || (prompts(&w).len() == 2).then_some(()));
    w.w.lock().unwrap().only().ask("rm -rf dist");
    let allow = until("buttons", || f.s.lock().unwrap().buttons.first().cloned());
    assert!(allow.len() <= 64);
    // A stranger's press and a made-up one do nothing.
    f.press(8, &allow);
    f.press(7, "a:0000");
    until("the made-up one", || {
        let s = f.s.lock().unwrap();
        s.edits
            .iter()
            .any(|e| e.contains("waiting any more"))
            .then_some(())
    });
    assert!(w.w.lock().unwrap().only().busy);
    f.press(7, &allow);
    until("ran", || (f.heard("Ran it.") == 1).then_some(()));
    // The same button once more: over.
    f.press(7, &allow);
    until("over", || {
        let s = f.s.lock().unwrap();
        let n = s
            .edits
            .iter()
            .filter(|e| e.contains("waiting any more"))
            .count();
        (n == 2).then_some(())
    });
    assert_eq!(f.heard("rm -rf dist"), 1);
}

/// The app closed with a question open, and its chat went on in the background host (#285). The
/// answer came meanwhile: it waits until the chat has caught up, and nothing is asked twice.
#[test]
fn an_answer_given_while_the_app_was_closed_reaches_a_chat_that_went_on_without_it() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = connected(dir.path(), &f, &w);
    b.set_up(Platform::Telegram, |s| s.approvals = Approvals::All)
        .unwrap();
    w.w.lock().unwrap().answers = false;
    f.says(7, "clean up");
    until("the agent", || (prompts(&w).len() == 1).then_some(()));
    w.w.lock().unwrap().only().ask("rm -rf dist");
    let allow = until("buttons", || f.s.lock().unwrap().buttons.first().cloned());
    drop(b);
    f.press(7, &allow);
    w.w.lock().unwrap().behind = true;
    let b = bots(dir.path(), &f.base);
    start(&b, &w);
    settle();
    assert!(f.s.lock().unwrap().edits.is_empty());
    assert_eq!(f.texts().len(), 1);
    w.w.lock().unwrap().behind = false;
    until("ran", || (f.heard("Ran it.") == 1).then_some(()));
    settle();
    assert_eq!(f.s.lock().unwrap().edits.len(), 1);
    assert_eq!((f.heard("rm -rf dist"), f.texts().len()), (1, 2));
}

#[test]
fn files_go_both_ways() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("shot.png"), b"PNG").unwrap();
    std::fs::write(project.join("plan.txt"), b"the plan").unwrap();
    let (f, w) = (fake(), window(&project.to_string_lossy()));
    let _b = connected(dir.path(), &f, &w);
    f.push(7, json!({ "caption": "look", "document": { "file_id": "x.bin", "file_name": "../../x.png", "file_size": 9 } }));
    f.push(7, json!({ "document": { "file_id": "big", "file_name": "big.iso", "file_size": 21 * 1024 * 1024 } }));
    until("the file", || (prompts(&w).len() == 1).then_some(()));
    let path = w.w.lock().unwrap().got[0].2[0].clone();
    assert!(
        path.starts_with(dir.path().join("bots/files/telegram")),
        "{path:?}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"bytes of docs/x.bin");
    until("the large one", || {
        (f.heard("over 20 MB") == 1).then_some(())
    });
    f.says(7, "/file plan.txt");
    until("a file back", || {
        (f.s.lock().unwrap().files.len() == 1).then_some(())
    });
    f.says(7, "/file ../secrets/telegram-bot");
    until("refused", || {
        (f.heard("Only files inside") == 1).then_some(())
    });
    // An image the answer shows comes with it.
    f.says(7, "![shot](shot.png)");
    until("the image", || {
        (f.s.lock().unwrap().files.len() == 2).then_some(())
    });
    let s = f.s.lock().unwrap();
    assert_eq!(
        (s.files[0].0.as_str(), s.files[1].0.as_str()),
        ("sendDocument", "sendPhoto")
    );
    assert!(String::from_utf8_lossy(&s.files[0].1).contains("the plan"));
}

#[test]
fn a_file_too_slow_to_send_is_given_up_and_holds_nothing_back_for_ever() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("plan.txt"), b"the plan").unwrap();
    let (f, w) = (fake(), window(&project.to_string_lossy()));
    let _b = connect(slow_bots(dir.path(), &f.base), &w);
    f.says(7, "one");
    until("one", || (f.heard("Answer to: one") == 1).then_some(()));
    f.says(7, "/file plan.txt");
    f.says(7, "two");
    until("two", || (f.heard("Answer to: two") == 1).then_some(()));
    until("the file's end", || {
        (f.heard("plan.txt was not sent") == 1).then_some(())
    });
}

#[cfg(unix)]
#[test]
fn a_full_disk_never_gives_the_agent_a_message_twice() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = connected(dir.path(), &f, &w);
    let folder = dir.path().join("bots");
    let writable = |on: bool| {
        let mode = if on { 0o700 } else { 0o500 };
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    // From the moment the agent gets it, nothing can be written down.
    let at = folder.clone();
    *w.on_send.lock().unwrap() = Some(Box::new(move || {
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o500)).unwrap();
    }));
    f.says(7, "deploy it");
    until("the agent", || (!prompts(&w).is_empty()).then_some(()));
    std::thread::sleep(Duration::from_secs(3));
    *w.on_send.lock().unwrap() = None;
    writable(true);
    until("the answer", || (f.heard("Answer to") == 1).then_some(()));
    assert_eq!(prompts(&w), ["deploy it"]);
    assert_eq!(w.w.lock().unwrap().chats.len(), 1);
    drop(b);
}

#[test]
fn commands_run_the_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let _b = connected(dir.path(), &f, &w);
    {
        let mut w = w.w.lock().unwrap();
        w.answers = false;
        w.one_at_a_time = true;
    }
    f.says(7, "one");
    until("one", || (prompts(&w).len() == 1).then_some(()));
    f.says(7, "two");
    until("two waits", || {
        (f.heard("goes to it next") == 1).then_some(())
    });
    f.says(7, "/status");
    until("status", || (f.heard("is working") == 1).then_some(()));
    f.says(7, "/stop");
    until("stopped", || {
        (f.heard("were not sent: 1") == 1).then_some(())
    });
    assert_eq!(w.w.lock().unwrap().stopped, 1);
    w.w.lock().unwrap().answers = true;
    f.says(7, "/projects");
    until("projects", || {
        (f.heard("1. App (new chats start here)\n2. Docs") == 1).then_some(())
    });
    f.says(7, "/project 2");
    f.says(7, "three");
    until("three", || (f.heard("Answer to: three") == 1).then_some(()));
    f.says(7, "/new four");
    until("four", || (f.heard("Answer to: four") == 1).then_some(()));
    let w = w.w.lock().unwrap();
    assert_eq!(
        w.got.iter().map(|g| g.1.as_str()).collect::<Vec<_>>(),
        ["one", "three", "four"]
    );
    assert_eq!(w.config.workspaces[1].panes.len(), 2);
}

#[test]
fn a_wrong_token_is_said_without_it_and_kept_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let (f, w) = (fake(), window("/"));
    let b = bots(dir.path(), &f.base);
    start(&b, &w);
    let bad = Tokens {
        bot: Secret::parse("999:WRONG").unwrap(),
        app: None,
    };
    let e = b
        .connect(Platform::Telegram, bad, Setup::default())
        .unwrap_err();
    assert!(e.contains("accept the token") && !e.contains("WRONG"));
    assert!(!dir.path().join("secrets").exists() && !b.any());
}
